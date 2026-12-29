package ai.smoo.smoothflow.app.terminal

/**
 * Turns the JNI bridge's flat snapshot (`ghostty_vt_jni.c`, one `int[]` per frame) into a
 * [TerminalScreen] of styled runs. Pure — `GhosttyScreenDecoderTest` drives it with synthetic
 * arrays, so the grid logic is covered on a plain JVM where the native library can't load.
 *
 * Layout (keep in step with the C file): a [HEADER]-int header, then `rows * cols` cells of
 * [STRIDE] ints (codepoint, fg or -1, bg or -1, flags), then the extra grapheme codepoints.
 */
object GhosttyScreenDecoder {
    const val HEADER = 10
    const val STRIDE = 4

    const val BOLD = 1 shl 0
    const val ITALIC = 1 shl 1
    const val FAINT = 1 shl 2
    const val INVERSE = 1 shl 3
    const val INVISIBLE = 1 shl 4
    const val STRIKE = 1 shl 5
    const val UNDERLINE = 1 shl 6
    const val WIDE = 1 shl 7
    const val SPACER = 1 shl 8
    const val EXTRA_SHIFT = 16

    @Suppress("CyclomaticComplexMethod", "LongMethod", "ReturnCount")
    fun decode(snap: IntArray): TerminalScreen? {
        if (snap.size < HEADER) return null
        val cols = snap[0]
        val rows = snap[1]
        if (cols <= 0 || rows <= 0) return null
        val cellsEnd = HEADER + cols * rows * STRIDE
        if (snap.size < cellsEnd) return null
        val extraCount = snap[8]
        if (snap.size < cellsEnd + extraCount) return null
        val defaultFg = snap[6]
        val defaultBg = snap[7]
        var extraAt = cellsEnd

        val lines = ArrayList<List<TerminalRun>>(rows)
        for (y in 0 until rows) {
            val runs = ArrayList<TerminalRun>()
            var cur: RunBuilder? = null
            for (x in 0 until cols) {
                val i = HEADER + (y * cols + x) * STRIDE
                val flags = snap[i + 3]
                val extras = (flags ushr EXTRA_SHIFT) and 0xFF
                val text = StringBuilder()
                val cp = snap[i]
                if (cp > 0 && flags and INVISIBLE == 0) text.appendCodePoint(cp) else text.append(' ')
                for (k in 0 until extras) {
                    if (extraAt < snap.size && flags and INVISIBLE == 0 && cp > 0) text.appendCodePoint(snap[extraAt])
                    extraAt++
                }
                if (flags and SPACER != 0) continue // the tail of a wide glyph; its lead covers it

                var fg = snap[i + 1].takeIf { it >= 0 } ?: defaultFg
                var bg: Int? = snap[i + 2].takeIf { it >= 0 }
                if (flags and INVERSE != 0) {
                    val swapped = bg ?: defaultBg
                    bg = fg
                    fg = swapped
                }
                if (bg == defaultBg) bg = null
                val wide = flags and WIDE != 0
                val alone = wide || extras > 0 || !isGridSafe(cp)
                val style = Style(fg, bg, flags and BOLD != 0, flags and ITALIC != 0, flags and UNDERLINE != 0, flags and STRIKE != 0, flags and FAINT != 0)
                val c = cur
                if (c != null && !alone && !c.alone && c.style == style) {
                    c.text.append(text)
                    c.cells += 1
                } else {
                    c?.let { runs += it.build() }
                    cur = RunBuilder(x, if (wide) 2 else 1, text, style, alone)
                }
            }
            cur?.let { runs += it.build() }
            lines += runs
        }
        val cursor = if (snap[2] != 0 && snap[4] in 0 until rows && snap[3] in 0 until cols) {
            val ci = HEADER + (snap[4] * cols + snap[3]) * STRIDE
            TerminalCursor(snap[4], snap[3], CursorStyle.entries.getOrElse(snap[5]) { CursorStyle.BLOCK }, wide = snap[ci + 3] and WIDE != 0)
        } else null
        return TerminalScreen(cols, rows, lines, cursor, defaultBg)
    }

    /**
     * True when the monospace font draws [cp] exactly one cell wide, so it can share a run
     * with its neighbours. Anything else — Nerd Font icons (private use), emoji, symbols the
     * font may not carry — gets a run of its own, pinned to its column, so a glyph with a
     * different advance can never drift the rest of the line.
     */
    fun isGridSafe(cp: Int): Boolean = cp < 0x0250 ||
        cp in 0x0370..0x04FF || // Greek, Cyrillic
        cp in 0x2000..0x206F || // general punctuation
        cp in 0x2190..0x21FF || // arrows
        cp in 0x2500..0x259F || // box drawing, block elements
        cp in 0x2800..0x28FF // braille (spinners)

    private data class Style(val fg: Int, val bg: Int?, val bold: Boolean, val italic: Boolean, val underline: Boolean, val strike: Boolean, val faint: Boolean)

    private class RunBuilder(val col: Int, var cells: Int, val text: StringBuilder, val style: Style, val alone: Boolean) {
        fun build() = TerminalRun(col, cells, text.toString(), style.fg, style.bg, style.bold, style.italic, style.underline, style.strike, style.faint)
    }
}
