package ai.smoo.smoothflow.app.board

import java.time.Instant
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNamingStrategy
import kotlinx.serialization.json.decodeFromJsonElement

/** What `th` answers: its names have underscores, and a newer one may say more than this app knows. */
@OptIn(ExperimentalSerializationApi::class)
internal val thJson = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
    namingStrategy = JsonNamingStrategy.SnakeCase
}

/**
 * `th`'s projects and the agents on them, as `GET /api/board` tells it. The rules match the web
 * app's (`crates/smooth-web/web/src/flow.ts`) and the iPhone's (`Board.swift`).
 */
@Serializable
data class Board(
    val agents: List<Agent>,
    val repos: List<Repo>,
    /** What an agent can be started on here. */
    val harnesses: List<String> = emptyList(),
    /** The one that work goes to when nobody picks. An older `th` doesn't say, and can't make folders or clone either. */
    val usual: String? = null,
    /** Where a new folder or a clone goes. */
    val newIn: String? = null,
    /** Agents that stopped lately and can be opened again, the last one first. An older `th` doesn't say. */
    val closed: List<Agent>? = null,
) {
    @Serializable
    data class Repo(
        val root: String,
        val project: String,
        val cards: List<Card>,
        /** When something last happened here, in Unix seconds. An older `th` doesn't say. */
        val activeAt: Long? = null,
    )

    @Serializable
    data class Card(
        val id: String,
        val kind: String,
        val lane: String,
        val title: String,
        val who: Agent? = null,
        val project: String? = null,
        val helpers: List<String> = emptyList(),
        val waitsFor: List<String> = emptyList(),
        val ago: String = "",
        /** When something last happened here, in Unix seconds. An older `th` doesn't say. */
        val activeAt: Long? = null,
        /** Of its tasks. */
        val done: Int = 0,
        val total: Int = 0,
    ) {
        val tasksDone: String get() = if (total == 0) "No tasks yet" else "$done of ${counted(total, "task")}"

        /** What to look it up by elsewhere: its issue key, if it has one, and its id. */
        val references: String
            get() {
                val key = WorkName.split(title).key.trim(' ', ':', '·', '-')
                return if (key.isEmpty() || key == id) id else "$key · $id"
            }

        val isDone: Boolean get() = lane == "done"
    }

    /** The most recent first, finished ones last. When `th` doesn't say how recent, those somebody is on come first. */
    val projects: List<Project> by lazy {
        val teams = repos.flatMap { repo ->
            repo.cards.filter { it.kind == "project" && it.title.isNotEmpty() }.map { Project(repo.root, repo.project, it, crew(repo, it)) }
        }
        val taken = teams.flatMap { p -> p.crew.map { it.name } }.toSet()
        // Helpers are on the project of whoever started them, unless they have one.
        teams.map { it.copy(crew = it.crew + agents.startedBy(it.crew, except = taken)) }
            .sortedWith(compareBy<Project> { it.card.isDone }.thenByDescending { it.card.activeAt ?: 0 }.thenBy { it.crew.isEmpty() })
    }

    /** Everyone running on a project, the leader first. */
    private fun crew(repo: Repo, card: Card): List<Agent> {
        val onTasks = listOf(card.who) + repo.cards.filter { it.project == card.id }.map { it.who }
        return (onTasks.filterNotNull() + agents.filter { it.name in card.helpers }).filter { it.isLive }.distinctBy { it.name }
    }

    /** Running agents that are on no project. */
    val alone: List<Agent> by lazy {
        val taken = projects.flatMap { p -> p.crew.map { it.name } }.toSet()
        agents.filter { it.name !in taken }
    }

    fun agent(name: String): Agent? = agents.firstOrNull { it.name == name && it.isLive }

    /** Also one that has closed. */
    fun known(name: String): Agent? = agent(name) ?: closed?.firstOrNull { it.name == name }

    /**
     * What is worked on lately, the newest first, whichever folder it is in. A folder is a label
     * on it, never an order.
     */
    fun work(shown: Set<String> = emptySet(), now: Instant = Instant.now()): List<Work> {
        data class Single(val at: Long, val who: Agent, val folder: String?)
        val all = mutableListOf<Pair<Long, Work>>()
        val single = mutableListOf<Single>()
        val stopped = closedAgents(shown).take(CLOSED_LISTED)
        for (f in folders(shown)) {
            val goals = f.listedGoals(now)
            goals.mapTo(all) { (it.card.activeAt ?: 0) to Work.OnProject(it) }
            f.agents.mapTo(single) { Single(it.activeAt ?: f.activeAt, it, f.name) }
            val isListed = goals.isNotEmpty() || f.agents.isNotEmpty() || stopped.any { it.root == f.root }
            if (!isListed && f.isRecent(now)) all += f.activeAt to Work.InFolder(f)
        }
        homeless(shown).mapTo(single) { Single(it.activeAt ?: 0, it, null) }
        stopped.mapTo(single) { a -> Single(a.activeAt ?: 0, a, repos.firstOrNull { it.root == a.root }?.project) }
        // A helper is a line below the agent that started it, and moves it up when it speaks.
        val everyone = single.map { it.who }
        val groups = single.groupBy { everyone.top(it.who) }
        for (s in single) {
            val group = groups[s.who.name] ?: continue
            all += group.maxOf { it.at } to Work.ByAgent(s.who, s.folder, group.map { it.who }.filter { it.name != s.who.name })
        }
        return all.sortedByDescending { it.first }.map { it.second }
    }

    /** Agents that can be opened again and have no row of their own already. */
    fun closedAgents(shown: Set<String> = emptySet()): List<Agent> = closed.orEmpty().filter { a -> !isShown(a, shown) && agents.none { it.name == a.name } }

    /** Closed agents that [work] leaves out. */
    fun earlierAgents(shown: Set<String> = emptySet()): List<Agent> = closedAgents(shown).drop(CLOSED_LISTED)

    /**
     * Every repo where something happened, the most recent first. [shown] are harness sessions
     * that have a row of their own already; [withUnused] also gives the repos nothing has happened
     * in yet, last.
     */
    fun folders(shown: Set<String> = emptySet(), withUnused: Boolean = false): List<Folder> {
        val goals = projects.filter { !it.card.isDone }.groupBy { it.root }
        val loose = alone.filter { !isShown(it, shown) }.groupBy { root(it) }
        return repos.map { repo ->
            Folder(
                root = repo.root,
                name = repo.project,
                activeAt = repo.activeAt ?: repo.cards.mapNotNull { it.activeAt }.maxOrNull() ?: 0,
                goals = goals[repo.root].orEmpty(),
                agents = loose[repo.root].orEmpty(),
                work = repo.cards.filter { it.kind == "pearl" && it.lane in STARTED }.sortedByDescending { it.activeAt ?: 0 },
            )
        }
            // A temporary folder is somebody's experiment, unless an agent is in it.
            .filter { f -> f.everyone.isNotEmpty() || ((withUnused || f.activeAt > 0) && TEMPORARY.none(f.root::startsWith)) }
            .sortedByDescending { it.activeAt }
    }

    /** Running agents in no repo of the board, such as one started in the home folder. */
    fun homeless(shown: Set<String> = emptySet()): List<Agent> = alone.filter { root(it) == null && !isShown(it, shown) }

    /** The repo an agent works in. An older `th` tells it only by its task. */
    fun root(a: Agent): String? = (a.root ?: job(a).root)?.takeIf { root -> repos.any { it.root == root } }

    private fun isShown(a: Agent, shown: Set<String>) = a.session != null && a.session in shown

    /** Pearls whose agent waits for the person. */
    val askingPearls: Set<String> get() = repos.flatMap { it.cards }.filter { it.who?.isLive == true && it.who.needsYou }.map { it.id }.toSet()

    /**
     * Where a pearl has a screen already: a project has its own, and a task that somebody runs is
     * on its agent's.
     */
    fun place(pearl: String): BoardPlace? {
        for (repo in repos) {
            val card = repo.cards.firstOrNull { it.id == pearl } ?: continue
            if (card.kind == "project") return BoardPlace.OfProject(repo.root, pearl)
            return card.who?.takeIf { it.isLive }?.let { BoardPlace.OfAgent(it.name) }
        }
        return null
    }

    fun job(who: Agent): Job {
        var helps: Job? = null
        for (repo in repos) {
            val mine = repo.cards.filter { it.who?.name == who.name }
            val card = mine.firstOrNull { it.kind != "project" } ?: mine.firstOrNull()
            if (card != null) return Job(who, repo.root, card, if (card.kind == "project") card else repo.cards.firstOrNull { it.id == card.project })
            // Started by a project's leader, with no task right now.
            if (helps == null) repo.cards.firstOrNull { it.kind == "project" && who.name in it.helpers }?.let { helps = Job(who, repo.root, project = it) }
        }
        return helps ?: Job(who)
    }

    /** Everybody who waits for the person. */
    val asks: List<Job> get() = agents.filter { it.needsYou }.map(::job)

    companion object {
        /** How many closed agents stand among the work. The rest are a fold away, or they would bury what is going on. */
        const val CLOSED_LISTED = 6
        private val STARTED = setOf("needs-you", "working", "left-unfinished")
        private val TEMPORARY = listOf("/private/tmp/", "/tmp/")

        fun decode(data: JsonElement): Board = thJson.decodeFromJsonElement(data)
    }
}

