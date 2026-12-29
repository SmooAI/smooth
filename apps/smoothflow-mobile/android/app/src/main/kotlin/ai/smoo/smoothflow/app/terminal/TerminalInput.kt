package ai.smoo.smoothflow.app.terminal

import android.content.Context
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusEventModifierNode
import androidx.compose.ui.focus.FocusState
import androidx.compose.ui.input.key.KeyInputModifierNode
import androidx.compose.ui.node.ModifierNodeElement
import androidx.compose.ui.platform.InspectorInfo
import androidx.compose.ui.platform.PlatformTextInputMethodRequest
import androidx.compose.ui.platform.PlatformTextInputModifierNode
import androidx.compose.ui.platform.establishTextInputSession
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import androidx.compose.ui.input.key.KeyEvent as ComposeKeyEvent

/** Where the terminal's keyboard input goes (the [TerminalController]). */
interface TerminalInputSink {
    /** Committed text (soft keyboard, a printable hardware key, accessibility/test text input). */
    fun text(text: String)

    /** Bytes for a key that isn't text: arrows, Enter, backspace, Ctrl/Alt chords… */
    fun keyBytes(bytes: ByteArray)

    fun focusChanged(focused: Boolean)
}

/**
 * The terminal's keyboard endpoint (th-ce191b), on the canvas itself: while the canvas holds
 * Compose focus it owns a platform text-input session whose [RawInputConnection] the soft
 * keyboard talks to, and Compose delivers hardware keys to it via [KeyInputModifierNode]. One
 * focus target, so a key can never land on a sibling view that isn't listening — the Android
 * counterpart of iOS's `UIKeyInput` surface.
 *
 * Pair with `.focusRequester(…).focusable()` on the same node (after this modifier).
 */
fun Modifier.terminalInput(sink: TerminalInputSink): Modifier = this then TerminalInputElement(sink)

private data class TerminalInputElement(val sink: TerminalInputSink) : ModifierNodeElement<TerminalInputNode>() {
    override fun create() = TerminalInputNode(sink)

    override fun update(node: TerminalInputNode) {
        node.sink = sink
    }

    override fun InspectorInfo.inspectableProperties() {
        name = "terminalInput"
    }
}

private class TerminalInputNode(var sink: TerminalInputSink) : Modifier.Node(), PlatformTextInputModifierNode, FocusEventModifierNode, KeyInputModifierNode {
    private var session: Job? = null
    private var focused = false

    override fun onFocusEvent(focusState: FocusState) {
        if (focusState.isFocused == focused) return
        focused = focusState.isFocused
        sink.focusChanged(focused)
        if (focused) {
            session?.cancel()
            session = coroutineScope.launch {
                establishTextInputSession {
                    showKeyboard(view)
                    startInputMethod(PlatformTextInputMethodRequest { outAttrs -> RawInputConnection(view, outAttrs, { sink.text(it) }) { sink.keyBytes(TerminalKeyEncoder.encode(TerminalKeyEncoder.Special.BACKSPACE)) } })
                }
            }
        } else {
            session?.cancel()
            session = null
        }
    }

    override fun onDetach() {
        session?.cancel()
        session = null
    }

    override fun onKeyEvent(event: ComposeKeyEvent): Boolean {
        val native = event.nativeKeyEvent
        if (native.action != KeyEvent.ACTION_DOWN) return false
        return dispatchKey(native.keyCode, native, sink)
    }

    override fun onPreKeyEvent(event: ComposeKeyEvent): Boolean = false

    private fun showKeyboard(view: View) {
        // After the session's restartInput lands, or the IME has no connection to show for.
        view.post { (view.context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager)?.showSoftInput(view, 0) }
    }
}

/** Keys whose unicode char is a control character a terminal gets from the encoder instead. */
private val NON_TEXT_KEYS = setOf(KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER, KeyEvent.KEYCODE_TAB, KeyEvent.KEYCODE_DEL, KeyEvent.KEYCODE_FORWARD_DEL, KeyEvent.KEYCODE_ESCAPE)

/** One key-down → the sink. False when the terminal doesn't own the key (Back, volume…). */
internal fun dispatchKey(keyCode: Int, event: KeyEvent, sink: TerminalInputSink): Boolean {
    val meta = event.metaState
    val unicode = event.getUnicodeChar(meta and (KeyEvent.META_CTRL_MASK or KeyEvent.META_ALT_MASK).inv())
    val bytes = HardwareKeys.encode(keyCode, meta, unicode) ?: return false
    val mods = HardwareKeys.mods(meta)
    // Plain printable keys take the text path, so the accessory bar's Ctrl latch applies to them too.
    if (!mods.ctrl && !mods.alt && unicode > 0 && keyCode !in NON_TEXT_KEYS) sink.text(String(Character.toChars(unicode))) else sink.keyBytes(bytes)
    return true
}

/**
 * The soft keyboard's side. The IME is asked for a visible-password field with no suggestions,
 * so every keystroke arrives verbatim and immediately (no autocorrect, no composing). Text lands
 * in the connection's Editable, is flushed on commit, and the Editable is emptied — so a backspace
 * with nothing pending arrives as [deleteSurroundingText] → DEL. Key events the IME sends
 * (Enter, arrows…) are dispatched to the focused Compose node → [dispatchKey].
 */
internal class RawInputConnection(view: View, outAttrs: EditorInfo, private val onText: (String) -> Unit, private val onBackspace: () -> Unit) : BaseInputConnection(view, true) {
    init {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_ACTION_NONE
        outAttrs.initialSelStart = 0
        outAttrs.initialSelEnd = 0
    }

    override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
        super.commitText(text, newCursorPosition)
        flush()
        return true
    }

    override fun finishComposingText(): Boolean {
        super.finishComposingText()
        flush()
        return true
    }

    override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean {
        val pending = editable
        if (pending != null && pending.isNotEmpty()) return super.deleteSurroundingText(beforeLength, afterLength)
        repeat(beforeLength.coerceAtMost(MAX_REPEAT)) { onBackspace() }
        return true
    }

    private fun flush() {
        val e = editable ?: return
        if (e.isEmpty()) return
        val text = e.toString()
        e.clear()
        onText(text)
    }

    private companion object {
        const val MAX_REPEAT = 64
    }
}
