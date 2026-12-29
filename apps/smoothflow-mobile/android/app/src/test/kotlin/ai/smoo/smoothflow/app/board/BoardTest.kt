package ai.smoo.smoothflow.app.board

import ai.smoo.smoothflow.app.RepoFile
import java.time.Instant
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

private const val DAY = 86_400L
private const val HOUR = 3_600L

/** Projects as folders, the most recently worked in first (SMOODEV-4315). Twin of `FolderTests.swift` and of the Mac's `BoardTests.swift`. */
class BoardTest {
    private val now = Instant.ofEpochSecond(100 * DAY)

    private fun agent(name: String, by: String? = null, at: Long? = null, root: String? = null, session: String? = null) =
        Agent(name, "claude", isLive = true, isWorking = true, needsYou = false, ago = "1m", summary = "", hasTerminal = true, root = root, session = session, startedBy = by, activeAt = at)

    private fun card(id: String, kind: String = "project", lane: String = "projects", who: Agent? = null, at: Long? = null, helpers: List<String> = emptyList(), project: String? = null) =
        Board.Card(id, kind, lane, title = id, who = who, project = project, helpers = helpers, activeAt = at)

    private fun board(agents: List<Agent>, vararg repos: Board.Repo, closed: List<Agent>? = null) = Board(agents, repos.toList(), closed = closed)

    @Test
    fun `a folder is as recent as what happened in it`() {
        val ada = agent("ada", root = "/busy")
        val b = board(
            listOf(ada, agent("ivy", root = "/new"), agent("twice", root = "/new", session = "s1"), agent("home")),
            Board.Repo("/old", "old", (1..6).map { card("o$it", at = 40 * DAY) }, 40 * DAY),
            Board.Repo("/busy", "busy", listOf(card("goal", who = ada, at = 10 * DAY), card("stale", at = 9 * DAY), card("done", lane = "done", at = 99 * DAY)), 98 * DAY),
            Board.Repo("/new", "new", listOf(card("t", "pearl", "working", at = 99 * DAY), card("left", "pearl", "left-unfinished", at = 3 * DAY)), 99 * DAY),
            Board.Repo("/private/tmp/x", "x", emptyList(), 99 * DAY),
            Board.Repo("/never", "never", emptyList(), 0),
        )
        val all = b.folders(setOf("s1"))
        assertEqual("the most recent first, without experiments and empty ones", listOf("new", "busy", "old"), all.map { it.name })
        assertEquals(listOf("new", "busy", "old", "never"), b.folders(withUnused = true).map { it.name })
        assertEquals(listOf("new", "busy"), all.filter { it.isRecent(now) }.map { it.name })
        assertEqual("a session with a row of its own is not listed twice", listOf("ivy"), all[0].agents.map { it.name })
        assertEquals("t", all[0].doing(now))
        assertEquals(listOf("t"), all[0].recentWork(now).map { it.id })
        assertEqual("an old goal somebody is on stays, a stale one doesn't", listOf("goal"), all[1].listedGoals(now).map { it.card.id })
        assertTrue("ada is on the goal", all[1].agents.isEmpty())
        assertEquals(listOf("home"), b.homeless().map { it.name })
        assertEquals(listOf("1d ago", "2d ago", "60d ago"), all.map { it.lastActive(now) })
        assertEquals(listOf("now", "20m ago", "1h ago", ""), listOf(19 * 60L, 20 * 60L, 119 * 60L, null).map { ago -> all[0].copy(activeAt = ago?.let { now.epochSecond - it } ?: 0).lastActive(now) })
    }

    @Test
    fun `the newest work comes first whichever folder it is in`() {
        fun hours(h: Long) = 100 * DAY - h * HOUR
        val b = board(
            listOf(agent("gift", root = "/rager", at = hours(3)), agent("home", at = hours(5))),
            Board.Repo("/smooth", "smooth", listOf(card("new", at = hours(1)), card("mid", at = hours(4)), card("ages", at = hours(2_000))), hours(0)),
            Board.Repo("/rager", "rager", emptyList(), hours(3)),
            Board.Repo("/docs", "docs", emptyList(), hours(48)),
            Board.Repo("/quiet", "quiet", emptyList(), hours(2_000)),
        )
        assertEquals(listOf("project /smooth new", "agent gift", "project /smooth mid", "agent home", "folder /docs"), b.work(now = now).map { it.id })
    }

