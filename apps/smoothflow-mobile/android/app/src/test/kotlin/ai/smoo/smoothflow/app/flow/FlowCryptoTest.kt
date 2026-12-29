package ai.smoo.smoothflow.app.flow

import ai.smoo.smoothflow.app.RepoFile
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * FlowCrypto against `crates/smooth-daemon/tests/fixtures/flow-e2e-v1.json`, the vectors the
 * daemon generated (`flow_e2e.rs`). The iPhone app and the mock flow server assert the same
 * file, so the implementations cannot drift apart.
 */
class FlowCryptoTest {
    private val fx: JsonObject = Json.parseToJsonElement(RepoFile.text("crates/smooth-daemon/tests/fixtures/flow-e2e-v1.json")).jsonObject
    private fun str(k: String) = fx[k]!!.jsonPrimitive.content
    private val phoneSecret = FlowE2E.unhex(str("phone_secret_hex"))
    private val link = PairingLink.parse(str("qr_url"))
    private val hello = fx["hello"]!!.jsonObject
    private val reply = fx["reply"]!!.jsonObject
    private val open = fx["open"]!!.jsonObject
    private val frames = (fx["frames"] as JsonArray).map { it.jsonObject }

    @Test
    fun linkParsesAndRoundTrips() {
        assertEquals(str("pairing_id"), link.pairingId)
        assertEquals(str("daemon_device"), link.daemonDevice)
        assertEquals(str("daemon_label"), link.label)
        assertEquals(str("daemon_public_b64url"), FlowE2E.b64url(link.daemonPublicKey))
        assertEquals(str("code_b64url"), FlowE2E.b64url(link.code))
        assertEquals(str("qr_url"), link.url)
        assertTrue(PairingLink.looksLike(" " + str("qr_url")))
        assertThrows(FlowE2EException::class.java) { PairingLink.parse("https://example.com/?v=1") }
        assertThrows(FlowE2EException::class.java) { PairingLink.parse(str("qr_url").replace("v=1", "v=2")) }
        assertThrows(FlowE2EException::class.java) { PairingLink.parse(str("qr_url").replace("&c=", "&c=short")) }
        assertEquals("Sam's Mac", PairingLink.parse("smoothflow://pair?v=1&p=x&d=daemon-1&k=${str("daemon_public_b64url")}&c=${str("code_b64url")}&l=Sam%27s%20Mac").label)
    }

    @Test
    fun keyAgreementAndDerivationsMatchTheDaemon() {
        assertEquals(str("phone_public_b64url"), FlowE2E.b64url(FlowE2E.publicKey(phoneSecret)))
        val shared = FlowE2E.sharedSecret(phoneSecret, link.daemonPublicKey)
        assertEquals(str("shared_secret_hex"), FlowE2E.hex(shared))
        val pairingKey = FlowE2E.derivePairingKey(shared, link.code, link.pairingId)
        assertEquals(str("pairing_key_hex"), FlowE2E.hex(pairingKey))
        val sessionKey = FlowE2E.deriveSessionKey(pairingKey, FlowE2E.unb64(str("phone_salt_b64"))!!, FlowE2E.unb64(str("daemon_salt_b64"))!!)
        assertEquals(str("session_key_hex"), FlowE2E.hex(sessionKey))
        assertEquals("000000000000000000000001", FlowE2E.hex(FlowE2E.nonce(0, 1)))
        assertEquals("010000000102030405060708", FlowE2E.hex(FlowE2E.nonce(1, 0x0102030405060708L)))
    }

    @Test
    fun lowOrderPointIsRefused() {
        assertThrows(FlowE2EException::class.java) { FlowE2E.sharedSecret(phoneSecret, ByteArray(32)) }
        assertThrows(FlowE2EException::class.java) { FlowE2E.sharedSecret(phoneSecret, ByteArray(32).also { it[0] = 1 }) }
        assertThrows(FlowE2EException::class.java) { FlowE2E.sharedSecret(phoneSecret, ByteArray(31)) }
    }

