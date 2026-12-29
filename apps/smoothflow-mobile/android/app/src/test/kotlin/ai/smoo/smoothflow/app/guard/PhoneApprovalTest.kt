package ai.smoo.smoothflow.app.guard

import ai.smoo.smoothflow.app.flow.FlowE2E
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** Held against what the Mac's own code says ([GuardVectors]), and against somebody in between. */
class PhoneApprovalTest {
    private val v = GuardVectors.approval
    private val link = PhoneApproval.Link.parse(v.text("link"))
    private val asked = Json.decodeFromString<PhoneApproval.Asked>(v.text("asked"))
    private val signed = asked.questions.single()
    private val question = signed.opened(v.bytes("mac"), "phone-1")

    private fun refused(what: () -> Unit) = assertThrows(GuardProblem::class.java, what).text

    @Test
    fun `the code from the Mac is read`() {
        assertArrayEquals(v.bytes("mac"), link.mac)
        assertArrayEquals(v.bytes("secret"), link.secret)
        assertEquals(v.text("linkName"), link.name)
        assertEquals(v.text("linkName"), PhoneApproval.Link.parse("  ${v.text("link")}\n").name)
    }

    @Test
    fun `a wrong code is refused in words`() {
        val good = v.text("link")
        assertEquals("That isn't a code for approvals.", refused { PhoneApproval.Link.parse("smoothflow://pair?v=1") })
        assertEquals("That code is from a newer SmoothFlow. Update this app.", refused { PhoneApproval.Link.parse(good.replace("v=1", "v=2")) })
        val damaged = "That code is damaged. Show a new one on your Mac."
        val k = good.substringAfter("k=").substringBefore('&')
        val s = good.substringAfter("s=").substringBefore('&')
        for (bad in listOf(good.replace(k, ""), good.replace(k, k.dropLast(4) + "AAAA"), good.replace(s, s.drop(4)), good.replace(s, "%zz"), good.replace("&s=", "&t="))) assertEquals(damaged, refused { PhoneApproval.Link.parse(bad) })
        assertEquals("your Mac", PhoneApproval.Link.parse(good.substringBefore("&n=")).name)
        assertFalse(PhoneApproval.Link.looksLike("https://example.com/?x=smoothflow://approvals?"))
        assertTrue(PhoneApproval.Link.looksLike(" $good"))
    }

    @Test
    fun `the phone's hello is the one the Mac expects`() {
        val theirs = Json.decodeFromString<PhoneApproval.Hello>(v.text("hello"))
        assertEquals(theirs, PhoneApproval.Hello.to(link, theirs.phone, theirs.name, checkNotNull(FlowE2E.unb64(theirs.key))))
        // The proof is for this phone and this key only.
        assertFalse(theirs.proof == PhoneApproval.Hello.to(link, "phone-2", theirs.name, checkNotNull(FlowE2E.unb64(theirs.key))).proof)
    }

    @Test
    fun `no is said without a finger, for one question`() {
        val lasting = PhoneApproval.lasting(link.secret)
        assertArrayEquals(v.bytes("lasting"), lasting)
        assertArrayEquals(v.bytes("no"), PhoneApproval.no("q1", lasting))
        assertFalse(PhoneApproval.no("q2", lasting).contentEquals(v.bytes("no")))
    }

    @Test
    fun `a question from the Mac is opened`() {
        assertTrue(asked.connected)
        assertEquals("s1", asked.seen)
        assertEquals("ivy", question.agent)
        assertEquals("example.com", question.around)
        assertEquals(listOf("GitHub", "Work"), question.choices.map { it.title })
        assertEquals(1_900_000_000L, question.until)
    }

    @Test
    fun `a question that somebody else made or changed is refused`() {
        val stranger = "This question didn't come from your Mac."
        val mac = v.bytes("mac")
        val raw = String(checkNotNull(FlowE2E.unb64(signed.question)))
        assertEquals(stranger, refused { signed.copy(question = FlowE2E.b64(raw.replace("github.com", "evil.com").toByteArray())).opened(mac, "phone-1") })
        assertEquals(stranger, refused { signed.opened(P256.generate().x963, "phone-1") })
        assertEquals(stranger, refused { signed.copy(signature = FlowE2E.b64(ByteArray(64))).opened(mac, "phone-1") })
        assertEquals(stranger, refused { signed.copy(signature = "?").opened(mac, "phone-1") })
        assertEquals("This question is for another phone.", refused { signed.opened(mac, "phone-2") })
        // Signed, but as something else: the label is part of what is signed.
        val signer = P256.generate()
        assertEquals(stranger, refused { PhoneApproval.Signed(signed.question, FlowE2E.b64(signer.sign(raw.toByteArray()))).opened(signer.x963, "phone-1") })
    }

    private fun open(sealed: PhoneApproval.Sealed, question: ByteArray): PhoneApproval.Yes {
        val (from, box) = checkNotNull(FlowE2E.unb64(sealed.from)) to checkNotNull(FlowE2E.unb64(sealed.box))
        val answerTo = checkNotNull(FlowE2E.unb64(this.question.answerTo))
        val key = FlowE2E.hkdf(from + answerTo, P256.agree(v.privateKey("answerKey"), from), "smooth-vault/phone/answer/1".toByteArray())
        val plain = Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, box, 0, 12))
            updateAAD(sha256(question))
            doFinal(box, 12, box.size - 12)
        }
        return Json.decodeFromString(String(plain))
    }

    @Test
    fun `a yes opens as the Mac's own does, and only for its question`() {
        val asked = checkNotNull(FlowE2E.unb64(signed.question))
        val key = PhoneApproval.wrapping(P256.agree(v.privateKey("phoneKey"), checkNotNull(FlowE2E.unb64(question.half))), "phone-1")
        assertArrayEquals(v.bytes("wrapping"), key)
        val theirs = open(Json.decodeFromString(v.text("sealed")), asked)
        assertEquals("b", theirs.choice)
        assertEquals(v.text("wrapping"), theirs.key)
        val yes = PhoneApproval.Yes("b", FlowE2E.b64(key))
        val sealed = PhoneApproval.seal(yes, question, asked)
        assertEquals(yes, open(sealed, asked))
        assertThrows(java.security.GeneralSecurityException::class.java) { open(sealed, "another".toByteArray()) }
        assertFalse(sealed == PhoneApproval.seal(yes, question, asked))
        assertEquals(setOf("from", "box"), (Json.parseToJsonElement(Json.encodeToString(sealed)) as JsonObject).keys)
    }

    @Test
    fun `the vault's key is never in a log`() = assertFalse(PhoneApproval.Yes("b", "secret").toString().contains("secret"))
}
