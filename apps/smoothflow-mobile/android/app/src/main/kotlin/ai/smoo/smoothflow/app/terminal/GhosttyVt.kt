package ai.smoo.smoothflow.app.terminal

import android.util.Log

/**
 * The JNI surface of `libsmoothflow_vt.so` — libghostty-vt (Ghostty's VT engine, pinned in
 * `android/ghostty-vt.lock`) plus the bridge in `src/main/cpp/ghostty_vt_jni.c`, built per ABI
 * by `scripts/build-ghostty-vt.sh`. A build without the library still runs: [isAvailable] is
 * false and the Terminal tab falls back to the `flow.screen` snapshot pane (as iOS does when
 * libghostty can't start).
 */
object GhosttyVt {
    private const val LIB = "smoothflow_vt"

    val isAvailable: Boolean by lazy {
        try {
            System.loadLibrary(LIB)
            true
        } catch (e: UnsatisfiedLinkError) {
            Log.w("SmoothFlowTerminal", "libghostty-vt unavailable; the Terminal tab uses snapshots", e)
            false
        } catch (e: SecurityException) {
            Log.w("SmoothFlowTerminal", "libghostty-vt refused to load", e)
            false
        }
    }

    @JvmStatic external fun nativeNew(cols: Int, rows: Int, scrollback: Int): Long
    /** [colors]: foreground, background, cursor, then the 16 named ones. */
    @JvmStatic external fun nativeTheme(handle: Long, colors: IntArray)
    @JvmStatic external fun nativeFree(handle: Long)
    @JvmStatic external fun nativeWrite(handle: Long, data: ByteArray, len: Int): ByteArray?
    @JvmStatic external fun nativeResize(handle: Long, cols: Int, rows: Int, cellW: Int, cellH: Int): ByteArray?
    @JvmStatic external fun nativeScroll(handle: Long, delta: Int)
    @JvmStatic external fun nativeEncodePaste(handle: Long, data: ByteArray): ByteArray?
    @JvmStatic external fun nativeSnapshot(handle: Long): IntArray?
}

/** [TerminalModel] over libghostty-vt. One thread at a time (see [TerminalModel]). */
class GhosttyTerminalModel private constructor(private var handle: Long, cols: Int, rows: Int) : TerminalModel {
    override var size: Pair<Int, Int> = cols to rows
        private set

    override fun feed(bytes: ByteArray): ByteArray {
        if (handle == 0L || bytes.isEmpty()) return EMPTY
        return GhosttyVt.nativeWrite(handle, bytes, bytes.size) ?: EMPTY
    }

    override fun resize(cols: Int, rows: Int, cellWidthPx: Int, cellHeightPx: Int): ByteArray {
        if (handle == 0L || cols <= 0 || rows <= 0) return EMPTY
        size = cols to rows
        return GhosttyVt.nativeResize(handle, cols, rows, cellWidthPx, cellHeightPx) ?: EMPTY
    }

    override fun scroll(delta: Int) {
        if (handle != 0L) GhosttyVt.nativeScroll(handle, delta)
    }

    override fun encodePaste(text: String): ByteArray {
        if (handle == 0L || text.isEmpty()) return EMPTY
        return GhosttyVt.nativeEncodePaste(handle, text.toByteArray(Charsets.UTF_8)) ?: EMPTY
    }

    override fun setTheme(theme: TerminalTheme) {
        if (handle != 0L) GhosttyVt.nativeTheme(handle, intArrayOf(theme.foreground, theme.background, theme.cursor) + theme.ansi)
    }

    override fun screen(): TerminalScreen? {
        if (handle == 0L) return null
        return GhosttyVt.nativeSnapshot(handle)?.let(GhosttyScreenDecoder::decode)
    }

    override fun close() {
        if (handle != 0L) GhosttyVt.nativeFree(handle)
        handle = 0L
    }

    companion object {
        private val EMPTY = ByteArray(0)

        /** Lines of scrollback a phone keeps; the Mac holds the real history. */
        const val SCROLLBACK = 2_000

        /** A new terminal, or null when the library is missing or libghostty could not allocate one. */
        fun create(cols: Int, rows: Int): GhosttyTerminalModel? {
            if (!GhosttyVt.isAvailable) return null
            val h = GhosttyVt.nativeNew(cols, rows, SCROLLBACK)
            return if (h == 0L) null else GhosttyTerminalModel(h, cols, rows)
        }
    }
}
