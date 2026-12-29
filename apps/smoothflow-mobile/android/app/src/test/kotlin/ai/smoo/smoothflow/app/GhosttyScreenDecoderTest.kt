package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.terminal.CursorStyle
import ai.smoo.smoothflow.app.terminal.GhosttyScreenDecoder
import ai.smoo.smoothflow.app.terminal.GhosttyScreenDecoder.BOLD
import ai.smoo.smoothflow.app.terminal.GhosttyScreenDecoder.EXTRA_SHIFT
import ai.smoo.smoothflow.app.terminal.GhosttyScreenDecoder.INVERSE
import ai.smoo.smoothflow.app.terminal.GhosttyScreenDecoder.SPACER
import ai.smoo.smoothflow.app.terminal.GhosttyScreenDecoder.WIDE
import ai.smoo.smoothflow.app.terminal.TerminalTheme
import ai.smoo.smoothflow.app.ui.glyphAt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * The JNI snapshot → styled runs (th-ce191b). Synthetic arrays in the C bridge's layout, so
 * run-splitting, colors, wide glyphs and the cursor are pinned without the native library.
 */
class GhosttyScreenDecoderTest {
    private class Cell(val cp: Int = 0, val fg: Int = -1, val bg: Int = -1, val flags: Int = 0, val extras: List<Int> = emptyList())

    private fun snapshot(cols: Int, rows: List<List<Cell>>, cursor: IntArray? = null): IntArray {
        val extras = rows.flatten().flatMap { it.extras }
        val out = IntArray(GhosttyScreenDecoder.HEADER + cols * rows.size * GhosttyScreenDecoder.STRIDE + extras.size)
        out[0] = cols
        out[1] = rows.size
        if (cursor != null) {
            out[2] = 1; out[3] = cursor[0]; out[4] = cursor[1]; out[5] = cursor[2]
        }
        out[6] = TerminalTheme.DARK.foreground
        out[7] = TerminalTheme.DARK.background
        out[8] = extras.size
        for ((y, row) in rows.withIndex()) for (x in 0 until cols) {
            val c = row.getOrElse(x) { Cell() }
            val i = GhosttyScreenDecoder.HEADER + (y * cols + x) * GhosttyScreenDecoder.STRIDE
            out[i] = c.cp; out[i + 1] = c.fg; out[i + 2] = c.bg; out[i + 3] = c.flags or (c.extras.size shl EXTRA_SHIFT)
        }
        extras.forEachIndexed { k, v -> out[out.size - extras.size + k] = v }
        return out
    }

    private fun text(s: String, fg: Int = -1, bg: Int = -1, flags: Int = 0) = s.map { Cell(it.code, fg, bg, flags) }

    @Test
    fun `same-styled cells merge into one run and a style change splits`() {
        val screen = GhosttyScreenDecoder.decode(snapshot(8, listOf(text("ab") + text("cd", fg = 0xa6e3a1, flags = BOLD) + text("ef"))))!!
        val runs = screen.lines[0]
        assertEquals(listOf("ab", "cd", "ef  "), runs.map { it.text })
        assertEquals(listOf(0, 2, 4), runs.map { it.col })
        assertEquals(TerminalTheme.DARK.foreground, runs[0].fg)
        assertEquals(0xa6e3a1, runs[1].fg)
        assertEquals(true, runs[1].bold)
        assertNull("default background paints nothing", runs[0].bg)
        assertEquals("abcdef", screen.lineText(0))
    }

    @Test
    fun `inverse swaps colors onto the theme`() {
        val runs = GhosttyScreenDecoder.decode(snapshot(2, listOf(text("x", flags = INVERSE))))!!.lines[0]
        assertEquals(TerminalTheme.DARK.background, runs[0].fg)
        assertEquals(TerminalTheme.DARK.foreground, runs[0].bg)
    }

    @Test
    fun `wide glyphs get their own two-cell run and the spacer is skipped`() {
        val row = text("a") + listOf(Cell(0x4F60, flags = WIDE), Cell(0, flags = SPACER)) + text("b")
        val screen = GhosttyScreenDecoder.decode(snapshot(4, listOf(row)))!!
        val runs = screen.lines[0]
        assertEquals(listOf("a", "你", "b"), runs.map { it.text })
        assertEquals(listOf(0, 1, 3), runs.map { it.col })
        assertEquals(2, runs[1].cells)
        assertEquals("你", glyphAt(screen, 0, 1))
        assertEquals("b", glyphAt(screen, 0, 3))
    }

    @Test
    fun `nerd font icons and graphemes are pinned to their column`() {
        val row = text("x") + listOf(Cell(0xE0B0), Cell(0x1F44D, extras = listOf(0x1F3FD))) + text("yz")
        val screen = GhosttyScreenDecoder.decode(snapshot(5, listOf(row)))!!
        assertEquals(listOf("x", "", "👍🏽", "yz"), screen.lines[0].map { it.text })
        assertEquals(listOf(0, 1, 2, 3), screen.lines[0].map { it.col })
    }

    @Test
    fun `box drawing and braille stay in the run`() {
        val runs = GhosttyScreenDecoder.decode(snapshot(4, listOf(text("╭─⠋a"))))!!.lines[0]
        assertEquals(1, runs.size)
    }

    @Test
    fun `cursor and multi-row text`() {
        val screen = GhosttyScreenDecoder.decode(snapshot(6, listOf(text("hello"), text("> ")), cursor = intArrayOf(2, 1, 1)))!!
        assertEquals("hello\n>", screen.text)
        assertNotNull(screen.cursor)
        val c = screen.cursor!!
        assertEquals(1, c.row)
        assertEquals(2, c.col)
        assertEquals(CursorStyle.BLOCK, c.style)
    }

    @Test
    fun `malformed snapshots decode to null`() {
        assertNull(GhosttyScreenDecoder.decode(IntArray(3)))
        assertNull(GhosttyScreenDecoder.decode(IntArray(GhosttyScreenDecoder.HEADER)))
        val truncated = snapshot(4, listOf(text("ab"))).copyOf(GhosttyScreenDecoder.HEADER + 3)
        assertNull(GhosttyScreenDecoder.decode(truncated))
    }
}