    @Test
    fun pairingRequestAndReplyMatchTheFixture() {
        val pending = PendingPairing.begin(link, "Brent's iPhone", "ios", secret = phoneSecret)
        assertEquals(str("pairing_key_hex"), FlowE2E.hex(pending.key))
        // Sealing is deterministic given (key, nonce, plaintext): byte-identical frame.
        assertEquals(hello["wire"]!!.jsonObject, pending.requestFrame)
        val pairing = pending.finish(reply["wire"]!!.jsonObject)!!
        assertEquals(str("daemon_device"), pairing.daemonDevice)
        assertEquals(str("daemon_label"), pairing.daemonLabel)
        assertEquals(str("pairing_key_hex"), pairing.keyHex)
        assertNull(pending.finish(buildJsonObject { put("channel", "flow"); put("type", "flow.hello") }))
        assertThrows(FlowE2EException::class.java) {
            pending.finish(buildJsonObject { put("channel", "flow"); put("type", "flow.error"); put("code", "pair_failed"); put("message", "nope") })
        }
        val tampered = JsonObject(reply["wire"]!!.jsonObject + ("ct" to JsonPrimitive(FlowE2E.b64(ByteArray(40)))))
        assertThrows(FlowE2EException::class.java) { pending.finish(tampered) }
    }

    @Test
    fun channelOpensSealsAndOpensTheFixtureFrames() {
        val pairing = FlowPairing(str("daemon_device"), str("daemon_label"), str("pairing_key_hex"), str("phone_public_b64url"))
        val channel = FlowE2EChannel(pairing, FlowE2E.unb64(str("phone_salt_b64"))!!)
        assertEquals(open["phone_wire"]!!.jsonObject, channel.openFrame())
        assertFalse(channel.isOpen)
        val helloFrame = buildJsonObject { put("channel", "flow"); put("type", "flow.hello") }
        assertNull("queued until open", channel.seal(helloFrame))
        assertEquals(FlowE2EChannel.Inbound.Opened, channel.handle(open["daemon_wire"]!!.jsonObject))
        assertTrue(channel.isOpen)
        val drained = channel.drainQueued()
        assertEquals(1, drained.size)
        assertEquals(frames[0]["wire"]!!.jsonObject, drained[0])
        for (f in frames.drop(1)) {
            val plaintext = Json.parseToJsonElement(f["plaintext"]!!.jsonPrimitive.content).jsonObject
            if (f["dir"]!!.jsonPrimitive.int == 0) {
                assertEquals("phone → daemon n=${f["n"]}", f["wire"]!!.jsonObject, channel.seal(plaintext))
            } else {
                assertEquals("daemon → phone n=${f["n"]}", FlowE2EChannel.Inbound.Data(plaintext), channel.handle(f["wire"]!!.jsonObject))
            }
        }
        val last = frames.last { it["dir"]!!.jsonPrimitive.int == 1 }["wire"]!!.jsonObject
        assertTrue("replay", channel.handle(last) is FlowE2EChannel.Inbound.Dropped)
        val tampered = JsonObject(frames[1]["wire"]!!.jsonObject + ("n" to JsonPrimitive(99)))
        assertTrue("bad tag", channel.handle(tampered) is FlowE2EChannel.Inbound.Dropped)
        val err = buildJsonObject { put("channel", "flow"); put("type", "flow.error"); put("code", "e2e_required"); put("message", "x") }
        assertEquals(FlowE2EChannel.Inbound.Refused("e2e_required", "x"), channel.handle(err))
        val plain = buildJsonObject { put("channel", "flow"); put("type", "flow.session") }
        assertEquals(FlowE2EChannel.Inbound.Plain(plain), channel.handle(plain))
    }

    @Test
    fun reopenResetsCountersWithAFreshSalt() {
        val channel = FlowE2EChannel(FlowPairing("d", "l", str("pairing_key_hex"), ""))
        val first = channel.openFrame()["salt"]!!.jsonPrimitive.content
        channel.handle(buildJsonObject { put("channel", "flow"); put("v", 1); put("type", "flow.e2e.open"); put("salt", str("daemon_salt_b64")) })
        channel.seal(buildJsonObject { })
        assertEquals(1L, channel.sent)
        val second = channel.openFrame()["salt"]!!.jsonPrimitive.content
        assertNotEquals("a reconnect never reuses the salt", first, second)
        assertFalse(channel.isOpen)
        assertEquals(0L, channel.sent)
    }
}
