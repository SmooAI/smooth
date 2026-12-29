package ai.smoo.smoothflow.app.flow

import java.net.ConnectException
import java.net.NoRouteToHostException
import java.net.SocketTimeoutException
import java.net.URLEncoder
import java.net.UnknownHostException
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLException
import kotlin.math.min
import kotlin.math.pow
import kotlin.random.Random
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.SendChannel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

sealed interface SocketEvent {
    data object Connected : SocketEvent
    data class Frame(val text: String) : SocketEvent
    data class Disconnected(val reason: String) : SocketEvent
}

/** The connection to one Mac, as [FlowClient] uses it. */
interface FlowSocket {
    /** Dials, and dials again after every drop, for as long as somebody collects. */
    val events: Flow<SocketEvent>

    /** False when there is no connection to send it on. */
    fun send(text: String): Boolean
}

/** The WebSocket to one Mac. */
class MacSocket(private val url: String, private val http: OkHttpClient = shared) : FlowSocket {
    @Volatile private var live: WebSocket? = null

    override fun send(text: String): Boolean = live?.send(text) == true

    override val events: Flow<SocketEvent> = channelFlow {
        var attempt = 0
        while (true) {
            val heard = once(channel)
            // Only a Mac that spoke starts the waiting over.
            attempt = if (heard) 0 else attempt + 1
            delay(backoffMillis(attempt))
        }
    }

    /** One connection, until it drops. True when the Mac said anything. */
    private suspend fun once(out: SendChannel<SocketEvent>): Boolean {
        val arriving = Channel<SocketEvent>(Channel.UNLIMITED)
        val request = runCatching { Request.Builder().url(url).build() }.getOrNull()
        if (request == null) {
            out.send(SocketEvent.Disconnected("That address isn't valid."))
            return false
        }
        val socket = http.newWebSocket(request, listener(arriving))
        var heard = false
        try {
            for (event in arriving) {
                if (event is SocketEvent.Connected) live = socket
                if (event is SocketEvent.Disconnected) live = null
                heard = heard || event is SocketEvent.Frame
                out.send(event)
                if (event is SocketEvent.Disconnected) break
            }
        } finally {
            live = null
            socket.cancel()
        }
        return heard
    }

    companion object {
        /** A big diff, sealed and base64ed, stays well under this. */
        const val MAX_MESSAGE_CHARS = 8 * 1024 * 1024

        val shared: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .connectTimeout(20, TimeUnit.SECONDS)
                .readTimeout(0, TimeUnit.SECONDS)
                .pingInterval(30, TimeUnit.SECONDS)
                .build()
        }

        /** The address a paired phone dials: `?device=` says whose key opens its frames. */
        fun phoneUrl(base: String, device: String): String? {
            val bare = base.trim().substringBefore('#').substringBefore('?')
            if (!Regex("^wss?://[^/\\s]+(/\\S*)?$").matches(bare)) return null
            return "$bare?device=${URLEncoder.encode(device, "UTF-8")}"
        }

        /** How long to wait before dial number [attempt] + 1: random, up to 1, 2, 4 … 30 s. */
        fun backoffMillis(attempt: Int, jitter: (Double) -> Double = { Random.nextDouble(0.0, it) }): Long =
            (jitter(min(30.0, 2.0.pow(attempt.coerceAtLeast(0)))) * 1000).toLong()

        /** What went wrong, for a person. */
        fun reason(error: Throwable): String = when (error) {
            is UnknownHostException -> "Can't find your Mac's address."
            is SocketTimeoutException -> "Your Mac didn't answer in time."
            is ConnectException, is NoRouteToHostException -> "Couldn't connect to your Mac."
            is SSLException -> "Couldn't make a secure connection to your Mac."
            else -> "The connection to your Mac was lost."
        }

        fun listener(to: SendChannel<SocketEvent>) = object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) { to.trySend(SocketEvent.Connected) }

            override fun onMessage(webSocket: WebSocket, text: String) {
                if (text.length > MAX_MESSAGE_CHARS) webSocket.close(1009, null) else to.trySend(SocketEvent.Frame(text))
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(1000, null)
                to.trySend(SocketEvent.Disconnected("The connection to your Mac was closed."))
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                to.trySend(SocketEvent.Disconnected(if (response != null) "Your Mac refused the connection (${response.code})." else reason(t)))
            }
        }
    }
}
