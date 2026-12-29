package ai.smoo.smoothflow.app.store

import java.net.URI
import java.util.UUID
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** A paired Mac at its own address. */
@Serializable
data class TailnetMac(
    val device: String,
    /** `https://<machine>.<tailnet>.ts.net`, from the pairing link. */
    val address: String,
) {
    /** The daemon's socket for paired phones. */
    val socket: String? get() {
        val at = runCatching { URI(address) }.getOrNull() ?: return null
        if (at.scheme != "https" || at.host.isNullOrEmpty()) return null
        return "wss://${at.host}${if (at.port > 0) ":${at.port}" else ""}/api/flow/phone"
    }
}

/** Everything the app remembers that isn't a secret. */
@Serializable
data class FlowSettings(
    /** How this phone names itself to a Mac, made once. */
    val deviceId: String = "",
    /** The Mac this phone talks to, at its own address. */
    val tailnetMac: TailnetMac? = null,
    /** Dev mode: the mock's name from its `flow.pair.ok`, so a pairing made against it is found again. */
    val mockDaemonDevice: String? = null,
    /** Dev mode: talk to the mock Mac. Debug builds start here; Connect flips it. */
    val useMock: Boolean = false,
    val mockUrl: String = "",
    val setupDone: Boolean = false,
    val notificationsLineDismissed: Boolean = false,
    /** Android says "denied" both before it has asked and after a no. This tells them apart. */
    val askedForNotifications: Boolean = false,
) {
    fun encode(): String = json.encodeToString(serializer(), this)

    companion object {
        private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

        fun decode(raw: String?): FlowSettings? = raw?.let { runCatching { json.decodeFromString(serializer(), it) }.getOrNull() }

        fun newDeviceId(): String = "phone-${UUID.randomUUID()}"
    }
}

/** What is saved, and where: the phone's encrypted store, or memory in a test. */
interface SavedText {
    /** Null = nothing saved. Throws when that can't be known. */
    suspend fun read(): String?
    suspend fun write(text: String)
}

class MemoryText(var text: String? = null) : SavedText {
    override suspend fun read(): String? = text
    override suspend fun write(text: String) { this.text = text }
}

class FlowSettingsRepository(private val saved: SavedText, private val defaults: FlowSettings, scope: CoroutineScope) {
    private val _settings = MutableStateFlow(defaults)
    val settings: StateFlow<FlowSettings> = _settings.asStateFlow()
    val value: FlowSettings get() = _settings.value
    private val lock = Mutex()
    private val loaded = CompletableDeferred<Unit>()

    init {
        scope.launch {
            lock.withLock {
                val read = runCatching { saved.read() }
                val found = FlowSettings.decode(read.getOrNull())
                val next = (found ?: defaults).let { s ->
                    s.copy(deviceId = s.deviceId.ifBlank { FlowSettings.newDeviceId() }, mockUrl = s.mockUrl.ifBlank { defaults.mockUrl })
                }
                _settings.value = next
                // What can't be read right now isn't gone: don't write over it.
                if (read.isSuccess && next != found) runCatching { saved.write(next.encode()) }
            }
            loaded.complete(Unit)
        }
    }

    /** Returns once what was saved is in [settings]. */
    suspend fun ready() = loaded.await()

    suspend fun update(change: (FlowSettings) -> FlowSettings) {
        ready()
        lock.withLock {
            val next = change(_settings.value)
            if (next == _settings.value) return
            _settings.value = next
            runCatching { saved.write(next.encode()) }
        }
    }
}
