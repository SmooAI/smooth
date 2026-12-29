package ai.smoo.smoothflow.app.flow

/**
 * Which sessions have a live Terminal tab open, at what grid, and where their `flow.output`
 * goes (th-ce191b). Every verb returns the frames to send, so the protocol rules are pure and
 * `TerminalAttachmentsTest` pins them on the JVM:
 *
 * - the first measured grid → `flow.attach{id,cols,rows}` (the engine answers with a redraw);
 * - a grid change → `flow.resize`, and only a real change;
 * - leaving → `flow.detach`;
 * - every `flow.hello` → detach then attach again for each open tab, at its current grid.
 *
 * Synchronized: the UI attaches on the main thread while frames arrive on the socket's.
 */
class TerminalAttachments {
    private class Entry(var cols: Int, var rows: Int, val sink: (ByteArray) -> Unit)

    private val entries = LinkedHashMap<String, Entry>()

    @Synchronized
    fun attach(id: String, cols: Int, rows: Int, sink: (ByteArray) -> Unit): List<FlowOutbound> {
        if (cols <= 0 || rows <= 0) return emptyList()
        entries[id] = Entry(cols, rows, sink)
        return listOf(FlowOutbound.Attach(id, cols, rows))
    }

    @Synchronized
    fun resize(id: String, cols: Int, rows: Int): List<FlowOutbound> {
        val e = entries[id] ?: return emptyList()
        if (cols <= 0 || rows <= 0 || (e.cols == cols && e.rows == rows)) return emptyList()
        e.cols = cols
        e.rows = rows
        return listOf(FlowOutbound.Resize(id, cols, rows))
    }

    @Synchronized
    fun detach(id: String): List<FlowOutbound> = if (entries.remove(id) != null) listOf(FlowOutbound.Detach(id)) else emptyList()

    @Synchronized
    fun reattach(): List<FlowOutbound> = entries.flatMap { (id, e) -> listOf(FlowOutbound.Detach(id), FlowOutbound.Attach(id, e.cols, e.rows)) }

    /** Route one `flow.output` chunk. False (and dropped) when no tab is attached to [id]. */
    fun output(id: String, data: ByteArray): Boolean {
        val sink = synchronized(this) { entries[id]?.sink } ?: return false
        sink(data)
        return true
    }

    @get:Synchronized
    val attached: Set<String> get() = entries.keys.toSet()
}
