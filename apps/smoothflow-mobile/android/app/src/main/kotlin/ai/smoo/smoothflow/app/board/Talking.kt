package ai.smoo.smoothflow.app.board

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeMark
import kotlin.time.TimeSource
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.decodeFromJsonElement

/**
 * What a person and an agent said to each other, and what it did in between. The Mac reads it from
 * the agent's own log, a page at a time, whichever program runs it (`th board talk`). Twin of
 * `Conversation.swift`.
 */
@Serializable
data class Conversation(
    val items: List<Item>,
    val from: Long,
    val to: Long,
    val isStart: Boolean,
    val isWorking: Boolean,
    val canType: Boolean,
    val question: Question? = null,
) {
    @Serializable
    enum class By {
        @SerialName("you") YOU,
        @SerialName("agent") AGENT,
        @SerialName("work") WORK,
        @SerialName("note") NOTE,
    }

    @Serializable
    data class Step(val id: String, val title: String, val isRunning: Boolean, val isFailed: Boolean)

    @Serializable
    data class Item(
        /** The same thing has the same id in every page. */
        val id: String,
        val by: By,
        /** Markdown when the agent says it. For work: all of it in a few words. */
        val text: String,
        val steps: List<Step> = emptyList(),
    )

    /** What its terminal asks now. */
    @Serializable
    data class Question(
        val id: String,
        val text: String,
        /** None: this one can only be answered in its terminal. */
        val options: List<String>,
        val takesWords: Boolean,
    ) {
        /** [place]: where it is in the list. */
        data class Choice(val place: Int, val name: String, val more: String)

        /** The one to write something else in is the composer. */
        val choices: List<Choice>
            get() = options.mapIndexedNotNull { n, words ->
                if (takesWords && words == "Type something") null else Choice(n, words.substringBefore('\n'), words.substringAfter('\n', ""))
            }
    }

    /** With what came after this. Anything that wasn't finished comes again. */
    fun with(next: Conversation): Conversation {
        // Its log is another one now.
        if (next.isStart) return next
        val all = items.toMutableList()
        for (item in next.items) {
            val at = all.indexOfLast { it.id == item.id }
            if (at >= 0) all[at] = item else all += item
        }
        return copy(items = all, to = maxOf(to, next.to), isWorking = next.isWorking, canType = next.canType, question = next.question)
    }

    fun withEarlier(page: Conversation): Conversation {
        val known = items.mapTo(mutableSetOf()) { it.id }
        return copy(items = page.items.filter { it.id !in known } + items, from = minOf(from, page.from), isStart = page.isStart)
    }

    companion object {
        /** The person's words, and the names of the files that went along from a phone. */
        fun parts(text: String): Pair<String, List<String>> {
            val lines = text.split('\n')
            val files = lines.takeLastWhile { it.startsWith('/') && "/.smooth/phone-files/" in it }
            return lines.dropLast(files.size).joinToString("\n") to files.map { it.substringAfterLast('/') }
        }
    }
}

/**
 * One agent's conversation, kept fresh while it is looked at, and what the person does in it. Used
 * on the main thread.
 */
