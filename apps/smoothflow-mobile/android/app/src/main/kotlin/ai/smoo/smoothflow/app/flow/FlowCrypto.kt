package ai.smoo.smoothflow.app.flow

import com.google.crypto.tink.aead.internal.InsecureNonceChaCha20Poly1305
import com.google.crypto.tink.subtle.Hkdf
import com.google.crypto.tink.subtle.X25519
import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.security.GeneralSecurityException
import java.security.SecureRandom
import java.util.Base64
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put

// End-to-end encryption between this phone and a Mac (SMOODEV-3141). The Mac's side is
// `crates/smooth-daemon/src/flow_e2e.rs`; `FlowCryptoTest` checks every vector of
// `crates/smooth-daemon/tests/fixtures/flow-e2e-v1.json`, as the daemon and the iPhone app do.
//
// Tink's pure-Java `subtle` primitives on purpose: `javax.crypto` X25519 needs Android 13 and
// ChaCha20-Poly1305 Android 9, and the app runs on Android 8.
//
// Pairing (once per Mac): scan `smoothflow://pair?v=1&p=<id>&d=<daemon device>&k=<daemon pub>
// &c=<code>&l=<label>&u=<the Mac's address>`, make an X25519 keypair, derive
//   pairing_key = HKDF-SHA256(salt = code, ikm = X25519(phone_sk, daemon_pk),
//                             info = "smoothflow-pair/v1" || id)
// and prove it with `{channel:"flow", v:1, type:"flow.pair", pair, pk, n:1, ct}`
// sealing `{"type":"flow.pair.hello", label, platform}`. The daemon answers the
// same shape sealing `{"type":"flow.pair.ok", device, label}`.
//
// Sessions (every connection): `{channel:"flow", v:1, type:"flow.e2e.open", salt}`
// both ways, then session_key = HKDF-SHA256(salt = phone_salt || daemon_salt,
// ikm = pairing_key, info = "smoothflow-session/v1"). Data frames are
// `{channel:"flow", v:1, n, ct}`: ChaCha20-Poly1305, nonce `[dir,0,0,0,u64 BE n]`
// (dir 0 phone to Mac, 1 Mac to phone), AAD "smoothflow-e2e/v1", counters from
// 1, receivers require a strictly increasing n.

class FlowE2EException(message: String) : Exception(message)

object FlowE2E {
    const val VERSION = 1
    val AAD: ByteArray = "smoothflow-e2e/v1".toByteArray()
    val PAIR_INFO_PREFIX: ByteArray = "smoothflow-pair/v1".toByteArray()
    val SESSION_INFO: ByteArray = "smoothflow-session/v1".toByteArray()
    const val DIR_PHONE_TO_DAEMON = 0
    const val DIR_DAEMON_TO_PHONE = 1
    const val SCHEME = "smoothflow://pair"

    private val random = SecureRandom()

    fun nonce(dir: Int, n: Long): ByteArray {
        val out = ByteArray(12)
        out[0] = dir.toByte()
        for (i in 0 until 8) out[11 - i] = ((n ushr (8 * i)) and 0xff).toByte()
        return out
    }

    /** ciphertext || 16-byte tag */
    fun seal(key: ByteArray, dir: Int, n: Long, plaintext: ByteArray): ByteArray =
        InsecureNonceChaCha20Poly1305(key).encrypt(nonce(dir, n), plaintext, AAD)

    /** @throws FlowE2EException when the tag does not verify. */
    fun open(key: ByteArray, dir: Int, n: Long, ciphertext: ByteArray): ByteArray =
        try {
            InsecureNonceChaCha20Poly1305(key).decrypt(nonce(dir, n), ciphertext, AAD)
        } catch (e: GeneralSecurityException) {
            throw FlowE2EException("authentication failed")
        }

    fun newSecret(): ByteArray = X25519.generatePrivateKey()

    fun publicKey(secret: ByteArray): ByteArray = X25519.publicFromPrivate(secret)

    /** X25519 with the contributory check (Tink refuses the all-zero result). */
    fun sharedSecret(secret: ByteArray, peerPublic: ByteArray): ByteArray {
        if (peerPublic.size != 32) throw FlowE2EException("peer public key must be 32 bytes")
        return try {
            X25519.computeSharedSecret(secret, peerPublic)
        } catch (e: GeneralSecurityException) {
            throw FlowE2EException("peer public key is a low-order point")
        }
    }

