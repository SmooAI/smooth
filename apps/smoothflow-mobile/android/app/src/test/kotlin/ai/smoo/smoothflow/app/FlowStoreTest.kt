package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowAttention
import ai.smoo.smoothflow.app.flow.FlowBucket
import ai.smoo.smoothflow.app.flow.FlowConnection
import ai.smoo.smoothflow.app.flow.FlowDaemonInfo
import ai.smoo.smoothflow.app.flow.FlowError
import ai.smoo.smoothflow.app.flow.FlowEvent
import ai.smoo.smoothflow.app.flow.FlowHandoff
import ai.smoo.smoothflow.app.flow.FlowHarness
import ai.smoo.smoothflow.app.flow.FlowInbound
import ai.smoo.smoothflow.app.flow.FlowListSection
import ai.smoo.smoothflow.app.flow.FlowScreen
import ai.smoo.smoothflow.app.flow.FlowSession
import ai.smoo.smoothflow.app.flow.FlowState
import ai.smoo.smoothflow.app.flow.FlowStoreState
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The session reducer. Twin of iOS FlowStoreTests. */
class FlowStoreTest {
    private fun s(id: String, state: FlowState, updated: Long = 0, attention: FlowAttention? = null) =
        FlowSession(id = id, title = id, state = state, attention = attention, updatedAt = Instant.ofEpochSecond(updated))

    @Test
    fun `a replayed event is not appended twice`() {
        var st = FlowStoreState().apply(FlowInbound.Hello(FlowDaemonInfo(), listOf(s("a", FlowState.WORKING))))
        val e = FlowEvent("a-0", "a", Instant.EPOCH, "user", "run the tests")
        st = st.apply(FlowInbound.Event(e)).apply(FlowInbound.Event(e.copy(text = "replayed on reconnect")))
        assertEquals("the engine replays events on every (re)connect; the list is keyed by id", listOf("a-0"), st.events("a").map { it.id })
        assertEquals("run the tests", st.events("a").single().text)
        st = st.apply(FlowInbound.Event(FlowEvent("a-1", "a", Instant.EPOCH, "agent", "On it")))
        assertEquals(listOf("a-0", "a-1"), st.events("a").map { it.id })
    }

    @Test
    fun `hello and the harnesses frame drive the picker`() {
        assertEquals("before any hello the composer still has a kind", "claude", FlowStoreState().defaultKind)
        var st = FlowStoreState().apply(
            FlowInbound.Hello(
                FlowDaemonInfo(),
                emptyList(),
                listOf(FlowHarness("th-code", hidden = true, orderIndex = 0), FlowHarness("opencode", installed = false, orderIndex = 1, reason = "not on PATH"), FlowHarness("codex", orderIndex = 2)),
            ),
        )
        assertEquals("hidden dropped, order kept", listOf("opencode", "codex"), st.harnesses.map { it.name })
        assertEquals("first installed", "codex", st.defaultKind)
        st = st.apply(FlowInbound.Harnesses(listOf(FlowHarness("claude", orderIndex = 0), FlowHarness("codex", orderIndex = 1))))
        assertEquals("flow.harnesses replaces the list", listOf("claude", "codex"), st.harnesses.map { it.name })
        assertEquals("claude", st.defaultKind)
    }

    @Test
    fun `hello replaces everything and orders needs-you first`() {
        var st = FlowStoreState().apply(FlowInbound.Session(s("stale", FlowState.WORKING)))
        st = st.apply(
            FlowInbound.Hello(
                FlowDaemonInfo("1", "studio"),
                listOf(
                    s("done", FlowState.DONE, 50), s("work-old", FlowState.WORKING, 10), s("idle", FlowState.IDLE, 90),
                    s("needs", FlowState.NEEDS_YOU, 1, FlowAttention("permission", requestId = "r")), s("limited", FlowState.LIMITED, 5), s("work-new", FlowState.WORKING, 20),
                ),
            ),
        )
        assertNull(st.sessions["stale"])
        assertEquals(listOf("needs", "limited", "work-new", "work-old", "idle", "done"), st.ordered.map { it.id })
        assertEquals(FlowConnection.Connected, st.connection)
        assertEquals("studio", st.daemon!!.machineLabel)
    }

    @Test
    fun `buckets, counts, filter`() {
        val st = FlowStoreState().apply(
            FlowInbound.Hello(
                FlowDaemonInfo(),
                listOf(s("a", FlowState.NEEDS_YOU), s("b", FlowState.LIMITED), s("c", FlowState.WORKING), s("d", FlowState.STARTING), s("e", FlowState.DONE), s("f", FlowState.DEAD), s("g", FlowState.IDLE)),
            ),
        )
        assertEquals(2, st.count(FlowBucket.NEEDS_YOU))
        assertEquals(2, st.count(FlowBucket.WORKING))
        assertEquals(2, st.count(FlowBucket.DONE))
        assertEquals(1, st.count(FlowBucket.IDLE))
        assertEquals(2, st.needsYouCount)
        assertEquals(setOf("c", "d"), st.copy(filter = FlowBucket.WORKING).visible.map { it.id }.toSet())
        assertEquals(7, st.visible.size)
    }

