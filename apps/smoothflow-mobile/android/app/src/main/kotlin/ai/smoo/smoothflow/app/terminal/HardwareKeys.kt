package ai.smoo.smoothflow.app.terminal

import android.view.KeyEvent

/**
 * A hardware (or IME-synthesized) key event → terminal bytes. The Android twin of iOS's
 * `keyCommands` table: arrows, Esc, navigation, F-keys, and Ctrl/Alt chords, which never
 * arrive as committed text. Pure over its ints so `HardwareKeysTest` runs on the JVM.
 */
object HardwareKeys {
    private val specials: Map<Int, TerminalKeyEncoder.Special> = mapOf(
        KeyEvent.KEYCODE_DPAD_UP to TerminalKeyEncoder.Special.UP,
        KeyEvent.KEYCODE_DPAD_DOWN to TerminalKeyEncoder.Special.DOWN,
        KeyEvent.KEYCODE_DPAD_LEFT to TerminalKeyEncoder.Special.LEFT,
        KeyEvent.KEYCODE_DPAD_RIGHT to TerminalKeyEncoder.Special.RIGHT,
        KeyEvent.KEYCODE_MOVE_HOME to TerminalKeyEncoder.Special.HOME,
        KeyEvent.KEYCODE_MOVE_END to TerminalKeyEncoder.Special.END,
        KeyEvent.KEYCODE_PAGE_UP to TerminalKeyEncoder.Special.PAGE_UP,
        KeyEvent.KEYCODE_PAGE_DOWN to TerminalKeyEncoder.Special.PAGE_DOWN,
        KeyEvent.KEYCODE_INSERT to TerminalKeyEncoder.Special.INSERT,
        KeyEvent.KEYCODE_FORWARD_DEL to TerminalKeyEncoder.Special.DELETE,
        KeyEvent.KEYCODE_DEL to TerminalKeyEncoder.Special.BACKSPACE,
        KeyEvent.KEYCODE_ESCAPE to TerminalKeyEncoder.Special.ESCAPE,
        KeyEvent.KEYCODE_TAB to TerminalKeyEncoder.Special.TAB,
        KeyEvent.KEYCODE_ENTER to TerminalKeyEncoder.Special.ENTER,
        KeyEvent.KEYCODE_NUMPAD_ENTER to TerminalKeyEncoder.Special.ENTER,
        KeyEvent.KEYCODE_F1 to TerminalKeyEncoder.Special.F1,
        KeyEvent.KEYCODE_F2 to TerminalKeyEncoder.Special.F2,
        KeyEvent.KEYCODE_F3 to TerminalKeyEncoder.Special.F3,
        KeyEvent.KEYCODE_F4 to TerminalKeyEncoder.Special.F4,
        KeyEvent.KEYCODE_F5 to TerminalKeyEncoder.Special.F5,
        KeyEvent.KEYCODE_F6 to TerminalKeyEncoder.Special.F6,
        KeyEvent.KEYCODE_F7 to TerminalKeyEncoder.Special.F7,
        KeyEvent.KEYCODE_F8 to TerminalKeyEncoder.Special.F8,
        KeyEvent.KEYCODE_F9 to TerminalKeyEncoder.Special.F9,
        KeyEvent.KEYCODE_F10 to TerminalKeyEncoder.Special.F10,
        KeyEvent.KEYCODE_F11 to TerminalKeyEncoder.Special.F11,
        KeyEvent.KEYCODE_F12 to TerminalKeyEncoder.Special.F12,
    )

    fun mods(metaState: Int): TerminalKeyEncoder.Mods = TerminalKeyEncoder.Mods(
        shift = metaState and KeyEvent.META_SHIFT_ON != 0,
        alt = metaState and KeyEvent.META_ALT_ON != 0,
        ctrl = metaState and KeyEvent.META_CTRL_ON != 0,
    )

    /**
     * The bytes for [keyCode] with [metaState], or null when the terminal doesn't own the key
     * (Back, volume, …) and the system should handle it. [unicodeChar] is the character the key
     * types with Ctrl/Alt stripped (`KeyEvent.getUnicodeChar(meta & ~(CTRL|ALT))`): Shift is
     * already applied to it, so only Ctrl/Alt are passed on for printable keys.
     */
    fun encode(keyCode: Int, metaState: Int, unicodeChar: Int): ByteArray? {
        val mods = mods(metaState)
        specials[keyCode]?.let { return TerminalKeyEncoder.encode(it, mods) }
        if (unicodeChar <= 0 || unicodeChar and KeyCharacterMapCombining != 0) return null
        val text = String(Character.toChars(unicodeChar))
        return TerminalKeyEncoder.encode(text, TerminalKeyEncoder.Mods(alt = mods.alt, ctrl = mods.ctrl))
    }

    /** `KeyCharacterMap.COMBINING_ACCENT`: a dead key, which types nothing on its own. */
    private const val KeyCharacterMapCombining = 0x80000000.toInt()
}
