package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowE2EState
import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.flow.FlowPairing
import ai.smoo.smoothflow.app.flow.PairingLink
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The phone's e2e decisions against a daemon simulated with the app's own
 * primitives, the same rules smooth-daemon's `FlowGuard` tests pin from the other side: pair → open → sealed both ways, replay dropped,
 * revoke forgets the pairing, unpaired stays plain.
 */
class FlowE2EStateTest {
    // A fake Mac: fixed X25519 secret + one-time code, like `PairingState::begin_with`.
    private val daemonSecret = FlowE2E.unhex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
    private val code = FlowE2E.unhex("1032547698badcfe0123456789abcdef")
    private val link = PairingLink(pairingId = "1a2b3c4d", daemonDevice = "daemon-0123456789ab", daemonPublicKey = FlowE2E.publicKey(daemonSecret), code = code, label = "studio")

    private fun obj(s: String) = Json.parseToJsonElement(s).jsonObject

    /** The daemon's answer to a `flow.pair` request: the pairing key + the sealed ok. */
    private fun daemonCompletes(request: JsonObject): Pair<ByteArray, JsonObject> {
        val pk = FlowE2E.unb64url(request["pk"]!!.jsonPrimitive.content)!!
        val key = FlowE2E.derivePairingKey(FlowE2E.sharedSecret(daemonSecret, pk), code, request["pair"]!!.jsonPrimitive.content)
        val hello = String(FlowE2E.open(key, FlowE2E.DIR_PHONE_TO_DAEMON, 1, FlowE2E.unb64(request["ct"]!!.jsonPrimitive.content)!!))
        assertTrue(hello, hello.contains("\"type\":\"flow.pair.hello\"") && hello.contains("\"platform\":\"android\""))
        val reply = """{"type":"flow.pair.ok","device":"daemon-0123456789ab","label":"studio","protocol":1}"""
        val frame = buildJsonObject { put("channel", "flow"); put("v", 1); put("type", "flow.pair"); put("n", 1); put("ct", FlowE2E.b64(FlowE2E.seal(key, FlowE2E.DIR_DAEMON_TO_PHONE, 1, reply.toByteArray()))) }
        return key to frame
    }

    /** A daemon session mirror for one connection. */
    private class Daemon(pairingKey: ByteArray, phoneSalt: ByteArray) {
        val salt = ByteArray(16) { 0xb0.toByte() }
        val key = FlowE2E.deriveSessionKey(pairingKey, phoneSalt, salt)
        var sendN = 0L
        var recvLast = 0L
        val openReply = buildJsonObject { put("channel", "flow"); put("v", 1); put("type", "flow.e2e.open"); put("salt", FlowE2E.b64(salt)) }
        fun seal(pt: String): JsonObject {
            sendN += 1
            return buildJsonObject { put("channel", "flow"); put("v", 1); put("n", sendN); put("ct", FlowE2E.b64(FlowE2E.seal(key, FlowE2E.DIR_DAEMON_TO_PHONE, sendN, pt.toByteArray()))) }
        }
        fun open(frame: JsonObject): String {
            val n = frame["n"]!!.jsonPrimitive.longOrNull!!
            assertTrue("strictly increasing n", n > recvLast)
            recvLast = n
            return String(FlowE2E.open(key, FlowE2E.DIR_PHONE_TO_DAEMON, n, FlowE2E.unb64(frame["ct"]!!.jsonPrimitive.content)!!))
        }
    }

    @Test
    fun `unpaired stays plain both ways`() {
        val st = FlowE2EState("Pixel")
        assertNull(st.openFor(null))
        val hello = obj("""{"channel":"flow","type":"flow.hello"}""")
        assertEquals(hello, st.outbound(hello))
        assertEquals(FlowE2EState.Inbound.Apply(hello), st.inbound(hello))
        assertEquals(FlowE2EState.Inbound.Required, st.inbound(obj("""{"channel":"flow","type":"flow.error","ref":null,"code":"e2e_required","message":"x"}""")))
    }

    @Test
    fun `nothing readable goes to a Mac's own address`() {
        val st = FlowE2EState("Pixel")
        val hello = obj("""{"channel":"flow","type":"flow.hello"}""")
        assertNull(st.outbound(hello, sealedOnly = true))
        val (_, reply) = daemonCompletes(st.begin(link))
        val pairing = (st.inbound(reply) as FlowE2EState.Inbound.Paired).pairing
        st.openFor(pairing)
        assertNull("waits for the session", st.outbound(hello, sealedOnly = true))
        st.close()
        assertNull(st.outbound(hello, sealedOnly = true))
    }

