package ai.smoo.smoothflow.app.board

import ai.smoo.smoothflow.app.flow.Refusal
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Twin of `BoardStoreTests.swift`. */
class BoardStoreTest {
    private val overview =
        """{"me":"me","harnesses":["claude"],"agents":[{"name":"bob","harness":"codex","is_live":true,"is_working":false,"needs_you":true,"question":"Which?","ago":"4m","summary":"","has_terminal":true}],"repos":[{"root":"/r","project":"r","cards":[{"id":"p","kind":"project","lane":"projects","title":"SMOODEV-1: Faster login","who":null,"project":null,"helpers":["bob"],"waits_for":[],"ago":"1m","done":0,"total":2}]}]}"""
    private val asked = mutableListOf<Pair<String, JsonElement>>()

    private fun json(s: String) = Json.parseToJsonElement(s)
    private fun store(answers: suspend (String) -> String) = BoardStore { what, with ->
        asked += what to with
        json(answers(what))
    }

    private fun test(work: suspend kotlinx.coroutines.CoroutineScope.() -> Unit) = runBlocking { withTimeout(10.seconds) { work() } }

    @Test
    fun `an answer goes to who asked, about their project`() = test {
        val store = store { if (it.isEmpty()) overview else """{"note":"sent"}""" }
        store.refresh()
        val board = store.state.value.board!!
        assertEquals(listOf("Faster login"), board.projects.map { it.title })
        assertEquals(Outcome.Done(BoardStore.Answer(note = "sent")), store.send("the blue one", board.asks.single().who))
        assertEquals("and the board is read again", listOf("", "send", ""), asked.map { it.first })
        assertEquals(json("""{"root":"/r","to":"bob","body":"the blue one","about":"p"}"""), asked[1].second)
    }

    @Test
    fun `nothing is sent to an agent when there is no board`() = test {
        val store = store { overview }
        store.refresh()
        val bob = store.state.value.board!!.agents.single()
        store.reset()
        assertEquals(Outcome.Failed("bob is not running any more."), store.send("hi", bob))
        assertEquals(1, asked.size)
    }

    @Test
    fun `the pearls and where each one opens`() = test {
        val graph = """{"projects":[{"name":"r","partOf":null,"path":"/r"}],"pearls":[{"id":"x","project":"r","title":"Quieter","status":"open","priority":2,"kind":"task","parent":null,"created":"2026-12-20","updated":"2026-12-24"}],"links":[]}"""
        val store = store { if (it == "graph") graph else if (it.isEmpty()) overview else """{"note":"started"}""" }
        store.refresh()
        val data = (store.graph() as Outcome.Done).value
        assertEquals(listOf("Quieter"), data.pearls.map { it.title })
        assertEquals(mapOf("r" to "/r"), data.roots)
        store.start(StoryKey("/r", "x"), "go", on = "claude")
        assertEquals(json("""{"root":"/r","id":"x","said":"go","on":"claude"}"""), asked.first { it.first == "start" }.second)
        store.start(StoryKey("/r", "x"), "go")
        assertEquals(json("""{"root":"/r","id":"x","said":"go","on":null}"""), asked.last { it.first == "start" }.second)
    }

    @Test
    fun `what a start sends`() = test {
        val store = store { if (it.isEmpty()) overview else """{"root":"/dev/x","agent":"scale-recipes","note":"started"}""" }
        val codex = Seat("lead", "codex", "gpt-6.3-astra", "high")
        val answer = store.begin(Start(" go\n", Start.Place.New(" x "), Team(codex), trust = true)) as Outcome.Done
        assertEquals("scale-recipes", answer.value.agent)
        assertEquals(json("""{"said":"go","folder":"x","on":"codex:gpt-6.3-astra@high","trust":true}"""), asked[0].second)
        store.begin(Start("go", Start.Place.Clone("a/b")))
        assertEquals(json("""{"said":"go","clone":"a/b","trust":false}"""), asked[2].second)
    }

    @Test
    fun `a refusal is told and a lost connection keeps what was known`() = test {
        var fails: Exception? = null
        val store = store { fails?.let { e -> throw e }; overview }
        store.refresh()
        fails = CancellationException("the socket went")
        store.refresh()
        assertNotNull(store.state.value.board)
        assertNull(store.state.value.problem)
        val bob = store.state.value.board!!.agents.single()
        assertEquals(Outcome.Failed(BoardStore.LOST), store.send("hi", bob))
        fails = Refusal("Update the Mac.")
        store.refresh()
        assertEquals("Update the Mac.", store.state.value.problem)
        assertEquals(Outcome.Failed("Update the Mac."), store.send("hi", bob))
        fails = null
        store.refresh()
        assertNull("and it is forgotten when the Mac answers", store.state.value.problem)
    }

    @Test
    fun `an answer that can't be read is a problem, not a crash`() = test {
        val store = store { """{"agents":"no"}""" }
        store.refresh()
        assertEquals(BoardStore.UNREADABLE, store.state.value.problem)
        assertEquals(Outcome.Failed(BoardStore.UNREADABLE), store.file("/a", "/r"))
    }