/** One coding agent `th` knows. */
@Serializable
data class Agent(
    val name: String,
    val harness: String,
    val isLive: Boolean,
    val isWorking: Boolean,
    val needsYou: Boolean,
    val ago: String,
    val summary: String,
    /** It runs in the background, so its terminal can be shown here. */
    val hasTerminal: Boolean,
    val question: String? = null,
    /** The repo it works in, and its harness's own session. An older `th` doesn't say. */
    val root: String? = null,
    val session: String? = null,
    /** The agent that started it, if one did. */
    val startedBy: String? = null,
    /** When it last said something, in Unix seconds. */
    val activeAt: Long? = null,
    /** What it answered with last, as its harness spells it. Nothing before its first answer, or from an older `th`. */
    val model: String? = null,
) {
    /** Its terminal, or its log when it runs in a window of its own. */
    val canBeShown: Boolean get() = isLive || hasTerminal
    val harnessName: String get() = harnessTitle(harness)
    val modelName: String? get() = model?.let(Seat::modelTitle)

    /** "Claude Code, Opus 5.6" */
    val runsOn: String get() = listOfNotNull(harnessName, modelName).joinToString(", ")

    /** "waiting for you", "working", "quiet for 4m" */
    val doing: String
        get() = when {
            !isLive -> if (ago == "now") "closed just now" else "closed $ago ago"
            needsYou -> "waiting for you"
            isWorking -> "working"
            else -> "quiet for $ago"
        }
}