    fun hkdf(salt: ByteArray, ikm: ByteArray, info: ByteArray): ByteArray = Hkdf.computeHkdf("HMACSHA256", ikm, salt, info, 32)

    fun derivePairingKey(sharedSecret: ByteArray, code: ByteArray, pairingId: String): ByteArray =
        hkdf(code, sharedSecret, PAIR_INFO_PREFIX + pairingId.toByteArray())

    fun deriveSessionKey(pairingKey: ByteArray, phoneSalt: ByteArray, daemonSalt: ByteArray): ByteArray =
        hkdf(phoneSalt + daemonSalt, pairingKey, SESSION_INFO)

    fun randomBytes(n: Int): ByteArray = ByteArray(n).also { random.nextBytes(it) }

    fun b64(bytes: ByteArray): String = Base64.getEncoder().encodeToString(bytes)

    fun unb64(s: String): ByteArray? = runCatching { Base64.getDecoder().decode(s) }.getOrNull()

    fun b64url(bytes: ByteArray): String = Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)

    fun unb64url(s: String): ByteArray? = runCatching { Base64.getUrlDecoder().decode(s) }.getOrNull()

    fun hex(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it) }

    fun unhex(s: String): ByteArray = ByteArray(s.length / 2) { i -> s.substring(2 * i, 2 * i + 2).toInt(16).toByte() }
}

/** What the QR (or the pasted / deep-linked URL) carries. */
data class PairingLink(
    val version: Int = FlowE2E.VERSION,
    val pairingId: String,
    val daemonDevice: String,
    val daemonPublicKey: ByteArray,
    val code: ByteArray,
    val label: String,
    /** Where the Mac answers, `https://<machine>.<tailnet>.ts.net…`; null when the code doesn't say. */
    val direct: String? = null,
) {
    val url: String
        get() {
            fun enc(s: String) = URLEncoder.encode(s, "UTF-8").replace("+", "%20")
            return "${FlowE2E.SCHEME}?v=$version&p=${enc(pairingId)}&d=${enc(daemonDevice)}&k=${enc(FlowE2E.b64url(daemonPublicKey))}&c=${enc(FlowE2E.b64url(code))}&l=${enc(label)}" + (direct?.let { "&u=${enc(it)}" } ?: "")
        }

    override fun equals(other: Any?): Boolean =
        other is PairingLink && other.version == version && other.pairingId == pairingId && other.daemonDevice == daemonDevice &&
            other.daemonPublicKey.contentEquals(daemonPublicKey) && other.code.contentEquals(code) && other.label == label && other.direct == direct

    override fun hashCode(): Int = url.hashCode()

    companion object {
        /** Only an https address with a host is one to dial. */
        private fun isWebAddress(s: String): Boolean = runCatching { URI(s) }.getOrNull()?.let { it.scheme == "https" && !it.host.isNullOrEmpty() } == true

        fun looksLike(raw: String): Boolean = raw.trim().lowercase().startsWith(FlowE2E.SCHEME)

        /** @throws FlowE2EException on a malformed link. */
        fun parse(raw: String): PairingLink {
            val s = raw.trim()
            if (!s.startsWith(FlowE2E.SCHEME + "?")) throw FlowE2EException("not a SmoothFlow pairing link")
            val fields = s.removePrefix(FlowE2E.SCHEME + "?").split('&').mapNotNull { kv ->
                val eq = kv.indexOf('=')
                if (eq < 0) null else kv.substring(0, eq) to runCatching { URLDecoder.decode(kv.substring(eq + 1), "UTF-8") }.getOrDefault("")
            }.toMap()
            val v = fields["v"]?.toIntOrNull() ?: throw FlowE2EException("missing v")
            if (v != FlowE2E.VERSION) throw FlowE2EException("unsupported pairing version $v")
            fun need(k: String) = fields[k]?.takeIf { it.isNotEmpty() } ?: throw FlowE2EException("missing $k")
            val key = FlowE2E.unb64url(need("k"))?.takeIf { it.size == 32 } ?: throw FlowE2EException("daemon public key must be 32 bytes")
            val code = FlowE2E.unb64url(need("c"))?.takeIf { it.size == 16 } ?: throw FlowE2EException("code must be 16 bytes")
            return PairingLink(v, need("p"), need("d"), key, code, fields["l"] ?: "", fields["u"]?.takeIf(::isWebAddress))
        }
    }
}

