package ai.smoo.smoothflow.app.board

import ai.smoo.smoothflow.app.flow.Refusal
import ai.smoo.smoothflow.app.flow.str
import androidx.compose.runtime.mutableStateMapOf
import java.util.Base64
import kotlin.coroutines.cancellation.CancellationException
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerializationException
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.decodeFromJsonElement

/** Something with a story: a project, a task, or an agent by its name. */
data class StoryKey(val root: String, val id: String)

data class BoardState(
    val board: Board? = null,
    /** Why the board can't be read, in words for the person. */
    val problem: String? = null,
    val stories: Map<StoryKey, Story> = emptyMap(),
    /** What each folder's page says, by its root. */
    val folders: Map<String, FolderBrief> = emptyMap(),
    /** Closed agents being opened again. */
    val resuming: Set<String> = emptySet(),
)

/** How something the person did went. */
sealed interface Outcome<out T> {
    data class Done<T>(val value: T) : Outcome<T>

    /** Why it didn't work, in words for the person. */
    data class Failed(val text: String) : Outcome<Nothing>
}

/**
 * The Mac's projects and agents, and what the person does on them, asked for over the flow socket
 * (`flow.board`). Twin of the iPhone's `BoardStore`.
 */
class BoardStore(
    /** Makes the photos and files of one message. */
    private val filesFor: ((ask: suspend (String, JsonElement) -> JsonElement) -> PhoneFiles)? = null,
    private val ask: suspend (what: String, with: JsonElement) -> JsonElement,
) {
    /** What `th` said about it. */
    @Serializable
    data class Answer(val note: String? = null, val id: String? = null, val root: String? = null, val agent: String? = null)

    private val _state = MutableStateFlow(BoardState())
    val state: StateFlow<BoardState> = _state.asStateFlow()

    /** Half-written messages, by what they are for. The screens read and write these on the main thread. */
    val drafts = mutableStateMapOf<String, String>()

    /** Photos and files that go along with them. */
    private val attached = mutableMapOf<String, PhoneFiles>()

    /** What was said with each agent, by its name. */
    private val conversations = mutableMapOf<String, Talking>()

    fun talking(agent: String): Talking = synchronized(lock) { conversations.getOrPut(agent) { Talking(agent) { what, with -> ask(what, with) } } }

    fun files(draft: String): PhoneFiles = attached.getOrPut(draft) { checkNotNull(filesFor) { "no files here" }(ask) }

    /** Answers can overtake each other; an old one must not undo a new one. */
    private val lock = Any()
    private var turn = 0
    private val storyTurns = mutableMapOf<StoryKey, Int>()

    /** Counts up when there is another Mac. */
    private var mac = 0

    /** Another Mac, or none: nothing here is true any more. What the person was writing stays. */
    fun reset() = synchronized(lock) {
        turn++
        mac++
        conversations.clear()
        storyTurns.keys.toList().forEach { storyTurns[it] = storyTurns.getValue(it) + 1 }
        _state.update { BoardState(resuming = it.resuming) }
    }

    // Reading

    /** Fresh for as long as somebody looks. */
    suspend fun follow() {
        while (true) {
            refresh()
            // A Mac that doesn't answer may be too old to; don't nag it.
            delay(if (state.value.problem == null) 4.seconds else 30.seconds)
        }
    }

    suspend fun follow(key: StoryKey) {
        while (true) {
            read(key)
            delay(4.seconds)
        }
    }

    suspend fun refresh() {
        val mine = synchronized(lock) { ++turn }
        val next = attempt { withContext(Dispatchers.Default) { Board.decode(ask("", JsonNull)) } }
        synchronized(lock) {
            if (mine != turn) return
            _state.update {
                when (next) {
                    is Attempt.Got -> it.copy(board = next.value, problem = null)
                    is Attempt.Refused -> it.copy(problem = next.text)
                    // What was known stays; the app says in its own place that the Mac is gone.
                    Attempt.Lost -> it
                }
            }
        }
    }

    suspend fun read(key: StoryKey) {
        val mine = synchronized(lock) { ((storyTurns[key] ?: 0) + 1).also { storyTurns[key] = it } }
        val story = attempt { withContext(Dispatchers.Default) { Story.decode(ask("card", with("root" to key.root, "id" to key.id))) } }
        synchronized(lock) {
            if (story is Attempt.Got && storyTurns[key] == mine) _state.update { it.copy(stories = it.stories + (key to story.value)) }
        }
    }

    /**
     * A folder's page: git, files and where things stand. The Mac reads logs and asks GitHub for
     * it, so not as often as the rest.
     */
    suspend fun followFolder(root: String) {
        while (true) {
            val from = synchronized(lock) { mac }
            val brief = attempt { FolderBrief.decode(ask("folder", with("root" to root))) }
            synchronized(lock) {
                if (brief is Attempt.Got && from == mac) _state.update { it.copy(folders = it.folders + (root to brief.value)) }
            }
            delay(
                when (brief) {
                    is Attempt.Got -> 15.seconds
                    // An older Mac has no such page; the agents and projects are still there.
                    is Attempt.Refused -> 60.seconds
                    Attempt.Lost -> 3.seconds
                },
            )
        }
    }

    /** One file that a folder's page lists. */
    suspend fun file(path: String, root: String): Outcome<ByteArray> = outcome {
        withContext(Dispatchers.Default) {
            val data = (ask("file", with("root" to root, "path" to path)) as? JsonObject)?.str("data") ?: throw SerializationException("no file")
            Base64.getDecoder().decode(data)
        }
    }

    /** Every pearl on the Mac and what connects them. Big, so only when asked for. */
    suspend fun graph(): Outcome<SpaceData> = outcome(lost = "Waiting for your Mac…") { withContext(Dispatchers.Default) { SpaceData.decode(ask("graph", JsonNull)) } }

    /** The models and templates to choose from. */
    suspend fun teams(root: String?): Outcome<Teams> = outcome { Teams.decode(ask("teams", with("root" to root))) }

    // Doing something

    /** Say something to an agent, or answer what it asked. */
    suspend fun send(text: String, agent: Agent): Outcome<Answer> {
        val board = state.value.board
        val job = board?.job(agent)
        val root = job?.root ?: board?.repos?.firstOrNull()?.root ?: return Outcome.Failed("${agent.name} is not running any more.")
        return act("send", with("root" to root, "to" to agent.name, "body" to text, "about" to job?.about?.id))
    }

    /** Put an agent on a pearl nobody is on. Without [on], a project's own leader. */
    suspend fun start(key: StoryKey, said: String, on: String? = null): Outcome<Answer> =
        act("start", with("root" to key.root, "id" to key.id, "said" to said, "on" to on))

    /** Open a closed agent again, where it left off. However often it is tapped, once. */
    suspend fun resume(agent: Agent): Outcome<Answer> {
        synchronized(lock) {
            if (agent.name in state.value.resuming) return Outcome.Done(Answer())
            _state.update { it.copy(resuming = it.resuming + agent.name) }
        }
        try {
            return act("resume", with("agent" to agent.name))
        } finally {
            _state.update { it.copy(resuming = it.resuming - agent.name) }
        }
    }

    /** Something new: an agent on it, or a team on a project of its own. */
    suspend fun begin(start: Start): Outcome<Answer> = act("begin", start.toJson())

    suspend fun rename(project: Project, name: String): Outcome<Answer> = act("rename", with("root" to project.root, "id" to project.card.id, "name" to name))

    private suspend fun act(what: String, with: JsonObject): Outcome<Answer> = outcome { thJson.decodeFromJsonElement<Answer>(ask(what, with)) }.also { if (it is Outcome.Done) refresh() }

    private suspend fun <T> outcome(lost: String = LOST, work: suspend () -> T): Outcome<T> = when (val got = attempt(work)) {
        is Attempt.Got -> Outcome.Done(got.value)
        is Attempt.Refused -> Outcome.Failed(got.text)
        Attempt.Lost -> Outcome.Failed(lost)
    }

    companion object {
        const val LOST = "The connection to your Mac was lost. Try again."
        const val UNREADABLE = "Can't read what your Mac says. Update SmoothFlow or Smooth."

        private fun with(vararg pairs: Pair<String, String?>) = JsonObject(pairs.associate { (key, value) -> key to (value?.let(::JsonPrimitive) ?: JsonNull) })
    }
}

/** How asking the Mac for something went. */
internal sealed interface Attempt<out T> {
    data class Got<T>(val value: T) : Attempt<T>
    data class Refused(val text: String) : Attempt<Nothing>
    data object Lost : Attempt<Nothing>
}

internal suspend fun <T> attempt(work: suspend () -> T): Attempt<T> = try {
    Attempt.Got(work())
} catch (e: Refusal) {
    Attempt.Refused(e.text)
} catch (_: IllegalArgumentException) {
    // A `SerializationException` is one too.
    Attempt.Refused(BoardStore.UNREADABLE)
} catch (_: CancellationException) {
    // Whoever asked has gone, or the connection has.
    currentCoroutineContext().ensureActive()
    Attempt.Lost
} catch (_: Exception) {
    Attempt.Lost
}
