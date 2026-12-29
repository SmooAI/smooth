package ai.smoo.smoothflow.app.guard

import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.flow.NotConnected
import ai.smoo.smoothflow.app.flow.Refusal
import ai.smoo.smoothflow.app.store.SavedText
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.security.GeneralSecurityException
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement

/**
 * Sign-ins on the Mac that this phone may approve (SMOODEV-4325). The crypto is [PhoneApproval].
 * Used from the main thread. Twin of the iPhone's `Approvals`.
 */
class Approvals(
    private val face: () -> FaceKey,
    private val saved: SavedText,
    /** At least this long between two requests. */
    private val pause: Duration = 500.milliseconds,
    private val ask: suspend (JsonObject) -> JsonElement,
) {
    /** The Mac whose vault this phone may open. Bytes are in base64. */
    @Serializable
    data class Mac(
        val name: String,
        /** Its signing key, from the code. */
        val key: String,
        /** What finds this phone's own key in the chip. */
        val blob: String,
        val phone: String,
        val lasting: String,
        /** The Mac said this phone may answer. Until then the finger there is missing. */
        val isIn: Boolean = false,
    ) {
        /** Says no for this phone: never in a log. */
        override fun toString() = "Mac($name)"
    }

    data class Waiting(val question: PhoneApproval.Question, val signed: PhoneApproval.Signed) {
        val id get() = question.id
    }

    var mac by mutableStateOf<Mac?>(null)
        private set
    var waiting by mutableStateOf(emptyList<Waiting>())
        private set

    /** Swiped away: a bar brings it back. */
    var later by mutableStateOf(emptySet<String>())
        private set
    var problem by mutableStateOf<String?>(null)
        private set

    private var seen: String? = null
    private var isRead = false

    val shown: Waiting? get() = waiting.firstOrNull { it.id !in later }
    val faceName: String get() = face().name
    val isPossible: Boolean get() = face().isPossible

    // Connecting

    suspend fun read() {
        if (isRead) return
        val text = try {
            saved.read()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            return // Not known right now: another time.
        }
        if (isRead) return
        isRead = true
        if (!text.isNullOrEmpty()) mac = runCatching { Json.decodeFromString<Mac>(text) }.getOrNull()
    }

    private suspend fun keep(m: Mac?) {
        mac = m
        isRead = true
        saved.write(m?.let { Json.encodeToString(it) }.orEmpty())
    }

    /** Answers the code on the Mac's screen. What went wrong, or null. */
    suspend fun connect(link: PhoneApproval.Link, phone: String, name: String): String? = said {
        read()
        val before = mac
        val made = face().make()
        try {
            val hello = PhoneApproval.Hello.to(link, phone, shownName(name, "Android phone"), made.publicKey)
            ask(what("hello", "hello" to Json.encodeToJsonElement(hello)))
            keep(Mac(link.name, FlowE2E.b64(link.mac), FlowE2E.b64(made.blob), phone, FlowE2E.b64(PhoneApproval.lasting(link.secret))))
        } catch (e: Exception) {
            if (mac?.blob != FlowE2E.b64(made.blob)) face().forget(made.blob)
            throw e
        }
        start()
        before?.let { b -> FlowE2E.unb64(b.blob)?.let { face().forget(it) } }
    }

    suspend fun forget() {
        val before = mac
        keep(null)
        start()
        before?.let { b -> FlowE2E.unb64(b.blob)?.let { face().forget(it) } }
    }

    private fun start() {
        waiting = emptyList()
        later = emptySet()
        seen = null
        problem = null
    }

    // Questions

    /** Asks the Mac over and over; it answers when there is something new. Runs while the app is open and connected. */
    suspend fun follow() {
        read()
        seen = null
        var isFirst = true
        while (true) {
            // Also when it answers at once, whatever its reasons.
            if (!isFirst) delay(pause)
            isFirst = false
            val now = mac ?: return
            try {
                val a = json.decodeFromJsonElement<PhoneApproval.Asked>(ask(what("questions", "phone" to JsonPrimitive(now.phone), "seen" to (seen?.let(::JsonPrimitive) ?: JsonNull))))
                if (mac?.blob != now.blob) continue
                take(a, now)
                // The finger on the Mac comes in seconds, and a Mac that lost this phone has nothing to say.
                if (!a.connected) delay(if (now.isIn) 30.seconds else 1.seconds)
            } catch (e: CancellationException) {
                throw e
            } catch (_: NotConnected) {
                delay(2.seconds)
            } catch (e: Exception) {
                waiting = emptyList()
                problem = words(e)
                seen = null
                delay(15.seconds)
            }
        }
    }

    private suspend fun take(a: PhoneApproval.Asked, from: Mac) {
        val key = FlowE2E.unb64(from.key) ?: ByteArray(0)
        // One that isn't signed by that Mac is dropped, and said nowhere: it is somebody's try.
        val new = a.questions.mapNotNull { s -> runCatching { Waiting(s.opened(key, from.phone), s) }.getOrNull() }.filter { it.question.choices.isNotEmpty() }
        waiting = new
        later = later intersect new.map { it.id }.toSet()
        seen = a.seen
        problem = if (a.connected || !from.isIn) null else "${from.name} doesn't know this phone any more. Connect it again there: Settings, Vault."
        if (a.connected && !from.isIn) keep(from.copy(isIn = true))
    }

    fun putOff(w: Waiting) { later = later + w.id }
    fun bringBack() { later = emptySet() }

    /** The finger, then the Mac fills it in. What went wrong, or null. */
    suspend fun yes(w: Waiting, choice: PhoneApproval.Choice): String? {
        val m = mac ?: return null
        val q = w.question
        return said {
            val half = FlowE2E.unb64(q.half) ?: throw GeneralSecurityException("no half")
            val blob = FlowE2E.unb64(m.blob) ?: throw FaceProblem.Changed()
            val secret = face().agree(blob, half, "Sign ${q.agent} in to ${q.site}${if (choice.username.isEmpty()) "" else " as ${choice.username}"}")
            val question = FlowE2E.unb64(w.signed.question) ?: throw GeneralSecurityException("no question")
            val sealed = PhoneApproval.seal(PhoneApproval.Yes(choice.id, FlowE2E.b64(PhoneApproval.wrapping(secret, m.phone))), q, question)
            ask(what("yes", "phone" to JsonPrimitive(m.phone), "question" to JsonPrimitive(q.id), "signed" to JsonPrimitive(w.signed.question), "sealed" to Json.encodeToJsonElement(sealed)))
            answered(w)
        }
    }

    suspend fun no(w: Waiting): String? {
        val m = mac ?: return null
        return said {
            val proof = PhoneApproval.no(w.id, FlowE2E.unb64(m.lasting) ?: throw GeneralSecurityException("no secret"))
            ask(what("no", "phone" to JsonPrimitive(m.phone), "question" to JsonPrimitive(w.id), "proof" to JsonPrimitive(FlowE2E.b64(proof))))
            answered(w)
        }
    }

    private fun answered(w: Waiting) { waiting = waiting.filter { it.id != w.id } }

    private fun what(what: String, vararg with: Pair<String, JsonElement>) = JsonObject(mapOf("do" to JsonPrimitive(what), *with))

    private suspend fun said(what: suspend () -> Unit): String? = try {
        what()
        null
    } catch (e: CancellationException) {
        throw e
    } catch (_: FaceProblem.Cancelled) {
        null
    } catch (e: Exception) {
        words(e)
    }

    private fun words(e: Exception): String = when (e) {
        is FaceProblem.Said -> e.text
        is FaceProblem.Changed -> "The fingerprints or faces on this phone were changed, so they no longer open the vault. Connect this phone again."
        is Refusal -> e.message.orEmpty()
        is GuardProblem -> e.text
        is NotConnected -> "This phone isn't connected to your Mac right now."
        else -> "That didn't work. Update SmoothFlow here and on the Mac."
    }

    private companion object {
        val json = Json { ignoreUnknownKeys = true }
    }
}
