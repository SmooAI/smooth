package ai.smoo.smoothflow.app.board

import ai.smoo.smoothflow.app.flow.FlowFrames
import java.time.Instant
import kotlinx.serialization.EncodeDefault
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.put

/** What was said and done on one project, task or agent: `GET /api/board/card`. */
@Serializable
data class Story(
    val about: String,
    val log: List<Event>,
    val tasks: List<Task>,
    val docs: List<Doc>,
    val messages: List<Message>,
    val changes: List<Change>,
) {
    @Serializable data class Event(val time: String, val at: String, val text: String)

    @Serializable data class Task(val id: String, val title: String, val isDone: Boolean)

    @Serializable data class Doc(val name: String, val by: String, val content: String)

    @Serializable data class Message(val id: String, val peer: String, val isMine: Boolean, val body: String, val at: String, val time: String)

    @Serializable data class File(val path: String, val added: Int, val removed: Int)

    @Serializable data class Change(val branch: String, val files: List<File>)

    /** [by] is null for something that happened. */
    data class Line(val id: String, val at: String, val text: String, val by: String? = null, val isMine: Boolean = false)

    /** The log and the messages in one order. Worked out once, not on every draw. */
    val lines: List<Line> by lazy {
        val said = messages.map { it.time to Line(it.id, it.at, if (it.isMine) withoutSubject(it.body) else it.body, it.peer, it.isMine) }
        val happened = log.mapIndexed { i, e -> e.time to Line("log-$i", e.at, e.text) }
        (said + happened).sortedBy { (time, _) -> FlowFrames.parseInstant(time) ?: Instant.MIN }.map { it.second }
    }

    companion object {
        /** `th` starts a message with what it is about; here that is on screen already. */
        private val subject = Regex("""^About (?:project|pearl) \S+ \([\s\S]*?\): """)

        private fun withoutSubject(body: String) = body.replaceFirst(subject, "")

        fun decode(data: JsonElement): Story = thJson.decodeFromJsonElement<Story>(data).also { it.lines }

        /** The documents on an agent's work, then the files it wrote itself. */
        fun docs(work: Story?, own: Story?): List<Doc> {
            val shared = work?.docs.orEmpty()
            return shared + own?.docs.orEmpty().filter { d -> shared.none { it.name == d.name } }
        }
    }
}

/** One agent of a project, before it exists. No model or effort: as its harness is set up. */
@OptIn(ExperimentalSerializationApi::class)
@Serializable
data class Seat(
    val role: String,
    val on: String,
    val model: String? = null,
    val effort: String? = null,
    @EncodeDefault val job: String = "",
) {
    /** "Codex, GPT-6.3 Astra at high effort" */
    val runsOn: String get() = harnessTitle(on) + (model?.let { ", ${modelTitle(it)}" } ?: "") + (effort?.let { " at $it effort" } ?: "")

    /** `codex:gpt-6.3-astra@high`, as `th` reads it. */
    val short: String get() = on + (model?.let { ":$it" } ?: "") + (effort?.let { "@$it" } ?: "")

    companion object {
        /** `claude-opus-5-6` is Opus 5.6. `th` has the same in `project_team.rs`. */
        fun modelTitle(id: String): String {
            if ('/' in id) return id
            fun isNumber(w: String) = w.firstOrNull()?.isDigit() == true
            val out = StringBuilder()
            var was = ""
            // A date at the end says which build it is, not which model.
            for (w in id.removePrefix("claude-").split('-').filter { it.isNotEmpty() && (it.length < 8 || !isNumber(it)) }) {
                out.append(if (out.isEmpty()) "" else if (out.toString() == "GPT") "-" else if (isNumber(was) && isNumber(w)) "." else " ")
                out.append(if (w == "gpt") "GPT" else w.replaceFirstChar(Char::uppercase))
                was = w
            }
            return out.toString()
        }
    }
}

@Serializable
data class Team(
    val lead: Seat,
    val helpers: List<Seat> = emptyList(),
    /** The folder they all start in. Without one, the repo itself. */
    val dir: String? = null,
    /** They may trust that folder, so that no harness stops to ask. */
    val trust: Boolean? = null,
) {
    /** "Claude Code, Opus 5.6 at high effort and 2 helpers" */
    val summary: String get() = lead.runsOn + if (helpers.isEmpty()) "" else " and ${counted(helpers.size, "helper")}"
}

/** The models and templates to choose from: `GET /api/board/teams`. */
@Serializable
data class Teams(val templates: List<Template>) {
    @Serializable
    data class Template(
        val name: String,
        val title: String,
        val about: String,
        val team: Team,
        /** Why it can't be used on this computer. */
        val missing: List<String> = emptyList(),
    )

    companion object {
        fun decode(data: JsonElement): Teams = thJson.decodeFromJsonElement(data)
    }
}

/** Something new to start: what the person wrote, where, and who works on it. `th board begin` takes it. */
data class Start(
    val said: String,
    val place: Place,
    /** Null for the usual agent. */
    val team: Team? = null,
    /** The agents may trust the folder. */
    val trust: Boolean = false,
) {
    sealed interface Place {
        /** A folder there is. */
        data class There(val root: String) : Place

        /** One to make, by its name. */
        data class New(val name: String) : Place

        /** A repository to clone. */
        data class Clone(val from: String) : Place
    }

    fun toJson(): JsonObject = buildJsonObject {
        put("said", said.trim())
        when (place) {
            is Place.There -> put("root", place.root)
            is Place.New -> put("folder", place.name.trim())
            is Place.Clone -> put("clone", place.from.trim())
        }
        // One agent needs no project around it.
        if (team != null) if (team.helpers.isEmpty()) put("on", team.lead.short) else put("team", thJson.encodeToJsonElement(team))
        put("trust", JsonPrimitive(trust))
    }

    /** The folder it is about to work in, as people call it. Null until it is said. */
    val folderName: String?
        get() = when (place) {
            is Place.There -> place.root.trimEnd('/').substringAfterLast('/')
            is Place.New -> place.name
            is Place.Clone -> repoName(place.from)
        }.trim().ifEmpty { null }

    /** `th` says exactly what is wrong; this only knows whether something is missing. */
    val isReady: Boolean get() = folderName != null && said.isNotBlank()

    companion object {
        private val small = setOf(
            "a", "an", "the", "to", "of", "for", "and", "in", "on", "with", "that", "which", "my", "our", "me", "i", "we", "want", "please", "can", "you", "it",
            "build", "make", "create", "write", "start", "add", "new", "app", "project",
        )

        fun repoName(from: String): String = from.trim().split('/', ':').lastOrNull { it.isNotEmpty() }.orEmpty().removeSuffix(".git")

        /** "Build a recipe scaler that prints" is a folder called `recipe-scaler-prints`. */
        fun suggestedFolder(said: String): String =
            said.lowercase().split(Regex("[^a-z0-9]+")).filter { it.isNotEmpty() && it !in small }.take(3).joinToString("-")
    }
}
