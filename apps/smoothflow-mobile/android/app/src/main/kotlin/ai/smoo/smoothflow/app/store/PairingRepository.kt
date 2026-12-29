package ai.smoo.smoothflow.app.store

import ai.smoo.smoothflow.app.flow.FlowPairing
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json

/**
 * The Macs this phone has paired with, one [FlowPairing] each. The pairing key opens every frame
 * between the two, so it lives nowhere else.
 */
class PairingRepository(private val saved: SavedText) {
    private val _pairings = MutableStateFlow<List<FlowPairing>>(emptyList())
    val pairings: StateFlow<List<FlowPairing>> = _pairings.asStateFlow()
    private val lock = Mutex()
    private var known: List<FlowPairing>? = null

    /** Null = they can't be read right now. That isn't the same as none, and isn't remembered. */
    suspend fun read(): List<FlowPairing>? = lock.withLock { find() }

    suspend fun load(): List<FlowPairing> = read().orEmpty()

    suspend fun pairingFor(daemonDevice: String?): FlowPairing? = load().firstOrNull { it.daemonDevice == daemonDevice }

    /** Insert or replace: pairing the same Mac again brings a new key. */
    suspend fun upsert(pairing: FlowPairing) = change { all -> all.filter { it.daemonDevice != pairing.daemonDevice } + pairing }

    suspend fun remove(daemonDevice: String) = change { all -> all.filter { it.daemonDevice != daemonDevice } }

    private suspend fun find(): List<FlowPairing>? {
        known?.let { return it }
        val text = runCatching { saved.read() }.getOrElse { return null }
        val found = text?.let { runCatching { json.decodeFromString(serializer, it) }.getOrNull() }.orEmpty()
        known = found
        _pairings.value = found
        return found
    }

    private suspend fun change(how: (List<FlowPairing>) -> List<FlowPairing>) = lock.withLock {
        val next = how(find().orEmpty())
        known = next
        _pairings.value = next
        saved.write(json.encodeToString(serializer, next))
    }

    private companion object {
        val json = Json { ignoreUnknownKeys = true }
        val serializer = ListSerializer(FlowPairing.serializer())
    }
}