    // Sections (th-741245, Client Spec §4). Twin of the iOS FlowStoreTests section cases.

    private fun p(id: String, state: FlowState, project: String?, kind: String = "claude", updated: Long) =
        FlowSession(id = id, kind = kind, title = id, project = project, state = state, updatedAt = recent.plusSeconds(updated))

    /** Today, and in one ten-minute slot: the order of projects goes by those. */
    private val recent = Instant.ofEpochSecond(Instant.now().epochSecond / 600 * 600 - 600)

    private fun fleet() = listOf(
        p("smooth-work", FlowState.WORKING, "/dev/smooth", updated = 30),
        p("smooai-work", FlowState.WORKING, "/dev/smooai/", updated = 40),
        p("smooth-needs", FlowState.NEEDS_YOU, "/dev/smooth", updated = 1),
        p("smooai-limited", FlowState.LIMITED, "/dev/smooai", updated = 2),
        p("smooth-done", FlowState.DONE, "/dev/smooth", updated = 50),
        p("sh", FlowState.WORKING, "/dev/smooai", kind = "shell", updated = 99),
        p("loose", FlowState.IDLE, null, updated = 5),
    )

    @Test
    fun `sections pin needs-you, then group by project, shells last`() {
        val st = FlowStoreState().apply(FlowInbound.Hello(FlowDaemonInfo(), fleet()))
        val sections = st.sections
        assertEquals(
            "pinned first; projects in first-seen order of the phone's ordered list; shells last even when freshest",
            listOf("needs-you", "smooai", "smooth", "no project", "shells"),
            sections.map { it.name },
        )
        assertEquals(
            listOf(FlowListSection.Kind.NEEDS_YOU, FlowListSection.Kind.PROJECT, FlowListSection.Kind.PROJECT, FlowListSection.Kind.PROJECT, FlowListSection.Kind.SHELLS),
            sections.map { it.kind },
        )
        assertEquals("needs-you incl. usage-limited, across projects", listOf("smooth-needs", "smooai-limited"), sections[0].sessions.map { it.id })
        assertEquals(2, sections[0].needsYou)
        assertEquals("a trailing slash is the same project", listOf("smooai-work"), sections[1].sessions.map { it.id })
        assertEquals("smooai's limited session waits up in the pinned section", 1, sections[1].needsYou)
        assertEquals("inside a group: the ordered list's order", listOf("smooth-work", "smooth-done"), sections[2].sessions.map { it.id })
        assertEquals(1, sections[2].needsYou)
        assertEquals(0, sections[3].needsYou)
        assertEquals(listOf("sh"), sections[4].sessions.map { it.id })
        val ids = sections.flatMap { s -> s.sessions.map { it.id } }
        assertEquals("a session appears once — not again under its project", ids.size, ids.toSet().size)
        assertEquals(st.ordered.map { it.id }.toSet(), ids.toSet())
        assertEquals("section ids are unique (they key the LazyColumn)", sections.size, sections.map { it.id }.toSet().size)
    }

    @Test
    fun `sections follow the filter and hide empty groups`() {
        val st = FlowStoreState().apply(FlowInbound.Hello(FlowDaemonInfo(), fleet()))
        val working = st.copy(filter = FlowBucket.WORKING).sections
        assertEquals("no pinned section and no empty groups under a filter", listOf("smooai", "smooth", "shells"), working.map { it.name })
        assertEquals(listOf(0, 0, 0), working.map { it.needsYou })
        assertEquals(listOf("needs-you"), st.copy(filter = FlowBucket.NEEDS_YOU).sections.map { it.name })
        assertEquals(listOf("smooth"), st.copy(filter = FlowBucket.DONE).sections.map { it.name })
        assertTrue(FlowStoreState().sections.isEmpty())
    }

    @Test
    fun `a project named shells stays apart from shells`() {
        val sections = FlowListSection.build(listOf(p("a", FlowState.WORKING, "/dev/shells", updated = 2), p("b", FlowState.WORKING, "/dev/x", kind = "shell", updated = 1)))
        assertEquals(listOf(FlowListSection.Kind.PROJECT, FlowListSection.Kind.SHELLS), sections.map { it.kind })
        assertEquals(2, sections.map { it.id }.toSet().size)
    }