    @Test
    fun `helpers stand below the agent that started them`() {
        fun list(vararg agents: Agent) = board(agents.toList()).work().map { w -> (w as Work.ByAgent).let { listOf(it.agent.name) + it.helpers.map(Agent::name) }.joinToString(" ") }
        assertEqual("and lift it up", listOf("app ux art", "else"), list(agent("app", at = 1), agent("ux", by = "app", at = 9), agent("art", by = "ux"), agent("else", at = 5)))
        assertEquals(listOf("ux"), list(agent("ux", by = "gone")))
        assertEqual("nobody is lost in a circle", listOf("a", "b"), list(agent("a", by = "b", at = 2), agent("b", by = "a", at = 1)))
        assertEquals(listOf("self"), list(agent("self", by = "self")))
    }

    @Test
    fun `helpers of a project's agents are on the project`() {
        val ada = agent("ada")
        val bob = agent("bob", by = "ada")
        val b = board(listOf(ada, bob, agent("art", by = "eve"), agent("eve", by = "ada")), Board.Repo("/r", "r", listOf(card("goal", who = ada, at = 1), card("other", who = bob, at = 1))))
        assertEqual("bob has a project already", listOf(setOf("ada", "eve", "art"), setOf("bob")), b.projects.map { p -> p.crew.map { it.name }.toSet() })
        assertEquals("ada", b.projects[0].crew.first().name)
        assertTrue(b.alone.isEmpty())
    }

    @Test
    fun `a project's crew is whoever is on its tasks too, each once and only the running ones`() {
        val (ada, ivy) = agent("ada") to agent("ivy")
        val gone = agent("gone").copy(isLive = false)
        val b = board(
            listOf(ada, ivy, agent("helper")),
            Board.Repo("/r", "r", listOf(card("p", who = ada, helpers = listOf("helper")), card("t1", "pearl", "working", who = ivy, project = "p"), card("t2", "pearl", "working", who = ada, project = "p"), card("t3", "pearl", "working", who = gone, project = "p"))),
        )
        assertEquals(listOf("ada", "ivy", "helper"), b.projects.single().crew.map { it.name })
        assertEqual("its own task before the project", "t2", b.job(ada).card?.id)
        assertEquals("p", b.job(ivy).project?.id)
        assertEquals("p", b.job(agent("helper")).about?.id)
        assertNull(b.job(agent("nobody")).root)
        assertEquals(BoardPlace.OfProject("/r", "p"), b.place("p"))
        assertEquals(BoardPlace.OfAgent("ivy"), b.place("t1"))
        assertNull("it does not run", b.place("t3"))
    }

    @Test
    fun `projects somebody is on come first when nobody says how recent, and finished ones last`() {
        val ada = agent("ada")
        val b = board(listOf(ada), Board.Repo("/r", "r", listOf(card("done", lane = "done", at = 9), card("idle"), card("busy", who = ada), card("").copy(title = ""))))
        assertEquals(listOf("busy", "idle", "done"), b.projects.map { it.card.id })
    }

