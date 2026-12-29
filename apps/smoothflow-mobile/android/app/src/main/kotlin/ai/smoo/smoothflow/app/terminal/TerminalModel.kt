package ai.smoo.smoothflow.app.terminal

/**
 * A session's terminal state (th-ce191b): VT bytes in, a drawable grid out.
 *
 * `feed`, `resize`, `size`, `screen()` as styled runs plus the cursor: [GhosttyTerminalModel] is
 * it over libghostty-vt; a different engine only has to implement this. Not thread-safe: the caller serializes every call on one thread.
 */
interface TerminalModel : AutoCloseable {
    /** `(cols, rows)`. */
    val size: Pair<Int, Int>

    /** Feed PTY output. Returns the bytes the terminal answers with (DA/DSR replies), empty when none. */
    fun feed(bytes: ByteArray): ByteArray

    /** Resize the grid; a no-op when unchanged. Returns any in-band size report. */
    fun resize(cols: Int, rows: Int, cellWidthPx: Int, cellHeightPx: Int): ByteArray

    /** Scroll the viewport by [delta] rows (negative = up into scrollback); 0 snaps back to the live bottom. */
    fun scroll(delta: Int)

    /** [text] as the pty should receive a paste (bracketed when the program asked for it). */
    fun encodePaste(text: String): ByteArray

    /** The colours, also of what is already on the screen. */
    fun setTheme(theme: TerminalTheme)

    /** The visible screen, ready to draw; null if the engine could not produce one. */
    fun screen(): TerminalScreen?
}

/** An sRGB color, `0xRRGGBB`. */
typealias Rgb = Int

/** The same warm colours as the terminal on the iPhone. [ansi] has the 16 named colours. */
class TerminalTheme(val foreground: Rgb, val background: Rgb, val cursor: Rgb, val ansi: IntArray) {
    companion object {
        val DARK = TerminalTheme(
            0xefeae2, 0x171513, 0xdb5f40,
            intArrayOf(
                0x3a332d, 0xe5686b, 0x58c08a, 0xe0b25a, 0x7c9ff0, 0xc98bd0, 0x4fb9bc, 0xcfc7bb,
                0x857c72, 0xf08484, 0x7ad3a3, 0xf0c878, 0x9db8f6, 0xdba6e0, 0x78cfd1, 0xf7f3ec,
            ),
        )
        val LIGHT = TerminalTheme(
            0x1f1b18, 0xf5f2ec, 0xbe4424,
            intArrayOf(
                0x2d2824, 0xb83232, 0x1d7a4c, 0x9a6008, 0x2353b5, 0x8e3b8a, 0x0d7a7e, 0x665e55,
                0x7a7167, 0xce4432, 0x1a8a58, 0xad6e0a, 0x2d62cc, 0xa3489d, 0x108a8f, 0x1f1b18,
            ),
        )
    }
}

/**
 * One run of same-styled cells in a row, starting at column [col] and covering [cells] columns.
 * A run never mixes wide and narrow glyphs, so drawing its [text] at `col * cellWidth` lines up.
 */
data class TerminalRun(
    val col: Int,
    val cells: Int,
    val text: String,
    val fg: Rgb,
    /** Null = the theme background (nothing to paint). */
    val bg: Rgb?,
    val bold: Boolean = false,
    val italic: Boolean = false,
    val underline: Boolean = false,
    val strikethrough: Boolean = false,
    val faint: Boolean = false,
)

enum class CursorStyle { BAR, BLOCK, UNDERLINE, BLOCK_HOLLOW }

/** Cursor at viewport `(row, col)`. */
data class TerminalCursor(val row: Int, val col: Int, val style: CursorStyle, val wide: Boolean = false)

/** The visible screen as styled runs, plus the cursor when it is shown. */
data class TerminalScreen(
    val cols: Int,
    val rows: Int,
    val lines: List<List<TerminalRun>>,
    val cursor: TerminalCursor?,
    val background: Rgb,
) {
    /** Row [line]'s characters, trailing blanks trimmed (accessibility, tests). */
    fun lineText(line: Int): String {
        val runs = lines.getOrNull(line) ?: return ""
        val sb = StringBuilder()
        var col = 0
        for (r in runs) {
            while (col < r.col) { sb.append(' '); col++ }
            sb.append(r.text)
            col = r.col + r.cells
        }
        return sb.toString().trimEnd()
    }

    /** The viewport as text: what TalkBack reads and the UI tests match. */
    val text: String get() = (0 until rows).joinToString("\n") { lineText(it) }.trimEnd()
}
