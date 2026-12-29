package ai.smoo.smoothflow.app.screen

import android.view.KeyEvent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** The phone's keyboard as the Mac's, with the keys a phone doesn't have. */
class MacKeys(private val screen: MacScreen) {
    /** ⌘ and the like, tapped before the key they belong to. */
    var held by mutableStateOf<Set<String>>(emptySet())
        private set

    fun hold(id: String) { held = if (id in held) held - id else held + id }
    fun letGo() { held = emptySet() }

    /** With ⌘ and the like it is a shortcut, once. */
    fun press(name: String) {
        screen.key((ORDER.filter(held::contains) + name).joinToString("+"))
        held = emptySet()
    }

    fun type(s: String) {
        if (s == "\n") return press("return")
        if (held.isEmpty() || s.codePointCount(0, s.length) != 1) return screen.type(s)
        if (held == setOf("shift")) {
            held = emptySet()
            return screen.type(s.uppercase())
        }
        if (s != s.lowercase()) held = held + "shift"
        press(if (s == " ") "space" else s.lowercase())
    }

    /** A key of a real keyboard, or one the keyboard on the glass sends as such. False: not ours. */
    fun typed(code: Int, character: Int, cmd: Boolean, ctrl: Boolean, alt: Boolean, shift: Boolean): Boolean {
        val name = NAMED[code]
        val isShortcut = cmd || ctrl
        if (name == null && character == 0) return false
        // Alt alone makes a letter of its own there and here not: only with a key that has a name.
        val now = listOfNotNull("ctrl".takeIf { ctrl }, "alt".takeIf { alt && (isShortcut || name != null) }, "shift".takeIf { shift && (isShortcut || name != null) }, "cmd".takeIf { cmd })
        held = held + now
        if (name != null) press(name) else type(String(Character.toChars(character)))
        return true
    }

    companion object {
        /** The Mac's name, what the cap says, and what is read out. */
        val HELD = listOf(Triple("cmd", "⌘", "Command"), Triple("shift", "⇧", "Shift"), Triple("alt", "⌥", "Option"), Triple("ctrl", "⌃", "Control"))
        val PRESSED = listOf(
            Triple("escape", "esc", "Escape"),
            Triple("tab", "tab", "Tab"),
            Triple("left", "←", "Left"),
            Triple("down", "↓", "Down"),
            Triple("up", "↑", "Up"),
            Triple("right", "→", "Right"),
            Triple("space", "space", "Space"),
            Triple("home", "home", "Home"),
            Triple("end", "end", "End"),
            Triple("pageup", "page up", "Page up"),
            Triple("pagedown", "page down", "Page down"),
            Triple("forwarddelete", "del", "Delete forward"),
        )
        private val ORDER = listOf("ctrl", "alt", "shift", "cmd")
        private val NAMED = mapOf(
            KeyEvent.KEYCODE_ENTER to "return",
            KeyEvent.KEYCODE_NUMPAD_ENTER to "return",
            KeyEvent.KEYCODE_DEL to "delete",
            KeyEvent.KEYCODE_FORWARD_DEL to "forwarddelete",
            KeyEvent.KEYCODE_ESCAPE to "escape",
            KeyEvent.KEYCODE_TAB to "tab",
            KeyEvent.KEYCODE_DPAD_LEFT to "left",
            KeyEvent.KEYCODE_DPAD_RIGHT to "right",
            KeyEvent.KEYCODE_DPAD_UP to "up",
            KeyEvent.KEYCODE_DPAD_DOWN to "down",
            KeyEvent.KEYCODE_MOVE_HOME to "home",
            KeyEvent.KEYCODE_MOVE_END to "end",
            KeyEvent.KEYCODE_PAGE_UP to "pageup",
            KeyEvent.KEYCODE_PAGE_DOWN to "pagedown",
        )
    }
}
