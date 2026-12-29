package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.str
import java.io.Closeable
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

/**
 * A second client on the mock that records what it broadcasts, so a test can prove something
 * happened on the Mac's side. Twin of the iOS UI tests' MockObserver.
 *
 * An emulator's route to its host drops now and then, so the first connect is tried again for
 * [CONNECT_WINDOW_MS]. A failure is kept in [lastError], never thrown: that would take the app's
 * process and every test left with it. Check [isOpen] first.
 */
class MockObserver(private val url: String) : Closeable {
    private val http = OkHttpClient.Builder().readTimeout(0, TimeUnit.SECONDS).build()
    private val frames = CopyOnWriteArrayList<JsonObject>()

    @Volatile var lastError: Throwable? = null
        private set

    @Volatile var isOpen = false
        private set

    @Volatile private var failed = false
    private var socket: WebSocket? = null

    init {
        val deadline = System.currentTimeMillis() + CONNECT_WINDOW_MS
        var wait = 250L
        while (!isOpen && System.currentTimeMillis() < deadline) {
            failed = false
            socket = http.newWebSocket(Request.Builder().url(url).build(), listener)
            while (!isOpen && !failed && System.currentTimeMillis() < deadline) Thread.sleep(20)
            if (!isOpen) Thread.sleep(wait)
            wait = (wait * 2).coerceAtMost(2_000)
        }
    }

    private val listener get() = object : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) { isOpen = true }
        override fun onMessage(webSocket: WebSocket, text: String) {
            runCatching { Json.parseToJsonElement(text) as JsonObject }.getOrNull()?.let(frames::add)
        }
        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            lastError = t
            failed = true
        }
    }

    /** The first recorded frame that matches, waiting up to [timeoutMs]; null when there is none. */
    fun find(timeoutMs: Long = 10_000, predicate: (JsonObject) -> Boolean): JsonObject? {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (true) {
            frames.firstOrNull(predicate)?.let { return it }
            if (System.currentTimeMillis() > deadline) return null
            Thread.sleep(50)
        }
    }

    fun waitFor(timeoutMs: Long = 10_000, predicate: (JsonObject) -> Boolean): Boolean = find(timeoutMs, predicate) != null

    /** Forget what was recorded: only what comes from now on counts. */
    fun forget() = frames.clear()

    fun send(json: String) {
        socket?.send(json)
    }

    /** The last few frames, for a failure message. */
    fun summary(): String = frames.takeLast(8).joinToString(prefix = "${frames.size} frames, last: ") { "${it.str("type")}/${it.str("id")}/${it.str("data_b64")}" }

    override fun close() {
        socket?.cancel()
        http.dispatcher.executorService.shutdown()
    }

    private companion object {
        const val CONNECT_WINDOW_MS = 30_000L
    }
}
