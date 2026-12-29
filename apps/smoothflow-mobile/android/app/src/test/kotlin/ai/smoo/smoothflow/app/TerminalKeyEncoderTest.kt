package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.terminal.HardwareKeys
import ai.smoo.smoothflow.app.terminal.TerminalAccessoryKey
import ai.smoo.smoothflow.app.terminal.TerminalKeyEncoder
import ai.smoo.smoothflow.app.terminal.TerminalKeyEncoder.Mods
import ai.smoo.smoothflow.app.terminal.TerminalKeyEncoder.Special
import android.view.KeyEvent
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The phone's keystroke → xterm byte table (th-ce191b). The same cases iOS
 * `TerminalKeyEncoderTests` pins, so both phones send identical bytes.
 */
class TerminalKeyEncoderTest {
    private fun b(vararg v: Int) = ByteArray(v.size) { v[it].toByte() }
    private fun s(text: String) = text.toByteArray(Charsets.UTF_8)

    @Test
    fun `bare special keys`() {
        val table = listOf(
            Special.ESCAPE to b(0x1B), Special.TAB to b(0x09), Special.ENTER to b(0x0D), Special.BACKSPACE to b(0x7F),
            Special.UP to b(0x1B, 0x5B, 0x41), Special.DOWN to b(0x1B, 0x5B, 0x42), Special.RIGHT to b(0x1B, 0x5B, 0x43), Special.LEFT to b(0x1B, 0x5B, 0x44),
            Special.HOME to b(0x1B, 0x5B, 0x48), Special.END to b(0x1B, 0x5B, 0x46),
            Special.INSERT to s("\u001B[2~"), Special.DELETE to s("\u001B[3~"),
            Special.PAGE_UP to s("\u001B[5~"), Special.PAGE_DOWN to s("\u001B[6~"),
            Special.F1 to s("\u001BOP"), Special.F4 to s("\u001BOS"),
            Special.F5 to s("\u001B[15~"), Special.F10 to s("\u001B[21~"), Special.F12 to s("\u001B[24~"),
        )
        for ((key, want) in table) assertArrayEquals("$key", want, TerminalKeyEncoder.encode(key))
    }

    @Test
    fun `every special key encodes something, and shift changes the sequence`() {
        val singleBytes = setOf(Special.TAB, Special.ENTER, Special.BACKSPACE)
        for (key in Special.entries) {
            val d = TerminalKeyEncoder.encode(key)
            assertTrue("$key", d.isNotEmpty())
            if (key !in singleBytes) assertEquals("$key is an escape sequence", 0x1B.toByte(), d[0])
            if (key !in singleBytes && key != Special.ESCAPE) assertFalse("$key", TerminalKeyEncoder.encode(key, Mods.SHIFT).contentEquals(d))
        }
    }

    @Test
    fun `modified cursor and tilde keys use the xterm parameter`() {
        assertArrayEquals(s("\u001B[1;2A"), TerminalKeyEncoder.encode(Special.UP, Mods.SHIFT))
        assertArrayEquals(s("\u001B[1;3D"), TerminalKeyEncoder.encode(Special.LEFT, Mods.ALT))
        assertArrayEquals(s("\u001B[1;5C"), TerminalKeyEncoder.encode(Special.RIGHT, Mods.CTRL))
        assertArrayEquals(s("\u001B[1;6F"), TerminalKeyEncoder.encode(Special.END, Mods(shift = true, ctrl = true)))
        assertArrayEquals(s("\u001B[3;5~"), TerminalKeyEncoder.encode(Special.DELETE, Mods.CTRL))
        assertArrayEquals(s("\u001B[1;2Q"), TerminalKeyEncoder.encode(Special.F2, Mods.SHIFT))
        assertArrayEquals(s("\u001B[15;3~"), TerminalKeyEncoder.encode(Special.F5, Mods.ALT))
    }

    @Test
    fun `tab enter backspace escape with modifiers`() {
        assertArrayEquals("back-tab", s("\u001B[Z"), TerminalKeyEncoder.encode(Special.TAB, Mods.SHIFT))
        assertArrayEquals(b(0x1B, 0x0D), TerminalKeyEncoder.encode(Special.ENTER, Mods.ALT))
        assertArrayEquals(b(0x08), TerminalKeyEncoder.encode(Special.BACKSPACE, Mods.CTRL))
        assertArrayEquals("alt-backspace deletes a word", b(0x1B, 0x7F), TerminalKeyEncoder.encode(Special.BACKSPACE, Mods.ALT))
        assertArrayEquals(b(0x1B, 0x1B), TerminalKeyEncoder.encode(Special.ESCAPE, Mods.ALT))
    }

    @Test
    fun `typed text is UTF-8 and return is CR`() {
        assertArrayEquals(s("ls -la"), TerminalKeyEncoder.encode("ls -la"))
        assertArrayEquals("a keyboard's return inserts LF; a terminal wants CR", b(0x0D), TerminalKeyEncoder.encode("\n"))
        assertArrayEquals(s("a\rb"), TerminalKeyEncoder.encode("a\r\nb"))
        assertArrayEquals(s("é✓"), TerminalKeyEncoder.encode("é✓"))
        assertTrue(TerminalKeyEncoder.encode("").isEmpty())
    }