    @Test
    fun `session update, attention, removal`() {
        var st = FlowStoreState().apply(FlowInbound.Hello(FlowDaemonInfo(), listOf(s("a", FlowState.WORKING))))
        st = st.apply(FlowInbound.Attention("a", FlowAttention("permission", "git push", requestId = "rq")))
        assertEquals("rq", st.sessions["a"]!!.attention!!.requestId)
        st = st.apply(FlowInbound.Session(s("a", FlowState.NEEDS_YOU, attention = FlowAttention("permission", requestId = "rq"))))
        assertEquals(FlowState.NEEDS_YOU, st.sessions["a"]!!.state)
        st = st.apply(FlowInbound.Screen(FlowScreen("a", 80, 24, "x")))
            .apply(FlowInbound.Event(FlowEvent("e1", "a", kind = "tool", text = "Edit")))
            .apply(FlowInbound.Handoff("a", FlowHandoff()))
            .apply(FlowInbound.SessionRemoved("a"))
        assertNull(st.sessions["a"])
        assertNull(st.screens["a"])
        assertTrue(st.events("a").isEmpty())
        assertNull(st.handoffs["a"])
        assertNull(st.apply(FlowInbound.Attention("ghost", null)).sessions["ghost"])
    }

    @Test
    fun `local steer, errors, clear attention`() {
        var st = FlowStoreState().apply(FlowInbound.Hello(FlowDaemonInfo(), listOf(s("a", FlowState.NEEDS_YOU, attention = FlowAttention("permission", requestId = "r")))))
        st = st.appendLocalSteer("a", "also make it idempotent")
        assertEquals("user", st.events("a").last().kind)
        st = st.apply(FlowInbound.Event(FlowEvent("e", "a", kind = "agent", text = "Done.")))
        assertEquals(listOf("user", "agent"), st.events("a").map { it.kind })
        st = st.apply(FlowInbound.Error(FlowError(null, "boom", "bad")))
        assertEquals("boom: bad", st.lastError)
        st = st.clearAttention("a")
        assertNull(st.sessions["a"]!!.attention)
        assertEquals(FlowState.WORKING, st.sessions["a"]!!.state)
        assertEquals(0, st.needsYouCount)
        assertNull(st.apply(FlowInbound.Hello(FlowDaemonInfo(), emptyList())).lastError)
    }

    /** th-89eb13: titles abbreviate against the daemon's home once hello says it. */
    @Test
    fun `home comes from the hello`() {
        assertEquals(ai.smoo.smoothflow.app.flow.FlowClientRules.REMOTE_HOME, FlowStoreState().home)
        val raw = """{"channel":"flow","type":"flow.hello","daemon":{"version":"1","machine_label":"studio","home":"/Users/me"},"sessions":[]}"""
        val st = FlowStoreState().apply(ai.smoo.smoothflow.app.flow.FlowFrames.decode(raw)!!)
        assertEquals("/Users/me", st.home)
        val old = FlowStoreState().apply(ai.smoo.smoothflow.app.flow.FlowFrames.decode("""{"type":"flow.hello","daemon":{"version":"1"},"sessions":[]}""")!!)
        assertEquals(ai.smoo.smoothflow.app.flow.FlowClientRules.REMOTE_HOME, old.home)
    }

    /** SMOODEV-4136: the error banner's dismiss clears it; a dropped socket ends every page load. */
    @Test
    fun `dismissing the error and a drop ending page loads`() {
        val store = ai.smoo.smoothflow.app.flow.FlowStore()
        store.apply(FlowInbound.Error(FlowError(null, "harness_unavailable", "no opencode")))
        assertEquals("harness_unavailable: no opencode", store.value.lastError)
        store.dismissError()
        assertNull(store.value.lastError)

        val base = ai.smoo.smoothflow.app.flow.DiffBase.TURN
        assertTrue(store.beginPage("a", base, "x.rs"))
        store.endAllPages()
        assertTrue("no page stays loading after a drop", !store.value.isPageLoading("a", base, "x.rs"))
        assertTrue("the page can be asked for again", store.beginPage("a", base, "x.rs"))
    }

    @Test
    fun `what ended a day ago is folded away unless asked for`() {
        val now = Instant.ofEpochSecond(1_000_000)
        val old = s("old", FlowState.DONE, 1_000_000 - 90_000)
        val fresh = s("fresh", FlowState.DONE, 1_000_000 - 60)
        val waiting = s("waiting", FlowState.NEEDS_YOU, 1)
        val sections = FlowListSection.build(listOf(waiting, fresh, old), endedBefore = now.minusSeconds(86_400))
        assertEquals(listOf(FlowListSection.Kind.NEEDS_YOU, FlowListSection.Kind.PROJECT, FlowListSection.Kind.ENDED), sections.map { it.kind })
        assertEquals(listOf("old"), sections.last().sessions.map { it.id })
        assertEquals("what waits for a person never folds away", listOf("waiting"), sections.first().sessions.map { it.id })
        assertEquals(1, FlowListSection.build(listOf(old)).size)
    }
}