    @Test
    fun `pair then open then sealed frames both ways, replay dropped`() {
        val st = FlowE2EState("Pixel")
        val request = st.begin(link)
        assertEquals("flow.pair", request["type"]!!.jsonPrimitive.content)
        // Unrelated frames while pending still apply; a pair_failed reply fails it.
        assertEquals(FlowE2EState.Inbound.Apply(obj("""{"channel":"flow","type":"flow.hello"}""")), st.inbound(obj("""{"channel":"flow","type":"flow.hello"}""")))
        val (pairingKey, reply) = daemonCompletes(request)
        val paired = st.inbound(reply)
        assertTrue(paired.toString(), paired is FlowE2EState.Inbound.Paired)
        val pairing = (paired as FlowE2EState.Inbound.Paired).pairing
        assertEquals("studio", pairing.daemonLabel)
        assertEquals(FlowE2E.hex(pairingKey), pairing.keyHex)
        assertNull(st.pending)

        // Open: outbound queues until the daemon answers.
        val open = requireNotNull(st.openFor(pairing))
        val daemon = Daemon(pairingKey, FlowE2E.unb64(open["salt"]!!.jsonPrimitive.content)!!)
        assertFalse(st.isOpen)
        val hello = obj("""{"channel":"flow","type":"flow.hello"}""")
        assertNull("queued", st.outbound(hello))
        val opened = st.inbound(daemon.openReply)
        assertTrue(opened is FlowE2EState.Inbound.SendRaw)
        assertTrue(st.isOpen)
        val released = (opened as FlowE2EState.Inbound.SendRaw).frames
        assertEquals(1, released.size)
        assertEquals("""{"channel":"flow","type":"flow.hello"}""", daemon.open(released[0]))
        // Daemon → phone sealed; the store sees plaintext.
        val sessionFrame = """{"channel":"flow","type":"flow.session","session":{"id":"fs-1","title":"t","state":"working"}}"""
        val sealed = daemon.seal(sessionFrame)
        assertEquals(FlowE2EState.Inbound.Apply(obj(sessionFrame)), st.inbound(sealed))
        assertTrue(st.inbound(sealed) is FlowE2EState.Inbound.Dropped)
        // Phone → daemon sealed with increasing n.
        val input = obj("""{"channel":"flow","type":"flow.input","id":"fs-1","data_b64":"bHMK"}""")
        val wire = requireNotNull(st.outbound(input))
        assertNull(wire["data_b64"])
        assertEquals(2L, wire["n"]!!.jsonPrimitive.longOrNull)
        assertEquals(Json.encodeToString(JsonObject.serializer(), input), daemon.open(wire))
    }

    @Test
    fun `revoke forgets the pairing and drops the channel`() {
        val st = FlowE2EState("Pixel")
        val (pairingKey, reply) = daemonCompletes(st.begin(link))
        val pairing = (st.inbound(reply) as FlowE2EState.Inbound.Paired).pairing
        val open = st.openFor(pairing)!!
        val daemon = Daemon(pairingKey, FlowE2E.unb64(open["salt"]!!.jsonPrimitive.content)!!)
        st.inbound(daemon.openReply)
        assertTrue(st.isOpen)
        val r = st.inbound(obj("""{"channel":"flow","type":"flow.error","ref":null,"code":"e2e_revoked","message":"revoked"}"""))
        assertEquals(FlowE2EState.Inbound.Revoked(pairing, "revoked"), r)
        assertFalse(st.isOpen)
        assertNull(st.pairing)
        // Back to plain.
        val hello = obj("""{"channel":"flow","type":"flow.hello"}""")
        assertEquals(hello, st.outbound(hello))
    }

    @Test
    fun `a wrong code fails the pairing visibly`() {
        val st = FlowE2EState("Pixel")
        st.begin(link.copy(code = ByteArray(16)))
        val r = st.inbound(obj("""{"channel":"flow","type":"flow.error","ref":null,"code":"pair_failed","message":"pairing failed"}"""))
        assertTrue(r is FlowE2EState.Inbound.PairFailed)
        assertNull(st.pending)
    }

    @Test
    fun `pairing state survives a re-open with fresh salts`() {
        val st = FlowE2EState("Pixel")
        val (pairingKey, reply) = daemonCompletes(st.begin(link))
        val pairing = (st.inbound(reply) as FlowE2EState.Inbound.Paired).pairing
        val first = st.openFor(pairing)!!["salt"]!!.jsonPrimitive.content
        val second = st.openFor(pairing)!!["salt"]!!.jsonPrimitive.content
        assertTrue(first != second)
        assertEquals(FlowPairing::class, pairing::class)
        assertTrue(pairingKey.size == 32)
    }
}
