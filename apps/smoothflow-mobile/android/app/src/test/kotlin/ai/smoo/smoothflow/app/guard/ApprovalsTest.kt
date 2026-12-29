package ai.smoo.smoothflow.app.guard

import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.flow.NotConnected
import ai.smoo.smoothflow.app.flow.Refusal
import ai.smoo.smoothflow.app.flow.str
import ai.smoo.smoothflow.app.store.MemoryText
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlin.time.Duration.Companion.milliseconds
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** The phone's half of a yes. The Mac's half is in SmoothFlowGuardTests; [GuardVectors] holds the crypto together. */
@OptIn(ExperimentalCoroutinesApi::class)
class ApprovalsTest {
    /** SmoothFlow Guard, as far as the phone notices. */
    private class Guarded {
        val identity = P256.generate()
        val once = P256.generate()
        val answer = P256.generate()
        val secret = ByteArray(32) { 7 }
        val link = PhoneApproval.Link(identity.x963, secret, "Ada's Mac")
        var hello: PhoneApproval.Hello? = null
        var isIn = true
        var questions = emptyList<PhoneApproval.Signed>()
        val said = ArrayList<JsonObject>()
        var problem: Exception? = null

        fun question(by: java.security.KeyPair = identity, phone: String = "phone-1", choices: List<PhoneApproval.Choice> = listOf(PhoneApproval.Choice("l1", "GitHub", "ada"))): PhoneApproval.Signed {
            val raw = Json.encodeToString(PhoneApproval.Question("q1", phone, "ivy", "github.com", null, choices, 1, FlowE2E.b64(once.x963), FlowE2E.b64(answer.x963))).toByteArray()
            return PhoneApproval.Signed(FlowE2E.b64(raw), FlowE2E.b64(by.sign("smooth-vault/phone/question/1".toByteArray() + lengthed(listOf(raw)))))
        }

        fun answer(w: JsonObject): JsonElement {
            said += w
            problem?.let { throw it }
            return when (w.str("do")) {
                "hello" -> JsonObject(emptyMap()).also { hello = Json.decodeFromJsonElement(w.getValue("hello")) }
                "questions" -> Json.encodeToJsonElement(PhoneApproval.Asked(isIn, questions, "${said.size}"))
                else -> JsonObject(emptyMap())
            }
        }

        fun has(what: String) = said.any { it.str("do") == what }

