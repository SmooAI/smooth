package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.NotConnected
import ai.smoo.smoothflow.app.flow.Refusal
import ai.smoo.smoothflow.app.ui.agentWords
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class MacAgentsTest {
    private var says: () -> String = { """{"work":null,"question":null,"held":false}""" }
    private var asked = 0
    private val agents = MacAgents {
        asked++
        Json.parseToJsonElement(says())
    }

    @Test
    fun `Home says who uses the Mac`() = runTest {
        assertEquals(4.seconds, agents.refresh())
        assertNull(agents.now)
        for ((json, words) in listOf(
            """{"work":{"agent":"ivy","app":"Notes"},"question":null,"held":false}""" to "ivy is using Notes on your Mac",
            """{"work":{"agent":"ivy","app":"Notes"},"question":{"agent":"bob","app":"Mail"},"held":false}""" to "bob wants to use Mail on your Mac",
            """{"work":{"agent":"ivy","app":"Notes"},"held":true}""" to "You have taken over your Mac. ivy waits.",
            """{"held":true,"new":1}""" to "You have taken over your Mac. Agents wait.",
        )) {
            says = { json }
            agents.refresh()
            assertEquals(words, agents.now?.words)
        }
        says = { throw NotConnected() }
        assertEquals(3.seconds, agents.refresh())
        assertNotNull("the line will be back", agents.now)
        says = { throw Refusal("This Mac can't do that yet.") }
        assertEquals(30.seconds, agents.refresh())
        assertNull(agents.now)
        says = { "7" }
        assertEquals("not what it should be", 30.seconds, agents.refresh())
    }

    @Test
    fun `it asks for as long as Home is there`() = runTest {
        says = { """{"work":{"agent":"ivy","app":"Notes"},"held":false}""" }
        val t = launch { agents.follow() }
        runCurrent()
        assertEquals(1, asked)
        advanceTimeBy(8_001)
        assertEquals(3, asked)
        t.cancel()
        advanceTimeBy(60_000)
        assertEquals(3, asked)
    }

    @Test
    fun `the strip says who uses what`() {
        val work = ScreenTalk.Agents.Work("ivy", "Notes")
        assertEquals("ivy is using Notes", agentWords(ScreenTalk.Agents(work)))
        assertEquals("You have taken over. ivy waits.", agentWords(ScreenTalk.Agents(work, isHeld = true)))
        assertEquals("You have taken over. Agents wait.", agentWords(ScreenTalk.Agents(isHeld = true)))
        assertEquals("No agent is at work right now", agentWords(ScreenTalk.Agents()))
    }
}
