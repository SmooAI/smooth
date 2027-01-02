package ai.smoo.smoothflow.app.board

import ai.smoo.smoothflow.app.flow.Refusal
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TestTimeSource
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Twin of `ConversationTests.swift`. */
class TalkingTest {
    private fun page(vararg items: Triple<String, String, String>, from: Int = 0, to: Int, isStart: Boolean = false, isWorking: Boolean = false, question: String = ""): String {
        val all = items.joinToString(",") { (id, by, text) -> """{"id":"$id","by":"$by","text":"$text"}""" }
        return """{"items":[$all],"from":$from,"to":$to,"is_start":$isStart,"is_working":$isWorking,"can_type":true$question}"""
    }

    /** Answers in turn, and keeps what was asked. */
    private class Mac(vararg answers: Any) {
        val answers = answers.toMutableList()
        val asked = mutableListOf<Pair<String, JsonObject>>()
        val clock = TestTimeSource()
        val talking = Talking("ada", clock) { what, with ->
            asked += what to with
            when (val next = this.answers.removeAt(0)) {
                is Exception -> throw next
                else -> Json.parseToJsonElement(next as String)
            }
        }

        fun with(key: String) = asked.map { it.second[key]?.jsonPrimitive?.content }
    }

    private fun Talking.told() = conversation?.items?.map { "${it.by.name.lowercase()}: ${it.text}" }.orEmpty()
    private fun json(s: String): JsonElement = Json.parseToJsonElement(s)
    private fun test(work: suspend () -> Unit) = runBlocking { withTimeout(10.seconds) { work() } }

    @Test
    fun `what is new is added, and what was unfinished is replaced`() = test {
        val mac = Mac(
            page(Triple("0", "you", "hi"), Triple("10", "work", "Ran a command"), to = 10, isWorking = true),
            page(Triple("10", "work", "Ran 2 commands"), Triple("30", "agent", "Done"), from = 10, to = 40),
            page(from = 40, to = 40),
        )
        repeat(3) { mac.talking.read() }
        assertEquals(listOf("you: hi", "work: Ran 2 commands", "agent: Done"), mac.talking.told())
        assertFalse(mac.talking.isWorking)
        assertEquals(listOf(null, "10", "40"), mac.with("after"))
    }

    @Test
    fun `another log starts anew`() = test {
        val mac = Mac(page(Triple("0", "you", "old"), to = 10), page(Triple("0", "you", "new"), to = 5, isStart = true))
        repeat(2) { mac.talking.read() }
        assertEquals(listOf("you: new"), mac.talking.told())
    }

    @Test
    fun `earlier goes before, and only once`() = test {
        val mac = Mac(page(Triple("50", "you", "b"), from = 50, to = 60), page(Triple("0", "you", "a"), Triple("50", "you", "b"), to = 50, isStart = true))
        mac.talking.read()
        repeat(2) { mac.talking.readEarlier() }
        assertEquals(listOf("you: a", "you: b"), mac.talking.told())
        assertEquals("the start is there", listOf(null, "50"), mac.with("before"))
        assertEquals(60L, mac.talking.conversation?.to)
    }

    @Test
    fun `what is sent shows until it is in the log`() = test {
        val mac = Mac(
            page(Triple("0", "you", "go on"), to = 10), """{"note":""}""", page(from = 10, to = 10),
            page(Triple("10", "you", "go  on\\n"), from = 10, to = 20, isWorking = true),
        )
        mac.talking.read()
        assertTrue(mac.talking.say("go on"))
        assertEquals("the same words from before aren't it", listOf("go on"), mac.talking.sent.map { it.text })
        mac.talking.read()
        assertTrue(mac.talking.sent.isEmpty())
        assertEquals("say" to json("""{"agent":"ada","text":"go on"}"""), mac.asked[1])
    }

    @Test
    fun `a command that is never in the log goes after a while`() = test {
        val mac = Mac(page(to = 10), "{}", page(from = 10, to = 10), page(from = 10, to = 10))
        mac.talking.read()
        mac.talking.say("/compact")
        assertEquals(1, mac.talking.sent.size)
        mac.clock += 16.seconds
        mac.talking.read()
        assertTrue(mac.talking.sent.isEmpty())
    }

    private val asks = ""","question":{"id":"q","text":"Which?","options":["Redis\nShared\nby all","Type something","Chat about this"],"takes_words":true}"""

    @Test
    fun `an answer goes to the question that was shown`() = test {
        val mac = Mac(page(to = 10, question = asks), "{}", page(from = 10, to = 10, question = asks), page(from = 10, to = 10, question = asks))
        mac.talking.read()
        val question = mac.talking.question!!
        assertEquals("words of one's own go in the composer", listOf(Conversation.Question.Choice(0, "Redis", "Shared\nby all"), Conversation.Question.Choice(2, "Chat about this", "")), question.choices)
        mac.talking.choose(2, question)
        assertNull("gone at once, though the screen still shows it", mac.talking.question)
        assertEquals("answer" to json("""{"agent":"ada","question":"q","option":2}"""), mac.asked[1])
        mac.clock += 4.seconds
        mac.talking.read()
        assertEquals("the very same can be asked again", "q", mac.talking.question?.id)
    }

    @Test
    fun `an answer in one's own words is no message of its own`() = test {
        val mac = Mac(page(to = 10, question = asks), "{}", page(from = 10, to = 10))
        mac.talking.read()
        assertTrue(mac.talking.say("In the keychain"))
        assertTrue(mac.talking.sent.isEmpty())
        assertNull(mac.talking.question)
    }

    @Test
    fun `files from the phone go by their names`() {
        assertEquals("Look at /this" to listOf("Photo-1.jpg", "My notes.pdf"), Conversation.parts("Look at /this\n/Users/you/.smooth/phone-files/A1/Photo-1.jpg\n/Users/you/.smooth/phone-files/B2/My notes.pdf"))
        assertEquals("/compact" to emptyList<String>(), Conversation.parts("/compact"))
    }

    @Test
    fun `why it did not work`() = test {
        val mac = Mac(Refusal("Update Smooth on it."), page(to = 10), Refusal("ada asks something first"), java.io.IOException())
        mac.talking.read()
        assertEquals("Update Smooth on it.", mac.talking.problem)
        mac.talking.read()
        assertNull(mac.talking.problem)
        assertFalse(mac.talking.say("hm"))
        assertEquals("ada asks something first", mac.talking.refusal)
        assertTrue(mac.talking.sent.isEmpty())
        mac.talking.stop()
        assertEquals(BoardStore.LOST, mac.talking.refusal)
        assertFalse(mac.talking.isBusy)
    }

    @Test
    fun `a step says what was asked and what came back`() = test {
        val mac = Mac("""{"title":"npm test","asked":"npm test","came_back":"ok"}""")
        mac.talking.detail(Conversation.Step("7.1", "npm test", isRunning = false, isFailed = false))
        assertEquals(Talking.Detail("npm test", "npm test", "ok"), mac.talking.details["7.1"])
        assertEquals("talk" to json("""{"agent":"ada","step":"7.1"}"""), mac.asked.single())
    }

    @Test
    fun `another Mac has other conversations`() {
        val store = BoardStore { _, _ -> json("{}") }
        val before = store.talking("ada")
        assertTrue(before === store.talking("ada"))
        store.reset()
        assertFalse(before === store.talking("ada"))
    }
}
