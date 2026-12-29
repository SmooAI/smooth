package ai.smoo.smoothflow.app.flow

import ai.smoo.smoothflow.app.store.TailnetMac
import java.io.IOException
import java.net.InetAddress
import java.net.URI
import java.util.UUID
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.OkHttpClient
import okhttp3.Request

/** A Mac heard nearby. */
data class NearbyMac(val name: String)

sealed interface NearbyMacsState {
    data object Idle : NearbyMacsState
    data class Searching(val macs: List<NearbyMac>) : NearbyMacsState
    data class Confirming(val mac: NearbyMac, val code: String) : NearbyMacsState
    data class Failed(val why: String) : NearbyMacsState
}

/** Something was refused, in words for the person. */
class Refusal(val text: String) : Exception(text) {
    override fun equals(other: Any?) = other is Refusal && other.text == text
    override fun hashCode() = text.hashCode()
}

/**
 * Finds Macs that have Settings, Phones open, and asks one to pair (the Mac's side is
 * `flow_nearby.rs`). [heard] is every address a Mac announced ([NearbyAnnouncements]); [knock]
 * asks one Mac and calls back with the number it shows.
 */
class MacFinder(
    private val scope: CoroutineScope,
    private val heard: () -> Flow<String>,
    private val knock: suspend (url: String, ticket: String, onNumber: (String) -> Unit) -> PairingLink,
    /** The Mac said yes: here is its pairing link. */
    private val onLink: (PairingLink) -> Unit,
) {
    private val _state = MutableStateFlow<NearbyMacsState>(NearbyMacsState.Idle)
    val state: StateFlow<NearbyMacsState> = _state.asStateFlow()
    private var listening: Job? = null
    private var asking: Job? = null
    private val macs = sortedMapOf<String, String>()

    fun start() {
        scope.launch {
            end()
            _state.value = NearbyMacsState.Searching(emptyList())
            listening = scope.launch { heard().collect(::found) }
        }
    }

    fun stop() {
        scope.launch { end() }
    }

    private fun end() {
        listening?.cancel()
        asking?.cancel()
        listening = null
        asking = null
        macs.clear()
        _state.value = NearbyMacsState.Idle
    }

    private fun found(url: String) {
        val name = nameOf(url) ?: return
        if (macs.put(name, url) == url) return
        if (_state.value is NearbyMacsState.Searching) _state.value = NearbyMacsState.Searching(macs.keys.map(::NearbyMac))
    }

    /** Ask that Mac. It shows the number we get back, and the person clicks there. */
    fun ask(mac: NearbyMac) {
        scope.launch {
            val url = macs[mac.name] ?: return@launch
            asking?.cancel()
            // The same for the whole question, so the Mac knows us when we come back.
            val ticket = UUID.randomUUID().toString()
            asking = scope.launch {
                try {
                    val link = askUntilAnswered(url, ticket) { _state.value = NearbyMacsState.Confirming(mac, it) }
                    onLink(link)
                    // Last: it cancels this very job.
                    end()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    _state.value = NearbyMacsState.Failed((e as? Refusal)?.text ?: "${mac.name} didn't answer. Is Tailscale on, there and on this phone?")
                }
            }
        }
    }

    /**
     * Once the Mac has shown the number, a lost connection only means this app was in the
     * background: ask again with the same ticket.
     */
    private suspend fun askUntilAnswered(url: String, ticket: String, show: (String) -> Unit): PairingLink {
        var shown = false
        var last: Exception? = null
        return withTimeoutOrNull(PATIENCE) {
            while (true) {
                try {
                    return@withTimeoutOrNull knock(url, ticket) { shown = true; show(it) }
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    if (!isWorthAskingAgain(e, shown)) throw e
                    last = e
                }
                delay(1.seconds)
            }
            @Suppress("UNREACHABLE_CODE")
            null
        } ?: throw last ?: IOException("no answer")
    }

    companion object {
        /** The Mac's own limit (`KNOCK_TTL`). */
        val PATIENCE: Duration = 300.seconds
        private val json = Json { ignoreUnknownKeys = true }

        /** Only a connection that broke. What the Mac said stands. */
        fun isWorthAskingAgain(error: Exception, shown: Boolean): Boolean = shown && error is IOException

        /** The address in a Mac's packet: `{"smoothflow":1,"url":"https://…"}`. */
        fun addressIn(packet: String): String? {
            val o = runCatching { json.parseToJsonElement(packet) as JsonObject }.getOrNull() ?: return null
            return if (o.num("smoothflow") == null) null else o.str("url")
        }

        /** `studio` from `https://studio.tail1234.ts.net:8447`; null for anything else. */
        fun nameOf(url: String): String? {
            val at = runCatching { URI(url) }.getOrNull() ?: return null
            val host = at.host ?: return null
            if (at.scheme != "https" || !host.endsWith(".ts.net")) return null
            return host.substringBefore('.').takeIf { it.isNotEmpty() }
        }

        /**
         * A `.ts.net` name can also be a public site (Tailscale Funnel), and anyone on the same
         * Wi-Fi can announce one. Only an address inside the tailnet will do.
         */
        suspend fun isOnTailnet(host: String): Boolean = withContext(Dispatchers.IO) {
            val all = runCatching { InetAddress.getAllByName(host) }.getOrNull()
            !all.isNullOrEmpty() && all.all { isTailnetAddress(it.address) }
        }

        /** 100.64.0.0/10 or fd7a:115c:a1e0::/48. */
        fun isTailnetAddress(raw: ByteArray): Boolean = when (raw.size) {
            4 -> raw[0].toInt() == 100 && (raw[1].toInt() and 0xff) in 64..127
            16 -> raw.take(6) == listOf(0xFD, 0x7A, 0x11, 0x5C, 0xA1, 0xE0).map(Int::toByte)
            else -> false
        }

        /** What the Mac answered: null when it isn't the end yet. Throws its refusal. */
        fun answer(text: String, onNumber: (String) -> Unit): PairingLink? {
            val said = runCatching { json.parseToJsonElement(text) as JsonObject }.getOrNull() ?: throw Refusal("Can't read what the Mac says.")
            said.str("url")?.let { return PairingLink.parse(it) }
            onNumber(said.str("number") ?: throw Refusal(said.str("message") ?: "The Mac said no."))
            return null
        }

        /** Asks over a socket of its own; the phone isn't paired yet, so nothing here is secret. */
        suspend fun knock(
            url: String,
            ticket: String,
            device: String,
            label: String,
            http: OkHttpClient = MacSocket.shared,
            onNumber: (String) -> Unit,
        ): PairingLink {
            val host = runCatching { URI(url).host }.getOrNull()
            if (host == null || !isOnTailnet(host)) throw Refusal("Turn on Tailscale on this phone, then try again.")
            val dial = TailnetMac("", url).socket?.let { MacSocket.phoneUrl(it, device) } ?: throw Refusal("This Mac's address isn't valid.")
            val arriving = Channel<SocketEvent>(Channel.UNLIMITED)
            val socket = http.newWebSocket(Request.Builder().url(dial).build(), MacSocket.listener(arriving))
            try {
                val ask = buildJsonObject {
                    put("channel", "flow")
                    put("type", "flow.knock")
                    put("label", label)
                    put("platform", "android")
                    put("ticket", ticket)
                }
                for (event in arriving) {
                    when (event) {
                        SocketEvent.Connected -> socket.send(ask.toString())
                        is SocketEvent.Frame -> answer(event.text, onNumber)?.let { return it }
                        is SocketEvent.Disconnected -> throw IOException(event.reason)
                    }
                }
                throw IOException("closed")
            } finally {
                socket.cancel()
            }
        }
    }
}
