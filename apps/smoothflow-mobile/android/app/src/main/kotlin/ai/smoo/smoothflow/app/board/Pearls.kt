package ai.smoo.smoothflow.app.board

import ai.smoo.smoothflow.app.flow.FlowClientRules
import ai.smoo.smoothflow.app.flow.FlowSession
import java.text.Normalizer
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.decodeFromJsonElement

@Serializable
data class Pearl(
    val id: String,
    /** The name of its project, one of [SpaceData.projects]. */
    val project: String,
    val title: String,
    /** `open`, `in_progress` or `closed`. */
    val status: String,
    val priority: Int,
    val kind: String,
    val parent: String? = null,
    val created: String,
    val updated: String,
) {
    val isFinished: Boolean get() = status == "closed"
    val statusName: String
        get() = when (status) {
            "in_progress" -> "In progress"
            "closed" -> "Finished"
            else -> "Open"
        }
}

/** Every pearl on the Mac and what connects them. */
@Serializable
data class SpaceData(val pearls: List<Pearl>, val links: List<Link> = emptyList(), val projects: List<Spec>? = null) {
    @Serializable data class Link(val from: String, val to: String, val kind: String = "blocks")

    @Serializable data class Spec(val name: String, val partOf: String? = null, val path: String? = null)

    /** Where each project's folder is. */
    val roots: Map<String, String> get() = projects.orEmpty().asReversed().mapNotNull { p -> p.path?.let { p.name to it } }.toMap()

    companion object {
        // Unlike the rest of what `th` says, this has its names with capitals.
        private val json = Json { ignoreUnknownKeys = true; explicitNulls = false }

        fun decode(data: JsonElement): SpaceData = json.decodeFromJsonElement(data)
    }
}

/** Finds pearls by their words, among thousands, as fast as someone types. */
class PearlFinder(data: SpaceData) {
    private class Known(val pearl: Pearl, val title: String, val text: String)

    val roots: Map<String, String> = data.roots

    // Unfinished ones first, then the last to change, so a search only has to filter.
    private val known = data.pearls
        .sortedWith(compareBy<Pearl> { it.isFinished }.thenByDescending { it.updated }.thenByDescending { it.id })
        .map { p -> folded(p.title).let { Known(p, it, "$it ${folded(p.id)} ${folded(p.project)}") } }

    /** The best ones: a word of the title that starts like the query beats one in the middle. */
    fun find(query: String, limit: Int = 40): List<Pearl> {
        val words = words(query)
        val first = words.firstOrNull() ?: return emptyList()
        val starts = mutableListOf<Pearl>()
        val rest = mutableListOf<Pearl>()
        for (k in known) {
            if (!words.all(k.text::contains)) continue
            if (k.title.startsWith(first) || " $first" in k.title || k.pearl.id == first) {
                starts += k.pearl
                if (starts.size == limit) break
            } else if (rest.size < limit) {
                rest += k.pearl
            }
        }
        return (starts + rest).take(limit)
    }

    companion object {
        private val marks = Regex("\\p{Mn}+")
        private val space = Regex("\\s+")

        private fun folded(s: String) = Normalizer.normalize(s, Normalizer.Form.NFD).replace(marks, "").lowercase()

        fun words(query: String): List<String> = folded(query).split(space).filter { it.isNotEmpty() }

        /** Every word is somewhere in [text], in any order. */
        fun matches(words: List<String>, text: String): Boolean = folded(text).let { t -> words.all(t::contains) }
    }
}

/** What the board and the sessions have for a search. */
data class SearchHits(val folders: List<Folder>, val projects: List<Project>, val agents: List<Agent>, val sessions: List<FlowSession>) {
    val isEmpty: Boolean get() = folders.isEmpty() && projects.isEmpty() && agents.isEmpty() && sessions.isEmpty()

    companion object {
        fun of(words: List<String>, board: Board?, sessions: List<FlowSession>, home: String): SearchHits {
            fun has(vararg texts: String?) = PearlFinder.matches(words, texts.filterNotNull().joinToString(" "))
            return SearchHits(
                folders = if (words.isEmpty()) emptyList() else board?.folders().orEmpty().filter { has(it.name) },
                projects = board?.projects.orEmpty().filter { p -> has(p.card.title, p.card.id, p.repo, *p.crew.map { it.name }.toTypedArray()) },
                agents = (board?.agents.orEmpty() + board?.closedAgents().orEmpty()).filter { has(it.name, it.runsOn, it.summary) },
                sessions = if (words.isEmpty()) emptyList() else sessions.filter { has(FlowClientRules.tabTitle(it, home), it.title, it.pearlId, FlowClientRules.projectName(it), it.kind) },
            )
        }
    }
}
