package ai.smoo.smoothflow.app.flow

import ai.smoo.smoothflow.app.board.WorkName

/*
 * The SmoothFlow Client Spec's rules (docs/Architecture/SmoothFlow-Client-Spec.md), as a phone
 * needs them. The reference is `crates/smooth-flow-client`; ConformanceVectorTest replays its
 * vectors (spec/vectors) against these functions. Change a rule in Rust first, then here.
 */

/** The center tabs (spec §4). The phone's Chat tab is its Activity view. */
enum class FlowCenterTab(val wire: String) {
    TERMINAL("terminal"), DIFF("diff"), PR("pr"), ACTIVITY("activity");

    companion object {
        fun parse(wire: String?): FlowCenterTab? = entries.firstOrNull { it.wire == wire }
    }
}

/** How much the Activity tab has to show. */
enum class FlowActivityDepth(val wire: String) {
    /** `hooks` / `native` harnesses: the full event log. */
    FULL("full"),

    /** `scrape` harnesses: supervision events only. */
    THIN("thin"),

    /** A shell reports nothing. */
    NONE("none"),
}

/**
 * Which center tabs a session can use (spec §4, `CenterTabGate`). Diff and PR
 * follow the worktree; only Activity follows the harness. Tabs are disabled,
 * never hidden.
 */
data class FlowTabGate(val diff: Boolean, val pr: Boolean, val activity: FlowActivityDepth) {
    fun allows(tab: FlowCenterTab): Boolean = when (tab) {
        FlowCenterTab.TERMINAL -> true
        FlowCenterTab.DIFF -> diff
        FlowCenterTab.PR -> pr
        FlowCenterTab.ACTIVITY -> activity != FlowActivityDepth.NONE
    }

    /** The tab to land on when the current one isn't allowed. */
    fun resolve(tab: FlowCenterTab): FlowCenterTab = if (allows(tab)) tab else FlowCenterTab.TERMINAL

    /** The hint for a disabled tab, so it never reads as broken. */
    fun whyNot(tab: FlowCenterTab): String? {
        if (allows(tab)) return null
        return when (tab) {
            FlowCenterTab.TERMINAL -> null
            FlowCenterTab.DIFF -> "Not in a git repository"
            FlowCenterTab.PR -> if (diff) "No branch (detached HEAD)" else "Not in a git repository"
            FlowCenterTab.ACTIVITY -> "A shell reports no activity"
        }
    }

    /** The handoff packet's `head` and `branch`, once this phone has fetched it. */
    data class Packet(val head: String?, val branch: String?)

    companion object {
        /** No session focused: terminal only. */
        val NOTHING = FlowTabGate(diff = false, pr = false, activity = FlowActivityDepth.NONE)

        /**
         * The gate from the session's kind and branch, the harness's
         * `state_source`, and — once loaded — the handoff packet. Before the
         * packet arrives a branch on the row counts as "in a repo", so Diff
         * doesn't start greyed out and flicker on.
         */
        fun of(kind: String, sessionBranch: String?, harnessStateSource: String?, packet: Packet?): FlowTabGate {
            // The packet's branch wins when it has one; a packet without one falls back to the row's.
            val branch = usableBranch(packet?.branch ?: sessionBranch)
            val inRepo = if (packet != null) !packet.head.isNullOrBlank() else branch != null
            return FlowTabGate(diff = inRepo, pr = inRepo && branch != null, activity = activityDepth(kind, harnessStateSource))
        }

        /** The gate for a session row: its harness from the engine's list, the packet when fetched. */
        fun of(session: FlowSession, harnesses: List<FlowHarness>, handoff: FlowHandoff?): FlowTabGate = of(
            kind = session.kind,
            sessionBranch = session.branch,
            harnessStateSource = harnesses.firstOrNull { it.name == session.kind }?.stateSource,
            packet = handoff?.handoff?.let { Packet(it.head, it.branch) },
        )

        /** `HEAD` (detached) or blank is no branch to hang a PR on. */
        fun usableBranch(raw: String?): String? = raw?.trim()?.takeIf { it.isNotEmpty() && it != "HEAD" }

        /**
         * Activity depth from the kind and the harness's `state_source`. An
         * unknown harness keeps the full view rather than hiding events it may
         * well send.
         */
        fun activityDepth(kind: String, harnessStateSource: String?): FlowActivityDepth = when {
            kind == "shell" -> FlowActivityDepth.NONE
            harnessStateSource == "scrape" -> FlowActivityDepth.THIN
            else -> FlowActivityDepth.FULL
        }
    }
}

/** One fleet group: a project's sessions, or "shells". */
data class FlowFleetGroup(val project: String, val sessions: List<FlowSession>)

/** The fleet footer counts (spec §4). `dead` counts nowhere. */
data class FlowFleetCounts(
    /** `working` or `starting`. */
    val working: Int = 0,
    /** `needs_you` or `limited`. */
    val needsYou: Int = 0,
    val done: Int = 0,
    val idle: Int = 0,
)