    @Test
    fun `closed agents stand among the work and the rest are a fold away`() {
        fun closed(name: String, hoursAgo: Long, root: String? = "/r", session: String? = null) =
            agent(name, root = root, session = session, at = 100 * DAY - hoursAgo * HOUR).copy(isLive = false, isWorking = false, hasTerminal = false, ago = "${hoursAgo}h")
        val ada = agent("ada", root = "/r", at = 100 * DAY - 2 * HOUR)
        val repos = arrayOf(Board.Repo("/r", "r", emptyList(), 100 * DAY), Board.Repo("/only", "only", emptyList(), 100 * DAY))
        assertEqual("an older th tells of none", listOf("folder /only", "agent ada"), board(listOf(ada), *repos).work(now = now).map { it.id })

        val max = closed("max", 1)
        var b = board(listOf(ada), *repos, closed = listOf(max, closed("ada", 1), closed("row", 1, session = "s1"), closed("sam", 3, root = "/only"), closed("home", 4, root = null)))
        assertEqual("by time, not twice, and in place of the folder's own line", listOf("agent max", "agent ada", "agent sam", "agent home"), b.work(setOf("s1"), now).map { it.id })
        assertEquals(Work.ByAgent(max, "r"), b.work(setOf("s1"), now).first())
        assertEquals("closed 1h ago", b.known("max")?.doing)
        assertNull("it does not run", b.agent("max"))
        assertTrue("a running one comes before a closed one of that name", b.known("ada")!!.isLive)

        b = board(listOf(ada), *repos, closed = (1L..9).map { closed("c$it", it) })
        assertEquals(Board.CLOSED_LISTED, b.work(now = now).count { it.id.startsWith("agent c") })
        assertEquals(listOf("c7", "c8", "c9"), b.earlierAgents().map { it.name })
    }

    @Test
    fun `an older Mac tells a folder by its cards`() {
        val ada = agent("ada")
        val b = board(listOf(ada, agent("ivy")), Board.Repo("/r", "r", listOf(card("t", "pearl", "working", who = ada, at = 50))))
        assertEquals(listOf(50L), b.folders().map { it.activeAt })
        assertEquals(listOf("ada"), b.folders().first().agents.map { it.name })
        assertEquals(listOf("ivy"), b.homeless().map { it.name })
    }

    @Test
    fun `an agent says what it does and what it runs on`() {
        val ada = agent("ada").copy(model = "claude-opus-5-6")
        assertEquals("Claude Code, Opus 5.6", ada.runsOn)
        assertEquals("Codex", ada.copy(harness = "codex", model = null).runsOn)
        assertEquals(
            listOf("working", "waiting for you", "quiet for 1m", "closed just now"),
            listOf(ada, ada.copy(needsYou = true), ada.copy(isWorking = false), ada.copy(isLive = false, ago = "now")).map { it.doing },
        )
        assertFalse(ada.copy(isLive = false, hasTerminal = false).canBeShown)
    }

    @Test
    fun `models have the names people use`() {
        val names = mapOf(
            "claude-opus-5-6" to "Opus 5.6", "claude-haiku-5-5-20261001" to "Haiku 5.5", "gpt-6.3-astra" to "GPT-6.3 Astra",
            "gpt-5" to "GPT-5", "zai/glm-5" to "zai/glm-5", "" to "",
        )
        assertEquals(names.values.toList(), names.keys.map(Seat::modelTitle))
    }

    @Test
    fun `a card says its references and its tasks`() {
        val c = card("th-1").copy(title = "SMOODEV-1: Faster login")
        assertEquals("SMOODEV-1 · th-1", c.references)
        assertEquals("th-1", c.copy(title = "Faster login").references)
        assertEquals(listOf("No tasks yet", "0 of 1 task", "1 of 2 tasks"), listOf(0 to 0, 0 to 1, 1 to 2).map { (d, t) -> c.copy(done = d, total = t).tasksDone })
    }

    @Test
    fun `reads what the mock Mac sends`() {
        val b = Board.decode(Json.parseToJsonElement(RepoFile.text("apps/smoothflow-mobile/mock/board/board.json")))
        assertTrue(b.projects.isNotEmpty() && b.asks.isNotEmpty())
        assertTrue(b.closedAgents().any { it.name == "max" })
        val s = Story.decode(Json.parseToJsonElement(RepoFile.text("apps/smoothflow-mobile/mock/board/card.json")))
        assertEquals(listOf("plan"), s.docs.map { it.name })
        assertEquals(12, s.changes.single().files.single().added)
    }

    private fun <T> assertEqual(why: String, want: T, got: T) = assertEquals(why, want, got)
}
