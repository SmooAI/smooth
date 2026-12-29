package ai.smoo.smoothflow.app.terminal

/**
 * Phone keystrokes → the bytes a terminal sends (xterm encodings), for `flow.input`
 * (th-ce191b). The Kotlin port of iOS `TerminalKeyEncoder` — same cases, same bytes,
 * and `TerminalKeyEncoderTest` pins every sequence the Swift tests pin.
 *
 * Cursor keys use normal mode (`ESC [ A`), never application mode: the session's
 * real terminal is the daemon's `tmux attach` client, and tmux re-encodes keys for
 * the pane's own mode, so the phone never needs to know it. Pure.
 */
object TerminalKeyEncoder {
    enum class Special {
        ESCAPE, TAB, ENTER, BACKSPACE,
        UP, DOWN, LEFT, RIGHT,
        HOME, END, PAGE_UP, PAGE_DOWN, INSERT, DELETE,
        F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    }

    /** Modifier set; [xtermParam] is 1 + shift(1) + alt(2) + ctrl(4). */
    data class Mods(val shift: Boolean = false, val alt: Boolean = false, val ctrl: Boolean = false) {
        val isEmpty: Boolean get() = !shift && !alt && !ctrl
        val xtermParam: Int get() = 1 + (if (shift) 1 else 0) + (if (alt) 2 else 0) + (if (ctrl) 4 else 0)

        companion object {
            val NONE = Mods()
            val SHIFT = Mods(shift = true)
            val ALT = Mods(alt = true)
            val CTRL = Mods(ctrl = true)
        }
    }

    private const val ESC: Byte = 0x1B

    fun encode(key: Special, mods: Mods = Mods.NONE): ByteArray = when (key) {
        Special.ESCAPE -> if (mods.alt) byteArrayOf(ESC, ESC) else byteArrayOf(ESC)
        Special.TAB -> if (mods.shift) csi("Z") else prefixAlt(byteArrayOf(0x09), mods)
        Special.ENTER -> prefixAlt(byteArrayOf(0x0D), mods)
        Special.BACKSPACE -> prefixAlt(byteArrayOf(if (mods.ctrl) 0x08 else 0x7F), mods)
        Special.UP -> cursor("A", mods)
        Special.DOWN -> cursor("B", mods)
        Special.RIGHT -> cursor("C", mods)
        Special.LEFT -> cursor("D", mods)
        Special.HOME -> cursor("H", mods)
        Special.END -> cursor("F", mods)
        Special.INSERT -> tilde(2, mods)
        Special.DELETE -> tilde(3, mods)
        Special.PAGE_UP -> tilde(5, mods)
        Special.PAGE_DOWN -> tilde(6, mods)
        Special.F1 -> ss3("P", mods)
        Special.F2 -> ss3("Q", mods)
        Special.F3 -> ss3("R", mods)
        Special.F4 -> ss3("S", mods)
        Special.F5 -> tilde(15, mods)
        Special.F6 -> tilde(17, mods)
        Special.F7 -> tilde(18, mods)
        Special.F8 -> tilde(19, mods)
        Special.F9 -> tilde(20, mods)
        Special.F10 -> tilde(21, mods)
        Special.F11 -> tilde(23, mods)
        Special.F12 -> tilde(24, mods)
    }

    /**
     * Typed text. A soft keyboard's return inserts "\n"; a terminal wants CR. Ctrl maps a
     * single character to its C0 control; Alt prefixes ESC (meta).
     */
    fun encode(text: String, mods: Mods = Mods.NONE): ByteArray {
        if (text.isEmpty()) return ByteArray(0)
        val control = if (mods.ctrl && text.codePointCount(0, text.length) == 1) controlByte(text.codePointAt(0)) else null
        val body = control?.let { byteArrayOf(it) } ?: text.replace("\r\n", "\r").replace('\n', '\r').toByteArray(Charsets.UTF_8)
        return if (mods.alt) byteArrayOf(ESC) + body else body
    }

