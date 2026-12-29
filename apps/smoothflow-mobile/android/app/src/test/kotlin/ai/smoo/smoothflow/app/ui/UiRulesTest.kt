package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.flow.FlowAttention
import ai.smoo.smoothflow.app.flow.FlowSession
import ai.smoo.smoothflow.app.flow.FlowState
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UiRulesTest {
    private fun s(state: FlowState, attention: FlowAttention? = null, kind: String = "claude", detail: String? = null, exit: Int? = null) =
        FlowSession(id = "a", kind = kind, title = "t", state = state, attention = attention, detail = detail, exitCode = exit, updatedAt = Instant.now())

    @Test
    fun `a row says what matters`() {
        assertEquals("question · Which db?", subtitle(s(FlowState.NEEDS_YOU, FlowAttention("question", "Which db?"))))
        assertEquals("question · needs an answer", subtitle(s(FlowState.NEEDS_YOU, FlowAttention("question"))))
        assertEquals("usage limit · resumes at ?", subtitle(s(FlowState.LIMITED, FlowAttention("usage_limit"))))
        assertEquals("crashed · tap to resume", subtitle(s(FlowState.DEAD, FlowAttention("crashed"))))
        assertEquals("a closed terminal is no crash", "closed", subtitle(s(FlowState.DEAD, FlowAttention("crashed"), kind = "shell")))
        assertEquals("done · tap to review", subtitle(s(FlowState.DONE)))
        assertEquals("exited 1 · tap to resume", subtitle(s(FlowState.DEAD, exit = 1)))
        assertEquals("starting…", subtitle(s(FlowState.STARTING)))
        assertTrue(subtitle(s(FlowState.WORKING, detail = "running tests")).startsWith("running tests · "))
    }

    @Test
    fun `state as a shape`() {
        assertEquals(Indicator.ASK, Indicator.of(FlowState.NEEDS_YOU, null))
        assertEquals(Indicator.ON, Indicator.of(FlowState.WORKING, null))
        assertEquals(Indicator.DEAD, Indicator.of(FlowState.DEAD, null))
        assertEquals(Indicator.DONE, Indicator.of(FlowState.DONE, null))
        assertEquals(Indicator.QUIET, Indicator.of(FlowState.IDLE, null))
    }

    @Test
    fun `one key typed into a field`() {
        assertEquals("c", typedInto("", "c"))
        assertEquals("x", typedInto("ab", "axb"))
        assertNull(typedInto("ab", "a"))
        assertNull(typedInto("ab", "abcd"))
        assertNull(typedInto("ab", "xyz"))
    }

    @Test
    fun `pages go back one at a time and a link shows only its own`() {
        val pages = Pages()
        pages.open(HomeRoute.Session("a"))
        pages.open(HomeRoute.Session("a"))
        pages.open(HomeRoute.Session("b"))
        assertEquals(2, pages.stack.size)
        pages.back()
        assertEquals(listOf(HomeRoute.Session("a")), pages.stack)
        pages.show(HomeRoute.Session("c"))
        assertEquals(listOf(HomeRoute.Session("c")), pages.stack)
        pages.back()
        pages.back()
        assertTrue(pages.stack.isEmpty())
    }
}
