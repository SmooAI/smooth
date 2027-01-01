package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.NotConnected
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.decodeFromJsonElement

/**
 * Whether an agent uses the Mac or waits for an answer, for Home (SMOODEV-4339). Names only:
 * answering, Stop and taking over go through the Mac's screen, behind the finger. Used from the
 * main thread. Twin of the iPhone's `MacAgents`.
 */
class MacAgents(private val ask: suspend () -> JsonElement) {
    @Serializable
    data class Names(val agent: String, val app: String)

    @Serializable
    data class Now(val work: Names? = null, val question: Names? = null, val held: Boolean) {
        val words: String
            get() = when {
                question != null -> "${question.agent} wants to use ${question.app} on your Mac"
                held -> "You have taken over your Mac. ${work?.let { "${it.agent} waits." } ?: "Agents wait."}"
                else -> work?.let { "${it.agent} is using ${it.app} on your Mac" }.orEmpty()
            }
    }

    /** null while nothing goes on. */
    var now by mutableStateOf<Now?>(null)
        private set

    /** While Home is there and connected. */
    suspend fun follow() {
        now = null
        while (true) delay(refresh())
    }

    /** Returns how long to wait before the next time. */
    suspend fun refresh(): Duration = try {
        val n = json.decodeFromJsonElement<Now>(ask())
        now = n.takeIf { it.work != null || it.question != null || it.held }
        4.seconds
    } catch (e: CancellationException) {
        throw e
    } catch (_: NotConnected) {
        3.seconds
    } catch (_: Exception) {
        // An older Mac, or SmoothFlow isn't open there: nothing to say about it.
        now = null
        30.seconds
    }

    private companion object {
        val json = Json { ignoreUnknownKeys = true }
    }
}
