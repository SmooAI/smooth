package ai.smoo.smoothflow.app.board

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class StoryTest {
    private fun json(s: String) = Json.parseToJsonElement(s)

    private fun message(id: String, body: String, mine: Boolean, time: String) = Story.Message(id, "ada", mine, body, "10:00", time)

    @Test
    fun `what was said and what happened are one list in order`() {
        val s = Story(
            "about",
            log = listOf(Story.Event("2026-12-24T10:01:00Z", "10:01", "opened"), Story.Event("2026-12-24T10:03:00.5+00:00", "10:03", "closed")),
            tasks = emptyList(), docs = emptyList(),
            messages = listOf(message("late", "done", false, "2026-12-24T11:04:00+01:00"), message("m", "hi", true, "2026-12-24T10:02:00Z")),
            changes = emptyList(),
        )
        assertEquals(listOf("opened", "hi", "closed", "done"), s.lines.map { it.text })
        assertEquals(listOf(null, "ada", null, "ada"), s.lines.map { it.by })
        assertEquals("every line has a key of its own", 4, s.lines.map { it.id }.toSet().size)
    }

    @Test
    fun `my own messages leave out what they are about, theirs stay whole`() {
        fun line(body: String, mine: Boolean) = Story("", emptyList(), emptyList(), emptyList(), listOf(message("m", body, mine, "")), emptyList()).lines.single().text
        assertEquals("go (now): please", line("About project th-1 (Faster login): go (now): please", true))
        assertEquals("go", line("About pearl th-1 (Two\nlines): go", true))
        assertEquals("About pearl th-1 (x): go", line("About pearl th-1 (x): go", false))
        assertEquals("So: About pearl th-1 (x): go", line("So: About pearl th-1 (x): go", true))
    }

    @Test
    fun `documents on the work come before an agent's own, each name once`() {
        fun story(vararg names: String) = Story("", emptyList(), emptyList(), names.map { Story.Doc(it, "ada", it) }, emptyList(), emptyList())
        assertEquals(listOf("plan", "notes"), Story.docs(story("plan"), story("plan", "notes")).map { it.name })
        assertTrue(Story.docs(null, null).isEmpty())
    }

    @Test
    fun `a team is sent as th reads it`() {
        val codex = Seat("lead", "codex", "gpt-6.3-astra", "high")
        val start = Start("go", Start.Place.There("/r"), Team(codex, listOf(Seat("helper", "claude"))))
        assertEquals(
            json("""{"said":"go","root":"/r","trust":false,"team":{"lead":{"role":"lead","on":"codex","model":"gpt-6.3-astra","effort":"high","job":""},"helpers":[{"role":"helper","on":"claude","job":""}]}}"""),
            start.toJson(),
        )
        assertEquals("Codex, GPT-6.3 Astra at high effort and 1 helper", start.team!!.summary)
        assertNull((start.toJson()["team"] as JsonObject)["dir"].takeIf { it != JsonNull })
    }

    @Test
    fun `where a start is`() {
        assertEquals("recipe-scaler-prints", Start.suggestedFolder("Build a recipe scaler that prints PDFs, please"))
        assertEquals("qu", Start.suggestedFolder("¿Qué?"))
        for (from in listOf("SmooAI/smooth", "https://github.com/SmooAI/smooth.git", "git@github.com:SmooAI/smooth.git/")) {
            assertEquals(from, "smooth", Start("x", Start.Place.Clone(from)).folderName)
        }
        assertEquals("smooth", Start("x", Start.Place.There("/a/smooth/")).folderName)
        assertFalse(Start("x", Start.Place.Clone(" ")).isReady)
        assertFalse(Start(" ", Start.Place.There("/r")).isReady)
        assertTrue(Start("x", Start.Place.There("/r")).isReady)
    }

    @Test
    fun `sizes and links on a folder's page`() {
        assertEquals(listOf("0 bytes", "999 bytes", "2 KB", "18.4 MB", "3.0 GB"), listOf(0L, 999, 2048, 18_400_000, 3_000_000_000).map(FolderBrief::sizeLabel))
        val brief = FolderBrief("", changed = 2, link = "https://github.com/h/b", commits = emptyList(), files = emptyList())
        assertEquals("h/b", brief.siteName)
        assertEquals("2 files changed", brief.changes)
        for (bad in listOf("javascript:alert(1)", "http://github.com/h/b", "file:///etc/passwd", "https:", "intent://x#Intent;end", "not a link")) {
            assertNull(bad, brief.copy(link = bad).site)
        }
    }
}
