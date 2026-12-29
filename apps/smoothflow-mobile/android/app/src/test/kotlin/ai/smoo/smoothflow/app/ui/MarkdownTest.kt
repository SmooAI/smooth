package ai.smoo.smoothflow.app.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MarkdownTest {
    private fun runs(s: String) = Markdown.runs(s)

    @Test
    fun `bold, italic, code and links`() {
        val r = runs("a **b** *c* `d` [e](https://e.com)")
        assertTrue(r.single { it.text == "b" }.bold)
        assertTrue(r.single { it.text == "c" }.italic)
        assertTrue(r.single { it.text == "d" }.code)
        assertEquals("https://e.com", r.single { it.text == "e" }.link)
        assertEquals("a b c d e", r.joinToString("") { it.text })
    }

    @Test
    fun `names with underscores and lone marks stay as written`() {
        assertEquals("flow_store_state 2 * 3 `x", runs("flow_store_state 2 * 3 `x").joinToString("") { it.text })
        assertTrue(runs("flow_store_state").none { it.italic })
        assertEquals("**not bold**", runs("`**not bold**`").single().text)
    }

    @Test
    fun `text from an agent can't open other apps`() {
        for (bad in listOf("intent://x#Intent;end", "file:///etc/passwd", "javascript:alert(1)", "smoothflow://pair?x", "tel:123")) assertTrue(bad, runs("[tap]($bad)").all { it.link == null })
        assertNull(runs("plain").single().link)
    }

    @Test
    fun `every block of text survives`() {
        val source = "# Title\n\nOne\ntwo\n\n- a\n- b\n\n1. x\n\n```sh\nls -la\n```\n\n> said\n\n| a | b |\n|---|---|\n| 1 | 2 |"
        val all = Markdown.parse(source).toString()
        for (word in listOf("Title", "One", "two", "ls -la", "said", "1", "2")) assertTrue(word, all.contains(word))
        assertTrue(Markdown.parse("").isEmpty())
        assertTrue("an open fence keeps its text", Markdown.parse("```\nhalf").toString().contains("half"))
    }
}