/** Whoever [leads] started, and whoever those started, except the ones in [except]. */
fun List<Agent>.startedBy(leads: List<Agent>, except: Set<String>): List<Agent> {
    val known = leads.mapTo(mutableSetOf()) { it.name }
    val found = mutableListOf<Agent>()
    do {
        val more = filter { it.startedBy != null && it.startedBy in known && it.name !in except && known.add(it.name) }
        found += more
    } while (more.isNotEmpty())
    return found
}

/**
 * The first agent in the line of those that started [a], as far as they are here. [a] itself when
 * nobody here did.
 */
fun List<Agent>.top(a: Agent): String {
    val line = mutableListOf(a.name)
    while (true) {
        val by = firstOrNull { it.name == line.last() }?.startedBy ?: break
        if (none { it.name == by }) break
        // Names used again could close a circle, and then nobody would be listed.
        if (by in line) return a.name
        line += by
    }
    return line.last()
}

fun harnessTitle(id: String): String = when (id) {
    "claude", "claude-code" -> "Claude Code"
    "codex" -> "Codex"
    "opencode" -> "OpenCode"
    "antigravity", "agy" -> "Antigravity"
    else -> id
}

/** "1 task", "3 tasks" */
fun counted(n: Int, one: String): String = "$n ${if (n == 1) one else one + "s"}"