    @Test
    fun `ctrl maps to C0 controls`() {
        val table = listOf(
            "c" to 0x03, "C" to 0x03, "a" to 0x01, "z" to 0x1A, "d" to 0x04, "l" to 0x0C, "r" to 0x12,
            " " to 0x00, "@" to 0x00, "2" to 0x00, "[" to 0x1B, "3" to 0x1B, "\\" to 0x1C, "]" to 0x1D,
            "^" to 0x1E, "6" to 0x1E, "_" to 0x1F, "-" to 0x1F, "?" to 0x7F, "8" to 0x7F,
        )
        for ((ch, want) in table) assertArrayEquals("ctrl-$ch", b(want), TerminalKeyEncoder.encode(ch, Mods.CTRL))
    }

    @Test
    fun `ctrl without a meaning sends the character`() {
        assertArrayEquals(s("é"), TerminalKeyEncoder.encode("é", Mods.CTRL))
        assertArrayEquals("ctrl applies to one character only", s("ab"), TerminalKeyEncoder.encode("ab", Mods.CTRL))
    }

    @Test
    fun `alt prefixes escape`() {
        assertArrayEquals(b(0x1B, 0x62), TerminalKeyEncoder.encode("b", Mods.ALT))
        assertArrayEquals(b(0x1B, 0x18), TerminalKeyEncoder.encode("x", Mods(alt = true, ctrl = true)))
    }

    @Test
    fun `accessory bar matches iOS`() {
        assertEquals(listOf("escape", "tab", "ctrl", "up", "down", "left", "right", "ctrlC"), TerminalAccessoryKey.entries.map { it.id })
        assertArrayEquals(b(0x03), TerminalAccessoryKey.CTRL_C.bytes)
        assertArrayEquals(b(0x1B), TerminalAccessoryKey.ESCAPE.bytes)
        assertArrayEquals(b(0x09), TerminalAccessoryKey.TAB.bytes)
        assertArrayEquals(b(0x1B, 0x5B, 0x41), TerminalAccessoryKey.UP.bytes)
        assertArrayEquals(b(0x1B, 0x5B, 0x42), TerminalAccessoryKey.DOWN.bytes)
        assertArrayEquals(b(0x1B, 0x5B, 0x44), TerminalAccessoryKey.LEFT.bytes)
        assertArrayEquals(b(0x1B, 0x5B, 0x43), TerminalAccessoryKey.RIGHT.bytes)
        assertNull("the ctrl latch sends nothing itself", TerminalAccessoryKey.CTRL.bytes)
    }

    @Test
    fun `hardware keys map to the encoder`() {
        assertArrayEquals(b(0x1B, 0x5B, 0x41), HardwareKeys.encode(KeyEvent.KEYCODE_DPAD_UP, 0, 0))
        assertArrayEquals(s("\u001B[1;5D"), HardwareKeys.encode(KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.META_CTRL_ON, 0))
        assertArrayEquals(b(0x0D), HardwareKeys.encode(KeyEvent.KEYCODE_ENTER, 0, '\n'.code))
        assertArrayEquals(b(0x7F), HardwareKeys.encode(KeyEvent.KEYCODE_DEL, 0, 0))
        assertArrayEquals(s("\u001B[3~"), HardwareKeys.encode(KeyEvent.KEYCODE_FORWARD_DEL, 0, 0))
        assertArrayEquals(b(0x1B), HardwareKeys.encode(KeyEvent.KEYCODE_ESCAPE, 0, 0))
        assertArrayEquals(s("\u001B[Z"), HardwareKeys.encode(KeyEvent.KEYCODE_TAB, KeyEvent.META_SHIFT_ON, '\t'.code))
        assertArrayEquals(s("\u001BOP"), HardwareKeys.encode(KeyEvent.KEYCODE_F1, 0, 0))
        assertArrayEquals(s("\u001B[24~"), HardwareKeys.encode(KeyEvent.KEYCODE_F12, 0, 0))
    }

    @Test
    fun `hardware chords and printable keys`() {
        assertArrayEquals("ctrl-c", b(0x03), HardwareKeys.encode(KeyEvent.KEYCODE_C, KeyEvent.META_CTRL_ON, 'c'.code))
        assertArrayEquals("alt-b is meta", b(0x1B, 0x62), HardwareKeys.encode(KeyEvent.KEYCODE_B, KeyEvent.META_ALT_ON, 'b'.code))
        assertArrayEquals("shift is already in the character", s("A"), HardwareKeys.encode(KeyEvent.KEYCODE_A, KeyEvent.META_SHIFT_ON, 'A'.code))
        assertNull("Back belongs to the system", HardwareKeys.encode(KeyEvent.KEYCODE_BACK, 0, 0))
        assertNull("a dead key types nothing yet", HardwareKeys.encode(KeyEvent.KEYCODE_GRAVE, 0, 0x80000060.toInt()))
    }
}
