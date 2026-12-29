package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.guard.GuardProblem
import ai.smoo.smoothflow.app.guard.GuardVectors
import ai.smoo.smoothflow.app.guard.P256
import ai.smoo.smoothflow.app.guard.bytes
import ai.smoo.smoothflow.app.guard.privateKey
import ai.smoo.smoothflow.app.guard.text
import ai.smoo.smoothflow.app.guard.x963
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class ScreenLinkTest {
    private val v = GuardVectors.screen
    private val commit = Json.decodeFromString<ScreenLink.Commit>(v.text("commit"))
    private val offer = Json.decodeFromString<ScreenLink.Offer>(v.text("offer"))
    private val reveal = Json.decodeFromString<ScreenLink.Reveal>(v.text("reveal"))

    private fun list(key: String) = (v[key] as JsonArray).map { checkNotNull(FlowE2E.unb64((it as JsonPrimitive).content)) }
    private fun channel(): ScreenLink.Channel {
        val theirs = ScreenLink.bytes(offer.once)
        return ScreenLink.channel(P256.agree(v.privateKey("face"), theirs), P256.agree(v.privateKey("once"), theirs), ScreenLink.transcript(commit, offer))
    }

    @Test
    fun `the handshake is the Mac's`() {
        assertEquals(commit, reveal.commit)
        offer.check(commit, null)
        offer.check(commit, offer.mac)
        val transcript = ScreenLink.transcript(commit, offer)
        assertArrayEquals(v.bytes("transcript"), transcript)
        assertEquals(v.text("digits"), ScreenLink.digits(transcript))
    }

    @Test
    fun `the digits always have six places`() {
        repeat(3000) { assertEquals(7, ScreenLink.digits(byteArrayOf(it.toByte(), (it / 256).toByte())).length) }
    }

    @Test
    fun `sealed messages are the Mac's, both ways`() {
        val c = channel()
        val words = list("words")
        list("fromMac").zip(words) { sealed, plain -> assertArrayEquals(plain, c.open(sealed)) }
        words.zip(list("fromPhone")) { plain, sealed -> assertArrayEquals(sealed, c.seal(plain)) }
    }

    @Test
    fun `a message changed, repeated, moved or left out ends it`() {
        val from = list("fromMac")
        val tampered = "The connection was tampered with."
        fun refused(c: ScreenLink.Channel, b: ByteArray) = assertEquals(tampered, assertThrows(GuardProblem::class.java) { c.open(b) }.text)
        refused(channel(), from[0].copyOf().also { it[0] = (it[0] + 1).toByte() })
        refused(channel(), from[0].copyOf(5))
        refused(channel(), ByteArray(0))
        refused(channel(), from[1])
        refused(channel(), list("fromPhone")[0])
        val c = channel()
        c.open(from[0])
        refused(c, from[0])
    }

    @Test
    fun `an offer from anybody else is refused`() {
        fun refused(o: ScreenLink.Offer, known: String? = null, to: ScreenLink.Commit = commit) = assertThrows(GuardProblem::class.java) { o.check(to, known) }.text
        val untrusted = "The Mac's answer couldn't be trusted."
        assertEquals(untrusted, refused(offer.copy(name = "Another")))
        assertEquals(untrusted, refused(offer.copy(once = FlowE2E.b64(P256.generate().x963))))
        assertEquals(untrusted, refused(offer.copy(mac = FlowE2E.b64(P256.generate().x963))))
        assertEquals(untrusted, refused(offer.copy(signature = FlowE2E.b64(ByteArray(64)))))
        assertEquals("a recorded one", untrusted, refused(offer, to = reveal.copy(phone = "phone-2").commit))
        assertEquals("This isn't the Mac you allowed before. If you set it up again, tap \"Forget the Mac from before\", then compare the numbers.", refused(offer, known = FlowE2E.b64(P256.generate().x963)))
        assertEquals("Update SmoothFlow here and on the Mac.", refused(offer.copy(once = "?")))
    }

    @Test
    fun `every reveal has its own salt`() {
        val once = FlowE2E.b64(P256.generate().x963)
        fun made() = ScreenLink.Reveal("p", "n", once, once)
        assert(made().commit != made().commit)
    }
}