class Talking internal constructor(
    val agent: String,
    private val clock: TimeSource = TimeSource.Monotonic,
    private val ask: suspend (what: String, with: JsonObject) -> JsonElement,
) {
    /** What was asked for in one step, and what came back. */
    @Serializable
    data class Detail(val title: String, val asked: String, val cameBack: String)

    /** Sent, and not in the log yet. */
    class Sent(val text: String, internal val at: TimeMark)

    @Serializable
    private data class Note(val note: String? = null)

    var conversation by mutableStateOf<Conversation?>(null)
        private set

    /** Why it can't be read, in words for the person. */
    var problem by mutableStateOf<String?>(null)
        private set
    var sent by mutableStateOf<List<Sent>>(emptyList())
        private set
    var details by mutableStateOf<Map<String, Detail>>(emptyMap())
        private set
    var isBusy by mutableStateOf(false)
        private set
    var isReadingEarlier by mutableStateOf(false)
        private set

    /** A word about the last thing done, and why it didn't work. */
    var note by mutableStateOf<String?>(null)
        private set
    var refusal by mutableStateOf<String?>(null)

    /** The question that was just answered. It stays on the screen for a moment. */
    private var answered by mutableStateOf<String?>(null)
    private var answeredAt: TimeMark? = null
    private var isReading = false

    val question: Conversation.Question? get() = conversation?.question?.takeIf { it.id != answered }
    val isWorking: Boolean get() = conversation?.isWorking == true

    /** For as long as somebody looks: every look has the Mac read a log. */
    suspend fun follow() {
        while (true) {
            read()
            // A Mac that can't is too old to; don't nag it.
            delay(if (problem != null) 15.seconds else if (isWorking || sent.isNotEmpty() || answered != null) 1.seconds else 2.seconds)
        }
    }

    suspend fun read() {
        if (isReading) return
        isReading = true
        try {
            val before = conversation
            val after = before?.to?.takeIf { it > 0 }
            when (val page = page(if (after == null) emptyMap() else mapOf("after" to JsonPrimitive(after)))) {
                is Attempt.Got -> {
                    val next = if (before == null || after == null) page.value else before.with(page.value)
                    settle(next, before)
                    conversation = next
                    problem = null
                }
                is Attempt.Refused -> problem = page.text
                // The app says in its own place that the Mac is gone.
                Attempt.Lost -> Unit
            }
        } finally {
            isReading = false
        }
    }

    /** Takes away what was sent once it is in the log. */
    private fun settle(next: Conversation, before: Conversation?) {
        // The very same can be asked again.
        if (answered != null && (next.question?.id != answered || (answeredAt?.elapsedNow() ?: 9.seconds) > 3.seconds)) answered = null
        if (sent.isEmpty()) return
        val known = before?.items?.mapTo(mutableSetOf()) { it.id }.orEmpty()
        var left = sent
        for (item in next.items) {
            if (item.by != Conversation.By.YOU || item.id in known) continue
            left.firstOrNull { plain(it.text) == plain(item.text) }?.let { left = left - it }
        }
        // A command such as /compact is never said in the log.
        if (!next.isWorking) left = left.filter { it.at.elapsedNow() < 15.seconds }
        sent = left
    }

    suspend fun readEarlier() {
        val now = conversation ?: return
        if (now.isStart || isReadingEarlier) return
        isReadingEarlier = true
        try {
            when (val page = page(mapOf("before" to JsonPrimitive(now.from)))) {
                is Attempt.Got -> conversation = conversation?.withEarlier(page.value)
                is Attempt.Refused -> refusal = page.text
                Attempt.Lost -> refusal = BoardStore.LOST
            }
        } finally {
            isReadingEarlier = false
        }
    }

    suspend fun detail(step: Conversation.Step) {
        when (val got = attempt { thJson.decodeFromJsonElement<Detail>(ask("talk", with("step" to JsonPrimitive(step.id)))) }) {
            is Attempt.Got -> details = details + (step.id to got.value)
            is Attempt.Refused -> refusal = got.text
            Attempt.Lost -> refusal = BoardStore.LOST
        }
    }

    /** True when it went. */
    suspend fun say(text: String): Boolean {
        val answers = question?.takeIf { it.takesWords }
        if (!act("say", "text" to JsonPrimitive(text))) return false
        if (answers != null) hide(answers) else sent = sent + Sent(text, clock.markNow())
        read()
        return true
    }

    suspend fun stop() {
        if (act("stop")) read()
    }

    suspend fun choose(place: Int, question: Conversation.Question) {
        if (!act("answer", "question" to JsonPrimitive(question.id), "option" to JsonPrimitive(place))) return
        hide(question)
        read()
    }

    private fun hide(question: Conversation.Question) {
        answered = question.id
        answeredAt = clock.markNow()
    }

    private suspend fun act(what: String, vararg more: Pair<String, JsonElement>): Boolean {
        if (isBusy) return false
        isBusy = true
        try {
            when (val got = attempt { thJson.decodeFromJsonElement<Note>(ask(what, with(*more))) }) {
                is Attempt.Got -> {
                    note = got.value.note?.ifEmpty { null }
                    refusal = null
                    return true
                }
                is Attempt.Refused -> refusal = got.text
                Attempt.Lost -> refusal = BoardStore.LOST
            }
            return false
        } finally {
            isBusy = false
        }
    }

    private suspend fun page(part: Map<String, JsonElement>): Attempt<Conversation> =
        attempt { withContext(Dispatchers.Default) { thJson.decodeFromJsonElement<Conversation>(ask("talk", with(*part.toList().toTypedArray()))) } }

    private fun with(vararg more: Pair<String, JsonElement>) = JsonObject(mapOf("agent" to JsonPrimitive(agent)) + more)

    private companion object {
        val spaces = Regex("\\s+")
        fun plain(s: String) = s.trim().replace(spaces, " ")
    }
}