        fun open(s: PhoneApproval.Sealed, question: ByteArray): PhoneApproval.Yes {
            val from = checkNotNull(FlowE2E.unb64(s.from))
            val box = checkNotNull(FlowE2E.unb64(s.box))
            val key = FlowE2E.hkdf(from + answer.x963, P256.agree(answer.private, from), "smooth-vault/phone/answer/1".toByteArray())
            return Cipher.getInstance("AES/GCM/NoPadding").run {
                init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, box, 0, 12))
                updateAAD(sha256(question))
                Json.decodeFromString(String(doFinal(box, 12, box.size - 12)))
            }
        }
    }

    private val mac = Guarded()
    private val kept = MemoryText()
    private val face = PretendKey()
    private fun phone() = Approvals({ face }, kept, 500.milliseconds) { mac.answer(it) }

    private suspend fun connected() = phone().also { assertNull(it.connect(mac.link, "phone-1", "Pixel")) }

    private fun TestScope.follow(a: Approvals, ms: Long = 1) {
        val t = launch { a.follow() }
        advanceTimeBy(ms)
        runCurrent()
        t.cancel()
        runCurrent()
    }

    @Test
    fun `yes opens the vault key for that question only`() = runTest {
        val a = connected()
        val hello = checkNotNull(mac.hello)
        val key = checkNotNull(FlowE2E.unb64(hello.key))
        assertEquals(PhoneApproval.Hello.to(mac.link, "phone-1", "Pixel", key), hello)
        assertEquals(false, a.mac?.isIn)

        mac.questions = listOf(mac.question())
        follow(a)
        assertEquals(true, a.mac?.isIn)
        val w = checkNotNull(a.shown)
        assertNull(a.yes(w, w.question.choices[0]))
        assertEquals(listOf("Sign ivy in to github.com as ada"), face.reasons)
        val sent = mac.said.last { it.str("do") == "yes" }
        assertEquals("q1", sent.str("question"))
        assertEquals("phone-1", sent.str("phone"))
        val signed = checkNotNull(FlowE2E.unb64(sent.text("signed")))
        val sealed = Json.decodeFromJsonElement<PhoneApproval.Sealed>(sent.getValue("sealed"))
        val wrapping = PhoneApproval.wrapping(P256.agree(mac.once.private, key), "phone-1")
        assertEquals(PhoneApproval.Yes("l1", FlowE2E.b64(wrapping)), mac.open(sealed, signed))
        assertThrows(Exception::class.java) { mac.open(sealed, signed + 32) }
        assertNull(a.shown)

        val again = phone()
        again.read()
        assertEquals("it is remembered", a.mac, again.mac)
        again.forget()
        assertNull(phone().also { it.read() }.mac)
        assertTrue("its key is gone too", face.keys.isEmpty())
    }

    @Test
    fun `a question that the Mac did not sign is not shown`() = runTest {
        val a = connected()
        val good = mac.question()
        mac.questions = listOf(
            mac.question(by = P256.generate()), mac.question(phone = "phone-2"), mac.question(choices = emptyList()),
            good.copy(question = "?"), good.copy(signature = ""), PhoneApproval.Signed(FlowE2E.b64("{}".toByteArray()), good.signature),
        )
        follow(a)
        assertEquals(true, a.mac?.isIn)
        assertEquals(emptyList<Approvals.Waiting>(), a.waiting)
        assertNull(a.problem)
    }

    @Test
    fun `without the finger nothing is sent`() = runTest {
        val a = connected()
        mac.questions = listOf(mac.question())
        follow(a)
        val w = checkNotNull(a.shown)
        for ((problem, said) in listOf(FaceProblem.Cancelled() to null, FaceProblem.Said("no finger") to "no finger", FaceProblem.Changed() to "The fingerprints or faces on this phone were changed, so they no longer open the vault. Connect this phone again.")) {
            face.problem = problem
            assertEquals(said, a.yes(w, w.question.choices[0]))
            assertEquals("it still waits", listOf(w), a.waiting)
            assertFalse(mac.has("yes"))
        }
    }

    @Test
    fun `a Mac that answers at once is not asked without end`() = runTest {
        val a = connected()
        follow(a, 2_100)
        assertEquals(5, mac.said.count { it.str("do") == "questions" })
        assertEquals("the first asks for everything", JsonNull, mac.said[1]["seen"])
        assertEquals("then only for what is new", "2", mac.said[2].str("seen"))
    }

    @Test
    fun `no needs no finger, and later isn't an answer`() = runTest {
        val a = connected()
        mac.questions = listOf(mac.question())
        follow(a)
        val w = checkNotNull(a.shown)
        a.putOff(w)
        assertNull(a.shown)
        assertEquals(1, a.waiting.size)
        follow(a)
        assertNull("asked again it is still put off", a.shown)
        a.bringBack()
        assertEquals(w, a.shown)
        assertNull(a.no(w))
        assertTrue(face.reasons.isEmpty())
        val key = FlowE2E.hkdf(ByteArray(0), mac.secret, "smooth-vault/phone/no/1".toByteArray())
        val right = Mac.getInstance("HmacSHA256").run { init(SecretKeySpec(key, "HmacSHA256")); doFinal("smooth-vault/phone/no/1".toByteArray() + lengthed(listOf("q1".toByteArray()))) }
        assertArrayEquals(right, FlowE2E.unb64(mac.said.last().text("proof")))
        assertTrue(a.waiting.isEmpty())
    }

    @Test
    fun `a Mac that refuses or forgot this phone says so`() = runTest {
        val a = phone()
        mac.problem = Refusal("that code isn't on your Mac's screen any more")
        assertEquals("that code isn't on your Mac's screen any more", a.connect(mac.link, "phone-1", "Pixel"))
        assertNull(a.mac)
        assertTrue("no key is left behind", face.keys.isEmpty())
        mac.problem = null
        assertNull(a.connect(mac.link, "phone-1", ""))
        assertEquals("Android phone", mac.hello?.name)
        follow(a)
        assertEquals(true, a.mac?.isIn)
        mac.isIn = false
        follow(a)
        assertEquals("Ada's Mac doesn't know this phone any more. Connect it again there: Settings, Vault.", a.problem)
    }

    @Test
    fun `connecting anew leaves one key, and a failed try keeps the old one`() = runTest {
        val a = connected()
        val first = a.mac
        mac.problem = NotConnected()
        assertEquals("This phone isn't connected to your Mac right now.", a.connect(mac.link, "phone-1", "Pixel"))
        assertEquals(first, a.mac)
        assertEquals(1, face.keys.size)
        mac.problem = null
        assertNull(a.connect(mac.link, "phone-1", "Pixel"))
        assertEquals(1, face.keys.size)
        assertFalse(a.mac?.blob == first?.blob)
    }

    @Test
    fun `questions stay through a short break, and go when the Mac refuses`() = runTest {
        val a = connected()
        mac.questions = listOf(mac.question())
        val t = launch { a.follow() }
        runCurrent()
        assertNotNull(a.shown)
        mac.problem = NotConnected()
        advanceTimeBy(5_000)
        assertNotNull(a.shown)
        mac.problem = Refusal("no vault here")
        advanceTimeBy(5_000)
        assertNull(a.shown)
        assertEquals("no vault here", a.problem)
        mac.problem = null
        advanceTimeBy(20_000)
        assertNotNull(a.shown)
        assertNull(a.problem)
        t.cancel()
    }

    @Test
    fun `turning it off ends the asking`() = runTest {
        val a = connected()
        val t = launch { a.follow() }
        runCurrent()
        a.forget()
        advanceTimeBy(5_000)
        assertTrue(t.isCompleted)
        assertNull(a.mac)
    }

    @Test
    fun `what opens the vault isn't in a log`() = runTest {
        val a = connected()
        assertEquals("Mac(Ada's Mac)", a.mac.toString())
    }
}
