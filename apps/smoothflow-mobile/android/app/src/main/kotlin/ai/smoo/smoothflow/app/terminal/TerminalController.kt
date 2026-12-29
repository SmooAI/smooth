package ai.smoo.smoothflow.app.terminal

import android.os.Handler
import android.os.Looper
import android.view.Choreographer
import androidx.compose.runtime.mutableStateOf
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.atomic.AtomicBoolean

/**
 * One live Terminal tab (th-ce191b): owns the [TerminalModel], feeds it `flow.output`, and
 * publishes a [TerminalScreen] for the canvas at most once per display frame.
 *
 * Threading: every model call runs on one private thread (libghostty-vt isn't thread-safe, and
 * a big redraw shouldn't parse on the UI thread). Output → [onOutput] (socket thread) → model
 * thread; a frame request is coalesced through [Choreographer], so a burst of chunks becomes one
 * snapshot, and Compose redraws only when [screen] actually changes.
 *
 * Protocol (via [Link], i.e. FlowClient): the first measured grid attaches, later changes
 * resize, [close] detaches. The model is resized BEFORE the attach goes out, so the engine's
 * full redraw is parsed at the grid it was drawn for.
 */
class TerminalController(private val model: TerminalModel, private val link: Link) {
    interface Link {
        fun attach(cols: Int, rows: Int, sink: (ByteArray) -> Unit)
        fun resize(cols: Int, rows: Int)
        fun detach()
        fun input(bytes: ByteArray)
    }

    private val worker: ExecutorService = Executors.newSingleThreadExecutor { r -> Thread(r, "smoothflow-vt").apply { isDaemon = true } }
    private val main = Handler(Looper.getMainLooper())
    private val frameScheduled = AtomicBoolean(false)

    @Volatile private var closed = false
    private var attached = false // main thread
    private var grid: Pair<Int, Int>? = null // main thread
    private var liveSignalled = false // worker thread
    private var freed = false // worker thread

    /** The latest drawable screen; null until the first snapshot. */
    val screen = mutableStateOf<TerminalScreen?>(null)

    /** True once the first `flow.output` reached the VT parser: the snapshot cover can go. */
    val live = mutableStateOf(false)

    /** The accessory bar's Ctrl latch, applied to the next typed character. */
    val ctrlLatched = mutableStateOf(false)

    /** Whether the keyboard input view has focus (the cursor draws hollow without it). */
    val focused = mutableStateOf(false)

    val currentGrid: Pair<Int, Int>? get() = grid

    /** A (re)measured grid. Main thread. */
    fun setGrid(cols: Int, rows: Int, cellWidthPx: Int, cellHeightPx: Int) {
        if (closed || cols <= 0 || rows <= 0 || grid == (cols to rows)) return
        grid = cols to rows
        val first = !attached
        attached = true
        onWorker {
            val reply = model.resize(cols, rows, cellWidthPx, cellHeightPx)
            if (reply.isNotEmpty()) link.input(reply)
            if (first) link.attach(cols, rows, ::onOutput) else link.resize(cols, rows)
            requestFrame()
        }
    }

    fun setTheme(theme: TerminalTheme) = onWorker {
        model.setTheme(theme)
        requestFrame()
    }

    /** `flow.output` for this session, in arrival order. Any thread. */
    fun onOutput(bytes: ByteArray) {
        if (closed) return
        onWorker {
            val reply = model.feed(bytes)
            // The session's real terminal is this one: DA/DSR answers go back as flow.input.
            if (reply.isNotEmpty()) link.input(reply)
            if (!liveSignalled) {
                liveSignalled = true
                main.post { live.value = true }
            }
            requestFrame()
        }
    }

    // Input (main thread)

    /** Committed text from the soft keyboard (or a hardware key that types). */
    fun typed(text: String) {
        val mods = if (ctrlLatched.value) TerminalKeyEncoder.Mods.CTRL else TerminalKeyEncoder.Mods.NONE
        ctrlLatched.value = false
        send(TerminalKeyEncoder.encode(text, mods))
    }

    fun special(key: TerminalKeyEncoder.Special, mods: TerminalKeyEncoder.Mods = TerminalKeyEncoder.Mods.NONE) {
        ctrlLatched.value = false
        send(TerminalKeyEncoder.encode(key, mods))
    }

    /** Bytes a hardware key produced. */
    fun keyBytes(bytes: ByteArray) {
        ctrlLatched.value = false
        send(bytes)
    }

    /** An accessory-bar key. */
    fun press(key: TerminalAccessoryKey) {
        if (key == TerminalAccessoryKey.CTRL) {
            ctrlLatched.value = !ctrlLatched.value
            return
        }
        ctrlLatched.value = false
        key.bytes?.let(::send)
    }

    /** Paste through libghostty, so bracketed paste follows the program's mode. */
    fun paste(text: String) {
        if (text.isEmpty()) return
        onWorker {
            val bytes = model.encodePaste(text)
            if (bytes.isNotEmpty()) link.input(bytes)
        }
    }

    /** Text written elsewhere, then Return. Nothing written is just Return. */
    fun write(text: String) {
        if (closed) return
        ctrlLatched.value = false
        if (text.isEmpty()) return send(ENTER)
        paste(text)
        // Programs take a Return that comes together with the text for a line break in what was pasted.
        main.postDelayed({ send(ENTER) }, 150)
    }

    /** Scroll the local viewport by [rows] (negative = back into scrollback). */
    fun scrollBy(rows: Int) {
        if (rows == 0) return
        onWorker {
            model.scroll(rows)
            requestFrame()
        }
    }

    private fun send(bytes: ByteArray) {
        if (bytes.isEmpty() || closed) return
        link.input(bytes)
        // A keystroke snaps the viewport back to the live bottom.
        onWorker {
            model.scroll(0)
            requestFrame()
        }
    }

    /** Leave: `flow.detach`, then free the terminal after any queued work. Main thread. */
    fun close() {
        if (closed) return
        closed = true
        if (attached) link.detach()
        onWorker {
            freed = true
            model.close()
            // From here and not from outside: a thread that is only just starting would never do this.
            worker.shutdown()
        }
    }

    private companion object {
        val ENTER = TerminalKeyEncoder.encode(TerminalKeyEncoder.Special.ENTER)
    }

    private fun requestFrame() {
        if (!frameScheduled.compareAndSet(false, true)) return
        main.post {
            Choreographer.getInstance().postFrameCallback {
                onWorker {
                    frameScheduled.set(false)
                    if (closed) return@onWorker
                    val next = model.screen() ?: return@onWorker
                    main.post { if (!closed) screen.value = next }
                }
            }
        }
    }

    private fun onWorker(block: () -> Unit) {
        try {
            // Output that was on its way in while the page was left may be queued behind the freeing.
            worker.execute { if (!freed) block() }
        } catch (_: RejectedExecutionException) {
            // Closed: the terminal is gone and so is anything it would have done.
        }
    }
}