    @Test
    fun `an old answer doesn't undo a new one, nor bring back the last Mac`() = test {
        val gates = List(3) { CompletableDeferred<String>() }
        var n = 0
        val store = BoardStore { _, _ -> json(gates[n++].await()) }
        val first = launch { store.refresh() }
        while (n < 1) kotlinx.coroutines.yield()
        val second = launch { store.refresh() }
        while (n < 2) kotlinx.coroutines.yield()
        gates[1].complete(overview)
        second.join()
        gates[0].complete("""{"agents":[],"repos":[]}""")
        first.join()
        assertEquals(1, store.state.value.board!!.agents.size)
        val third = launch { store.refresh() }
        while (n < 3) kotlinx.coroutines.yield()
        store.reset()
        gates[2].complete(overview)
        third.join()
        assertNull(store.state.value.board)
    }

    @Test
    fun `a folder's page and its files`() = test {
        var letsFail = false
        val store = store {
            when (it) {
                "folder" -> """{"about":"Bills people.","branch":"fix","changed":1,"link":"https://github.com/h/b","pull":{"number":142,"title":"Credits","url":"javascript:alert(1)","state":"open"},"stands":{"text":"Merged","next":null,"from":"ada","ago":"now"},"commits":[],"files":[{"path":"/t/docs/a.pdf","name":"docs/a.pdf","by":null,"ago":"2h","size":2048}]}"""
                "file" -> if (letsFail) throw Refusal("too big") else """{"path":"/t/docs/a.pdf","data":"JVBERg=="}"""
                else -> overview
            }
        }
        val following = launch { store.followFolder("/r") }
        val brief = store.state.first { it.folders.isNotEmpty() }.folders.getValue("/r")
        following.cancel()
        assertEquals(json("""{"root":"/r"}"""), asked.single().second)
        assertEquals(listOf("1 file changed", "h/b", "ada, just now", "#142 open"), listOf(brief.changes, brief.siteName, brief.stands?.source, brief.pull?.label))
        assertNull("only the web is opened", brief.pullSite)
        val file = brief.files.single()
        assertEquals(listOf("a.pdf", "pdf", "docs · 2h ago · 2 KB"), listOf(file.title, file.kind, file.source))
        assertArrayEquals("%PDF".toByteArray(), (store.file(file.path, "/r") as Outcome.Done).value)
        letsFail = true
        assertEquals(Outcome.Failed("too big"), store.file(file.path, "/r"))
        store.reset()
        assertTrue(store.state.value.folders.isEmpty())
    }

    @Test
    fun `a story is kept by what it is about`() = test {
        val store = store { """{"about":"$it","log":[],"tasks":[],"docs":[],"messages":[],"changes":[]}""" }
        store.read(StoryKey("/r", "p"))
        assertEquals("card", store.state.value.stories.getValue(StoryKey("/r", "p")).about)
        assertEquals(json("""{"root":"/r","id":"p"}"""), asked.single().second)
    }

    @Test
    fun `a closed agent is opened once however often it is tapped`() = test {
        val gate = CompletableDeferred<Unit>()
        val store = store { if (it == "resume") """{"note":"max is back"}""".also { gate.await() } else """{"agents":[],"harnesses":[],"repos":[]}""" }
        val max = Agent("max", "codex", isLive = false, isWorking = false, needsYou = false, ago = "3h", summary = "", hasTerminal = false)
        val first = async { store.resume(max) }
        store.state.first { it.resuming == setOf("max") }
        store.resume(max)
        gate.complete(Unit)
        assertEquals(Outcome.Done(BoardStore.Answer(note = "max is back")), first.await())
        assertEquals(listOf("resume" to json("""{"agent":"max"}"""), "" to JsonNull), asked)
        assertTrue(store.state.value.resuming.isEmpty())
    }

    @Test
    fun `a search finds projects, agents and sessions`() {
        val board = Board.decode(json(overview))
        fun hits(q: String) = SearchHits.of(PearlFinder.words(q), board, emptyList(), "/h").let { h -> h.projects.map { it.card.id } + h.agents.map { it.name } }
        assertEquals("words in any order", listOf("p"), hits("LOGIN fast"))
        assertEquals("a project is found by who is on it", listOf("p", "bob"), hits("bob"))
        assertEquals(listOf("p"), hits("smoodev-1"))
        assertEquals("everything, before anything is typed", listOf("p", "bob"), hits(""))
        assertTrue(SearchHits.of(listOf("zzz"), board, emptyList(), "/h").isEmpty)
    }

    @Test
    fun `pearls are found by their words, unfinished and newest first`() {
        fun pearl(id: String, title: String, status: String = "open", updated: String = "1") = Pearl(id, "smooth", title, status, 2, "task", created = "", updated = updated)
        val finder = PearlFinder(
            SpaceData(listOf(pearl("a", "Unquiet nights", updated = "9"), pearl("b", "Quieter alerts", "closed", "8"), pearl("c", "Quiet café", updated = "2"), pearl("d", "A quiet word", updated = "3"))),
        )
        assertEquals(listOf("d", "c", "b", "a"), finder.find("quiet").map { it.id })
        assertEquals(listOf("c"), finder.find("CAFE qui").map { it.id })
        assertEquals("its project's name too", 4, finder.find("smooth").size)
        assertEquals(1, finder.find("quiet", limit = 1).size)
        assertEquals(listOf("b"), finder.find("b").map { it.id }.take(1))
        assertTrue(finder.find("  ").isEmpty())
    }
}