object FlowClientRules {
    /**
     * The Mac's `$HOME`, as far as a phone knows it. The flow protocol doesn't
     * carry it yet, so it is "" — only a literal `~` titles as `~`, and a session
     * rooted at the Mac's home shows that folder's name instead.
     */
    const val REMOTE_HOME = ""

    // ---- Titles (spec §5)

    /** A title that is only a path — inference titles a session by its directory. */
    fun looksLikePath(s: String): Boolean = s.startsWith('/') || s.startsWith('~')

    /** `/a/b/c` → `c`, `~` or `home` → `~`, `/` → `/`; null for a blank path. A trailing slash is ignored. */
    fun folderName(path: String, home: String): String? {
        val p = path.trim()
        if (p.isEmpty()) return null
        val trimmed = p.trimEnd('/')
        if (p == "~" || (home.isNotEmpty() && trimmed == home.trimEnd('/'))) return "~"
        if (trimmed.isEmpty()) return "/"
        return trimmed.substringAfterLast('/')
    }

    /**
     * The tab title: a name someone gave it, else a title that isn't just a path, without the
     * reference it starts with. With neither, an agent has its pearl id, and anything else the
     * folder name (of the path title, or of the worktree, or the project), else the kind. Never
     * a whole path.
     */
    fun tabTitle(s: FlowSession, home: String): String {
        val t = s.title.trim()
        if (s.titlePinned && t.isNotEmpty()) return t
        if (t.isNotEmpty() && !looksLikePath(t)) return WorkName.of(t)
        if (s.kind != "shell") pearl(s)?.let { return it }
        val worktree = s.worktree.orEmpty()
        val dir = when {
            t.isNotEmpty() -> t
            worktree.isNotEmpty() -> worktree
            else -> s.project.orEmpty()
        }
        return folderName(dir, home) ?: s.kind
    }

    /** The pearl id or issue key to show quietly beside [tabTitle], unless that is the title. */
    fun reference(s: FlowSession, home: String): String? {
        val key = pearl(s) ?: if (s.titlePinned) "" else WorkName.split(s.title).key.trim(' ', ':', '·', '-')
        return key.takeUnless { it.isEmpty() || it == tabTitle(s, home) }
    }

    private fun pearl(s: FlowSession): String? = s.pearlId?.trim()?.takeIf { it.isNotEmpty() }

    // ---- Fleet (spec §4)

    /** The project's folder name (`project`'s last path component). */
    fun projectName(s: FlowSession): String = folderName(s.project.orEmpty(), "") ?: s.project.orEmpty()

    /**
     * Sessions grouped by project name, in first-seen order, with plain shells
     * gathered under "shells" **last**, so a shell never splits the project
     * groups (th-a14327). [ordered] is the fleet's order.
     */
    fun grouped(ordered: List<FlowSession>): List<FlowFleetGroup> {
        val groups = LinkedHashMap<String, MutableList<FlowSession>>()
        val (shells, agents) = ordered.partition { it.kind == "shell" }
        for (s in agents) groups.getOrPut(projectName(s)) { mutableListOf() }.add(s)
        val out = groups.map { (project, sessions) -> FlowFleetGroup(project, sessions) }
        return if (shells.isEmpty()) out else out + FlowFleetGroup("shells", shells)
    }

    /** The footer counts. */
    fun counts(ordered: List<FlowSession>): FlowFleetCounts {
        var working = 0
        var needsYou = 0
        var done = 0
        var idle = 0
        for (s in ordered) {
            when (s.state) {
                FlowState.WORKING, FlowState.STARTING -> working++
                FlowState.NEEDS_YOU, FlowState.LIMITED -> needsYou++
                FlowState.DONE -> done++
                FlowState.IDLE -> idle++
                FlowState.DEAD -> Unit
            }
        }
        return FlowFleetCounts(working, needsYou, done, idle)
    }

    // ---- Directory field (spec §6)

    /**
     * `/Users/me/dev/x` → `~/dev/x`; `home` itself → `~`. A path that merely
     * starts with the same characters (`/Users/meta`) is left alone.
     */
    fun abbreviate(path: String, home: String): String {
        if (path == home) return "~"
        if (!path.startsWith(home)) return path
        val rest = path.substring(home.length)
        return if (rest.startsWith('/')) "~$rest" else path
    }

    /**
     * What typing a path means: `~` and `~/x` expand against `home`, an absolute
     * path is used as-is (trimmed), and anything else is a search, not a path.
     */
    fun expandedPath(typed: String, home: String): String? {
        val t = typed.trim()
        if (t == "~") return home
        if (t.startsWith("~/")) return "$home/${t.substring(2)}"
        return t.takeIf { it.startsWith('/') }
    }

    /** The highlighted match after an arrow key, clamped to the list. */
    fun moved(index: Int, delta: Int, count: Int): Int {
        if (count <= 0) return 0
        return (index + delta).coerceIn(0, count - 1)
    }
}