data class Project(
    val root: String,
    /** The repo's name. */
    val repo: String,
    val card: Board.Card,
    val crew: List<Agent>,
) {
    val title: String get() = WorkName.of(card.title)
    val lead: String? get() = card.who?.name
    val isWorking: Boolean get() = crew.any { it.isWorking }
    val needsYou: Boolean get() = crew.any { it.needsYou }
}

/**
 * A project as a person thinks of it: a repo, with who works there and what is going on. Its goals
 * ([Project]) are part of it.
 */
data class Folder(
    val root: String,
    val name: String,
    /** When something last happened here, in Unix seconds. */
    val activeAt: Long,
    /** Goals not finished yet, the most recent first. */
    val goals: List<Project>,
    /** Running agents that are on none of the goals. */
    val agents: List<Agent>,
    /** Tasks somebody has started, the most recent first. */
    val work: List<Board.Card>,
) {
    val everyone: List<Agent> get() = goals.flatMap { it.crew } + agents
    val needsYou: Boolean get() = everyone.any { it.needsYou }
    val isWorking: Boolean get() = everyone.any { it.isWorking }

    /** Worked in lately, or somebody is there now. */
    fun isRecent(now: Instant = Instant.now()): Boolean = everyone.isNotEmpty() || isRecent(activeAt, now)

    /** The goals to show in a list: old ones nobody is on would bury the rest. */
    fun listedGoals(now: Instant = Instant.now()): List<Project> = goals.filter { it.crew.isNotEmpty() || isRecent(it.card.activeAt ?: 0, now) }

    /** Tasks somebody started lately. Older ones were probably just never closed. */
    fun recentWork(now: Instant = Instant.now()): List<Board.Card> = work.filter { isRecent(it.activeAt ?: 0, now) || it.who?.isLive == true }

    /** What to say below its name: the latest task, else the latest goal. */
    fun doing(now: Instant = Instant.now()): String? = (recentWork(now).firstOrNull() ?: listedGoals(now).firstOrNull()?.card)?.let { WorkName.of(it.title) }

    /** "now", "3h ago", "2d ago" */
    fun lastActive(now: Instant = Instant.now()): String {
        if (activeAt == 0L) return ""
        val minutes = maxOf(0, (now.epochSecond - activeAt) / 60)
        return when {
            // It is told to ten minutes.
            minutes < 20 -> "now"
            minutes < 60 -> "${minutes}m ago"
            minutes < 1440 -> "${minutes / 60}h ago"
            else -> "${minutes / 1440}d ago"
        }
    }

    private companion object {
        const val RECENT = 14 * 86_400L
        fun isRecent(at: Long, now: Instant) = at > now.epochSecond - RECENT
    }
}

/**
 * One line of the list of projects: a project with its team, an agent that works on something of
 * its own with the helpers it started, or a folder worked in lately that has neither.
 */
sealed interface Work {
    val id: String

    data class OnProject(val project: Project) : Work {
        override val id get() = "project ${project.root} ${project.card.id}"
    }

    data class ByAgent(val agent: Agent, val folder: String?, val helpers: List<Agent> = emptyList()) : Work {
        override val id get() = "agent ${agent.name}"
    }

    data class InFolder(val folder: Folder) : Work {
        override val id get() = "folder ${folder.root}"
    }
}

/** What an agent works on: its own task if it has one, else the project it is on. */
data class Job(val who: Agent, val root: String? = null, val card: Board.Card? = null, val project: Board.Card? = null) {
    /** What a message to it is about. */
    val about: Board.Card? get() = card ?: project
}

sealed interface BoardPlace {
    data class OfProject(val root: String, val id: String) : BoardPlace
    data class OfAgent(val name: String) : BoardPlace
}