/** A completed pairing — what the app keeps in its encrypted store, one per Mac. */
@Serializable
data class FlowPairing(
    val daemonDevice: String,
    val daemonLabel: String,
    /** The 32-byte pairing key, hex. Secret. */
    val keyHex: String,
    val phonePublicKeyB64url: String,
    val pairedAtMs: Long = System.currentTimeMillis(),
    /** The Mac's own address, and the name this phone had when they paired: enough to find the way back. */
    val address: String? = null,
    val phoneDevice: String? = null,
) {
    val key: ByteArray get() = FlowE2E.unhex(keyHex)

    /** Never the key: this could end up in a log. */
    override fun toString() = "FlowPairing($daemonDevice)"
}

/** A pairing in flight: the frame to send and what to remember until the reply. */
class PendingPairing private constructor(
    val link: PairingLink,
    val key: ByteArray,
    val phonePublicKey: ByteArray,
    /** The `flow.pair` request, ready to send to `link.daemonDevice`. */
    val requestFrame: JsonObject,
    val startedAtMs: Long = System.currentTimeMillis(),
) {
    /**
     * Feed an inbound frame. `null` when it's not about this pairing; a [FlowPairing]
     * on success; throws on a pairing error / a reply that does not authenticate.
     */
    fun finish(frame: JsonObject): FlowPairing? {
        if (frame.str("channel") != "flow") return null
        if (frame.str("type") == "flow.error" && frame.str("code") == "pair_failed") throw FlowE2EException(frame.str("message") ?: "pairing failed")
        if (frame.str("type") != "flow.pair" || frame["v"]?.jsonPrimitive?.longOrNull != FlowE2E.VERSION.toLong()) return null
        val n = frame["n"]?.jsonPrimitive?.longOrNull
        val ct = frame.str("ct")?.let(FlowE2E::unb64)
        if (n != 1L || ct == null) throw FlowE2EException("flow.pair reply needs n=1 and ct")
        val pt = FlowE2E.open(key, FlowE2E.DIR_DAEMON_TO_PHONE, 1, ct)
        val reply = runCatching { Json.parseToJsonElement(String(pt)) as JsonObject }.getOrNull()
        if (reply?.str("type") != "flow.pair.ok") throw FlowE2EException("flow.pair reply is not flow.pair.ok")
        return FlowPairing(
            daemonDevice = reply.str("device") ?: link.daemonDevice,
            daemonLabel = reply.str("label") ?: link.label,
            keyHex = FlowE2E.hex(key),
            phonePublicKeyB64url = FlowE2E.b64url(phonePublicKey),
        )
    }

    companion object {
        /** Build the request with a fresh X25519 keypair (or a fixed one, for tests). */
        fun begin(link: PairingLink, label: String, platform: String, secret: ByteArray = FlowE2E.newSecret()): PendingPairing {
            val shared = FlowE2E.sharedSecret(secret, link.daemonPublicKey)
            val key = FlowE2E.derivePairingKey(shared, link.code, link.pairingId)
            val hello = buildJsonObject {
                put("type", "flow.pair.hello")
                put("label", label)
                put("platform", platform)
            }
            val ct = FlowE2E.seal(key, FlowE2E.DIR_PHONE_TO_DAEMON, 1, Json.encodeToString(JsonObject.serializer(), hello).toByteArray())
            val pk = FlowE2E.publicKey(secret)
            val frame = buildJsonObject {
                put("channel", "flow")
                put("v", FlowE2E.VERSION)
                put("type", "flow.pair")
                put("pair", link.pairingId)
                put("pk", FlowE2E.b64url(pk))
                put("n", 1)
                put("ct", FlowE2E.b64(ct))
            }
            return PendingPairing(link, key, pk, frame)
        }
    }
}

/**
 * One connection's encrypted channel to a paired Mac. Owned by the app's flow
 * client; not thread-safe on its own (drive it from one coroutine/actor).
 */
class FlowE2EChannel(val pairing: FlowPairing, phoneSalt: ByteArray = FlowE2E.randomBytes(16)) {
    sealed interface Inbound {
        /** Not an e2e frame (a plaintext control frame such as `flow.error`). */
        data class Plain(val frame: JsonObject) : Inbound

