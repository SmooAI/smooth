package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.guard.GuardProblem
import ai.smoo.smoothflow.app.guard.P256
import ai.smoo.smoothflow.app.guard.lengthed
import ai.smoo.smoothflow.app.guard.sha256
import com.google.crypto.tink.aead.internal.InsecureNonceChaCha20Poly1305
import java.math.BigInteger
import java.nio.ByteBuffer
import java.security.GeneralSecurityException
import kotlinx.serialization.Serializable

/**
 * The Mac's screen on the phone (SMOODEV-4327): the handshake and the sealed line. The Mac's side
 * is `apps/smoothflow/Guard/Shared/ScreenLink.swift`; `guard-vectors.json` holds the two together.
 *
 * The bytes pass through the daemon, which agents can reach, so the two ends encrypt to each other.
 * The phone proves itself with a key in its security chip that needs a finger or a face; the Guard
 * signs with the key the phone kept. The first time neither knows the other: both show the same six
 * digits. The phone commits to its keys before it sees the Guard's, so somebody in between gets one
 * guess in a million instead of time to search for digits that match.
 *
 *     phone  Commit   hash of the Reveal
 *     Guard  Offer    its keys, signed over the Commit
 *     phone  Reveal   its keys
 *     both   sealed messages; the first one from the phone proves the person
 */
object ScreenLink {
    const val VERSION = 1

    @Serializable
    data class Commit(val v: Int, val hash: String)

    @Serializable
    data class Offer(
        val name: String,
        /** The Guard's lasting signing key, x963 in base64. */
        val mac: String,
        /** Only for this connection, x963 in base64. */
        val once: String,
        val signature: String,
    ) {
        /** [known]: the key kept from last time. Any other Mac is refused, not asked about. */
        fun check(commit: Commit, known: String?) {
            if (known != null && known != mac) throw GuardProblem("This isn't the Mac you allowed before. If you set it up again, tap \"Forget the Mac from before\", then compare the numbers.", isOtherMac = true)
            val said = joined("offer", name.toByteArray(), bytes(mac), bytes(once), bytes(commit.hash))
            if (!P256.isSigned(said, bytes(signature), bytes(mac))) throw GuardProblem("The Mac's answer couldn't be trusted.")
        }
    }

    @Serializable
    data class Reveal(
        val phone: String,
        val name: String,
        /** Its lasting key that needs the person, x963 in base64. */
        val key: String,
        /** Only for this connection, x963 in base64. */
        val once: String,
        val salt: String = FlowE2E.b64(FlowE2E.randomBytes(32)),
    ) {
        val commit get() = Commit(VERSION, FlowE2E.b64(sha256(joined("reveal", phone.toByteArray(), name.toByteArray(), bytes(key), bytes(once), bytes(salt)))))
    }

    /** Everything said so far, which the digits and the keys depend on. */
    fun transcript(commit: Commit, offer: Offer): ByteArray =
        sha256(joined("transcript", bytes(commit.hash), offer.name.toByteArray(), bytes(offer.mac), bytes(offer.once), bytes(offer.signature)))

    fun digits(transcript: ByteArray): String {
        val n = BigInteger(1, sha256(joined("digits", transcript)).copyOf(8)).mod(BigInteger.valueOf(1_000_000)).toInt()
        return "%03d %03d".format(n / 1000, n % 1000)
    }

    /**
     * [face]: the phone's lasting key with the Guard's one-time key. [once]: the two one-time keys,
     * so that a lasting key found later opens nothing that was recorded.
     */
    fun channel(face: ByteArray, once: ByteArray, transcript: ByteArray): Channel {
        fun key(way: String) = FlowE2E.hkdf(transcript, face + once, "smoothflow-screen/1/$way".toByteArray())
        return Channel(key("phone"), key("mac"))
    }

    /**
     * Sealed both ways. The transport keeps the order, so the counter isn't sent: a message left
     * out, repeated or moved doesn't open, and the connection ends.
     */
    class Channel internal constructor(sending: ByteArray, receiving: ByteArray) {
        private val sending = InsecureNonceChaCha20Poly1305(sending)
        private val receiving = InsecureNonceChaCha20Poly1305(receiving)
        private var sent = 0L
        private var received = 0L

        fun seal(plain: ByteArray): ByteArray = sending.encrypt(nonce(sent), plain, NOTHING).also { sent++ }

        fun open(sealed: ByteArray): ByteArray = try {
            receiving.decrypt(nonce(received), sealed, NOTHING).also { received++ }
        } catch (_: GeneralSecurityException) {
            throw GuardProblem("The connection was tampered with.")
        }

        private fun nonce(n: Long) = ByteBuffer.allocate(12).putInt(0).putLong(n).array()
    }

    private val NOTHING = ByteArray(0)

    private fun joined(what: String, vararg parts: ByteArray) = lengthed(listOf("smoothflow-screen/1/$what".toByteArray()) + parts)

    internal fun bytes(base64: String): ByteArray = FlowE2E.unb64(base64) ?: throw GuardProblem("Update SmoothFlow here and on the Mac.")
}