    /**
     * The C0 byte Ctrl+[codePoint] sends, xterm's table: letters → 1…26, and the
     * punctuation/digit aliases terminals agree on. Null when Ctrl has no meaning for it
     * (the caller sends the character as-is).
     */
    fun controlByte(codePoint: Int): Byte? = when (codePoint) {
        in 0x61..0x7A -> (codePoint - 0x60).toByte() // a–z
        in 0x41..0x5A -> (codePoint - 0x40).toByte() // A–Z
        0x40, 0x20, 0x32 -> 0x00 // @ space 2
        0x5B, 0x33 -> 0x1B // [ 3
        0x5C, 0x34 -> 0x1C // \ 4
        0x5D, 0x35 -> 0x1D // ] 5
        0x5E, 0x36 -> 0x1E // ^ 6
        0x5F, 0x2D, 0x37 -> 0x1F // _ - 7
        0x3F, 0x38 -> 0x7F // ? 8
        else -> null
    }

    private fun prefixAlt(bytes: ByteArray, mods: Mods): ByteArray = if (mods.alt) byteArrayOf(ESC) + bytes else bytes

    private fun csi(final: String): ByteArray = byteArrayOf(ESC, 0x5B) + final.toByteArray(Charsets.US_ASCII)

    /** `ESC [ X`, or `ESC [ 1 ; m X` with modifiers. */
    private fun cursor(final: String, mods: Mods): ByteArray = if (mods.isEmpty) csi(final) else csi("1;${mods.xtermParam}$final")

    /** `ESC [ n ~`, or `ESC [ n ; m ~` with modifiers. */
    private fun tilde(n: Int, mods: Mods): ByteArray = if (mods.isEmpty) csi("$n~") else csi("$n;${mods.xtermParam}~")

    /** F1–F4: `ESC O X`, or `ESC [ 1 ; m X` with modifiers. */
    private fun ss3(final: String, mods: Mods): ByteArray =
        if (mods.isEmpty) byteArrayOf(ESC, 0x4F) + final.toByteArray(Charsets.US_ASCII) else csi("1;${mods.xtermParam}$final")
}

/**
 * The phone's accessory bar: the keys a soft keyboard lacks (Client Spec §9: "phones have
 * no shortcut layer, so every action must have a visible equivalent"). `ctrl` is a latch,
 * applied to the next typed character. [id] is the test-tag suffix, identical to iOS's raw
 * values (`session.terminal.key.<id>`).
 */
enum class TerminalAccessoryKey(val id: String, val label: String, val description: String) {
    ESCAPE("escape", "esc", "Escape"),
    TAB("tab", "⇥", "Tab"),
    CTRL("ctrl", "ctrl", "Control"),
    UP("up", "↑", "Up arrow"),
    DOWN("down", "↓", "Down arrow"),
    LEFT("left", "←", "Left arrow"),
    RIGHT("right", "→", "Right arrow"),
    CTRL_C("ctrlC", "^C", "Control C");

    /** The bytes this key sends; null for the `ctrl` latch, which sends nothing itself. */
    val bytes: ByteArray?
        get() = when (this) {
            ESCAPE -> TerminalKeyEncoder.encode(TerminalKeyEncoder.Special.ESCAPE)
            TAB -> TerminalKeyEncoder.encode(TerminalKeyEncoder.Special.TAB)
            CTRL -> null
            UP -> TerminalKeyEncoder.encode(TerminalKeyEncoder.Special.UP)
            DOWN -> TerminalKeyEncoder.encode(TerminalKeyEncoder.Special.DOWN)
            LEFT -> TerminalKeyEncoder.encode(TerminalKeyEncoder.Special.LEFT)
            RIGHT -> TerminalKeyEncoder.encode(TerminalKeyEncoder.Special.RIGHT)
            CTRL_C -> TerminalKeyEncoder.encode("c", TerminalKeyEncoder.Mods.CTRL)
        }
}