        /** The daemon answered our open — the session is live; drain the queue. */
        data object Opened : Inbound

        /** A decrypted flow frame. */
        data class Data(val frame: JsonObject) : Inbound

        /** The daemon refused something; `code` is `e2e_*` / `pair_failed`. */
        data class Refused(val code: String, val message: String) : Inbound

        /** Dropped: replay, bad tag, or a data frame before the session opened. */
        data class Dropped(val reason: String) : Inbound
    }

    private var phoneSalt: ByteArray = phoneSalt
    private var sessionKey: ByteArray? = null
    private var sendN = 0L
    private var recvLast = 0L
    private val queued = ArrayDeque<JsonObject>()

    val isOpen: Boolean get() = sessionKey != null
    val sent: Long get() = sendN

    /** The `flow.e2e.open` to send first on every connection; a re-open resets with a fresh salt. */
    fun openFrame(freshSalt: ByteArray? = null): JsonObject {
        if (freshSalt != null) phoneSalt = freshSalt else if (sessionKey != null) phoneSalt = FlowE2E.randomBytes(16)
        sessionKey = null
        sendN = 0
        recvLast = 0
        return buildJsonObject {
            put("channel", "flow")
            put("v", FlowE2E.VERSION)
            put("type", "flow.e2e.open")
            put("salt", FlowE2E.b64(phoneSalt))
        }
    }

    /** Seal an outbound flow frame, or queue it (returns null) until the session opens. */
    fun seal(plaintext: JsonObject): JsonObject? {
        val key = sessionKey
        if (key == null) {
            if (queued.size < QUEUE_MAX) queued.addLast(plaintext)
            return null
        }
        sendN += 1
        val ct = FlowE2E.seal(key, FlowE2E.DIR_PHONE_TO_DAEMON, sendN, Json.encodeToString(JsonObject.serializer(), plaintext).toByteArray())
        return buildJsonObject {
            put("channel", "flow")
            put("v", FlowE2E.VERSION)
            put("n", sendN)
            put("ct", FlowE2E.b64(ct))
        }
    }

    /** Frames queued before the session opened, sealed now. */
    fun drainQueued(): List<JsonObject> {
        val out = ArrayList<JsonObject>(queued.size)
        while (queued.isNotEmpty()) seal(queued.removeFirst())?.let(out::add)
        return out
    }

    fun handle(frame: JsonObject): Inbound {
        if (frame.str("channel") != "flow") return Inbound.Plain(frame)
        val type = frame.str("type")
        if (type == "flow.error") {
            val code = frame.str("code") ?: ""
            if (code.startsWith("e2e_") || code == "pair_failed") return Inbound.Refused(code, frame.str("message") ?: "")
        }
        val v = frame["v"]?.jsonPrimitive?.longOrNull ?: return Inbound.Plain(frame)
        if (v != FlowE2E.VERSION.toLong()) return Inbound.Dropped("unsupported e2e version")
        if (type == "flow.e2e.open") {
            val daemonSalt = frame.str("salt")?.let(FlowE2E::unb64)?.takeIf { it.size == 16 } ?: return Inbound.Dropped("open reply without a 16-byte salt")
            sessionKey = FlowE2E.deriveSessionKey(pairing.key, phoneSalt, daemonSalt)
            sendN = 0
            recvLast = 0
            return Inbound.Opened
        }
        if (type == "flow.pair") return Inbound.Plain(frame)
        val key = sessionKey ?: return Inbound.Dropped("data frame before the session opened")
        val n = frame["n"]?.jsonPrimitive?.longOrNull
        val ct = frame.str("ct")?.let(FlowE2E::unb64)
        if (n == null || ct == null) return Inbound.Dropped("data frame needs n and ct")
        if (n <= recvLast) return Inbound.Dropped("replayed or out-of-order frame (n=$n, last=$recvLast)")
        val pt = try {
            FlowE2E.open(key, FlowE2E.DIR_DAEMON_TO_PHONE, n, ct)
        } catch (e: FlowE2EException) {
            return Inbound.Dropped("frame did not authenticate")
        }
        recvLast = n
        val inner = runCatching { Json.parseToJsonElement(String(pt)) as JsonObject }.getOrNull() ?: return Inbound.Dropped("plaintext is not a JSON object")
        return Inbound.Data(inner)
    }

    companion object {
        const val QUEUE_MAX = 64
    }
}
