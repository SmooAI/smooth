package ai.smoo.smoothflow.app.flow

import java.time.Instant
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/** How the phone is reaching the engine. */
sealed interface FlowConnection {
    data object Connecting : FlowConnection
    data object Connected : FlowConnection
    data class Offline(val reason: String) : FlowConnection
}

/**
 * The phone's view of the engine — an immutable snapshot reduced from
 * `FlowInbound` frames. The engine is the only state holder; this caches what it
 * last said plus the local facts (cards this phone added). Pure, so it's JVM-testable.
 */
data class FlowStoreState(
    val sessions: Map<String, FlowSession> = emptyMap(),
    val screens: Map<String, FlowScreen> = emptyMap(),
    val events: Map<String, List<FlowEvent>> = emptyMap(),
    val handoffs: Map<String, FlowHandoff> = emptyMap(),
    val daemon: FlowDaemonInfo? = null,
    /** The harnesses the composer offers (th-90c53c): the engine's order, hidden ones dropped. From hello, replaced by `flow.harnesses`. */
    val harnesses: List<FlowHarness> = emptyList(),
    val connection: FlowConnection = FlowConnection.Connecting,
    val lastError: String? = null,
    val filter: FlowBucket? = null,
    // Diff (th-26f5b9, Client Spec §14)
    /** Session id → base → the last `flow.diff` listing, with any one-file pages folded in. */
    val diffs: Map<String, Map<DiffBase, DiffPayload>> = emptyMap(),
    /** The base the user picked per session (the spec: remembered per session). */
    val diffBases: Map<String, DiffBase> = emptyMap(),
    /** `session|base|path` of one-file pages asked for and not yet answered. */
    val diffPagesLoading: Set<String> = emptySet(),
    /** Pending review comments per session. */
    val diffComments: Map<String, List<DiffComment>> = emptyMap(),
    /** Viewed marks per session, by [DiffRules.viewedKey] — in memory, as the spec allows. */
    val diffViewed: Map<String, Set<String>> = emptyMap(),
    /** The last action's outcome per session (a `stale` / `blocked` message verbatim). */
    val diffNotices: Map<String, DiffNotice> = emptyMap(),
) {
    /** Sessions in list order: what needs a human first, then by freshness. */
    val ordered: List<FlowSession>
        get() = sessions.values.sortedWith(compareBy<FlowSession> { it.state.rank }.thenByDescending { it.updatedAt ?: Instant.EPOCH })

    val visible: List<FlowSession> get() = filter?.let { f -> ordered.filter { it.bucket == f } } ?: ordered

    /**
     * The list as the phone draws it (Client Spec §4, th-741245): a pinned "Needs you" section,
     * then the rest grouped by project, shells last. Built from [visible], so a filter narrows
     * rows and empty groups vanish. Without one, sessions that ended over a day ago get a section
     * of their own.
     */
    val sections: List<FlowListSection> get() = FlowListSection.build(visible, if (filter == null) Instant.now().minusSeconds(86_400) else null)

    fun count(bucket: FlowBucket): Int = sessions.values.count { it.bucket == bucket }

    /** The app badge: sessions blocked on a human (permission, question, usage limit). */
    val needsYouCount: Int get() = count(FlowBucket.NEEDS_YOU)

    fun events(id: String): List<FlowEvent> = events[id].orEmpty()

    /** The home titles abbreviate against: the daemon's, when it said (th-89eb13). */
    val home: String get() = daemon?.home ?: FlowClientRules.REMOTE_HOME

    /** What a fresh composer starts: the first installed harness. */
    val defaultKind: String get() = FlowHarness.defaultKind(harnesses)

    @Suppress("CyclomaticComplexMethod")
    fun apply(inbound: FlowInbound): FlowStoreState = when (inbound) {
        // hello is the full truth — a session the engine no longer lists is gone.
        is FlowInbound.Hello -> copy(
            daemon = inbound.daemon,
            sessions = inbound.sessions.associateBy { it.id },
            harnesses = FlowHarness.visible(inbound.harnesses),
            connection = FlowConnection.Connected,
            lastError = null,
        )
        is FlowInbound.Harnesses -> copy(harnesses = FlowHarness.visible(inbound.harnesses))
        is FlowInbound.Session -> copy(sessions = sessions + (inbound.session.id to inbound.session))
        is FlowInbound.SessionRemoved -> copy(
            sessions = sessions - inbound.id,
            screens = screens - inbound.id,
            events = events - inbound.id,
            handoffs = handoffs - inbound.id,
            diffs = diffs - inbound.id,
            diffComments = diffComments - inbound.id,
            diffNotices = diffNotices - inbound.id,
        )
        is FlowInbound.Attention -> sessions[inbound.id]?.let { copy(sessions = sessions + (it.id to it.copy(attention = inbound.attention))) } ?: this
        is FlowInbound.Screen -> copy(screens = screens + (inbound.screen.id to inbound.screen))
        // Phones render `flow.screen` snapshots; live deltas are decoded (and size-checked) but not rendered in v0.
        is FlowInbound.Output -> this
        // Deduped by id: the engine (and the mock) replays a session's events on every socket
        // (re)connect, and the session screen keys its list by event id.
        is FlowInbound.Event -> {
            val list = events(inbound.event.sessionId)
            if (list.any { it.id == inbound.event.id }) this else copy(events = events + (inbound.event.sessionId to (list + inbound.event)))
        }
        is FlowInbound.Handoff -> copy(handoffs = handoffs + (inbound.id to inbound.packet))
        is FlowInbound.Diff -> {
            val id = inbound.id
            if (inbound.base != diffBase(id)) {
                // A reply for a base the user has moved off is dropped (replies carry no seq;
                // they are matched by id, base and path).
                inbound.path?.let { copy(diffPagesLoading = diffPagesLoading - pageKey(id, inbound.base, it)) } ?: this
            } else if (inbound.path != null) {
                // A page with nothing to fold into (the listing was replaced meanwhile) is dropped;
                // the screen asks again for whatever is still stubbed.
                val listing = diff(id, inbound.base)
                copy(
                    diffPagesLoading = diffPagesLoading - pageKey(id, inbound.base, inbound.path),
                    diffs = if (listing == null) diffs else diffs + (id to (diffs[id].orEmpty() + (inbound.base to listing.merging(inbound.diff)))),
                )
            } else {
                val prefix = "$id|${inbound.base.wire}|"
                copy(diffs = diffs + (id to (diffs[id].orEmpty() + (inbound.base to inbound.diff))), diffPagesLoading = diffPagesLoading.filterNot { it.startsWith(prefix) }.toSet())
            }
        }
        is FlowInbound.DiffResultFrame -> {
            val r = inbound.result
            val where = r.file ?: "the file"
            when (r.action) {
                "review" -> copy(diffComments = diffComments - r.id, diffNotices = diffNotices + (r.id to DiffNotice("Review sent to the agent.", false)))
                "revert" -> copy(diffNotices = diffNotices + (r.id to DiffNotice("Reverted a hunk in $where.", false)))
                "stage" -> copy(diffNotices = diffNotices + (r.id to DiffNotice("Staged a hunk in $where.", false)))
                "unstage" -> copy(diffNotices = diffNotices + (r.id to DiffNotice("Unstaged a hunk in $where.", false)))
                else -> this
            }
        }
        // Not state: `FlowClient` re-requests the diff of a session whose Diff tab is open.
        is FlowInbound.DiffChanged -> this
        // An answer goes to whoever asked; [FlowClient] hands it over.
        is FlowInbound.Board -> this
        is FlowInbound.Error -> copy(lastError = "${inbound.error.code}: ${inbound.error.message}")
    }

    // ── Diff ──

    fun diff(id: String, base: DiffBase): DiffPayload? = diffs[id]?.get(base)

    /** The base the Diff tab shows: the user's pick, else the spec's default for the session's kind. */
    fun diffBase(id: String): DiffBase = diffBases[id] ?: DiffRules.defaultBase(sessions[id]?.kind ?: "claude")

    fun isPageLoading(id: String, base: DiffBase, path: String): Boolean = pageKey(id, base, path) in diffPagesLoading

    fun comments(id: String): List<DiffComment> = diffComments[id].orEmpty()

    fun isViewed(id: String, f: DiffFile): Boolean = diffViewed[id]?.contains(DiffRules.viewedKey(f)) == true

    fun withDiffBase(id: String, base: DiffBase): FlowStoreState = copy(diffBases = diffBases + (id to base))

    /** Forget every base but [keep] (stale after `flow.diff.changed`); null forgets them all. */
    fun droppingDiffs(id: String, keep: DiffBase?): FlowStoreState =
        copy(diffs = diffs + (id to diffs[id].orEmpty().filterKeys { it == keep }))

    fun withComment(id: String, c: DiffComment): FlowStoreState = copy(diffComments = diffComments + (id to (comments(id) + c)))

    fun withoutComment(id: String, commentId: String): FlowStoreState = copy(diffComments = diffComments + (id to comments(id).filterNot { it.id == commentId }))

    fun togglingViewed(id: String, f: DiffFile): FlowStoreState {
        val key = DiffRules.viewedKey(f)
        val set = diffViewed[id].orEmpty()
        return copy(diffViewed = diffViewed + (id to if (key in set) set - key else set + key))
    }

    fun withDiffNotice(id: String, notice: DiffNotice?): FlowStoreState =
        copy(diffNotices = if (notice == null) diffNotices - id else diffNotices + (id to notice))

    companion object {
        fun pageKey(id: String, base: DiffBase, path: String): String = "$id|${base.wire}|$path"
    }

    /** A steer this phone sent — shown immediately as a user card. */
    fun appendLocalSteer(sessionId: String, text: String): FlowStoreState =
        copy(events = events + (sessionId to (events(sessionId) + FlowEvent("local-${System.nanoTime()}", sessionId, Instant.now(), "user", text))))

    /** Optimistic: an answered approval leaves the card at once; the engine's `flow.session` confirms. */
    fun clearAttention(sessionId: String): FlowStoreState {
        val s = sessions[sessionId] ?: return this
        return copy(sessions = sessions + (sessionId to s.copy(attention = null, state = if (s.state == FlowState.NEEDS_YOU) FlowState.WORKING else s.state)))
    }
}

/**
 * One section of the sessions list (Client Spec §4). Every session that needs you is in one section
 * at the top, across projects, and not again in its project; a project's header still counts them.
 */
data class FlowListSection(
    val kind: Kind,
    /** The header's name and the `sessions.group.<name>` tag: `needs-you`, the project's folder name, or `shells`. */
    val name: String,
    val sessions: List<FlowSession>,
    /** Needs-you sessions this header reports: the pinned section's own rows; for a project (or shells), its sessions shown in the pinned section. */
    val needsYou: Int,
) {
    enum class Kind { NEEDS_YOU, PROJECT, SHELLS, ENDED }

    /** Stable and unique even for a project folder literally named `shells`. */
    val id: String get() = "${kind.name}:$name"

    companion object {
        const val NEEDS_YOU_NAME = "needs-you"
        /** Sessions that ended a while ago, folded away at the end. */
        const val ENDED_NAME = "ended"
        const val NO_PROJECT_NAME = "no project"

        /** Sections from the list in display order ([FlowStoreState.visible]). */
        fun build(all: List<FlowSession>, endedBefore: Instant? = null): List<FlowListSection> {
            val (ended, visible) = all.partition { s ->
                val at = s.endedAt ?: s.updatedAt
                endedBefore != null && s.bucket == FlowBucket.DONE && at != null && at < endedBefore
            }
            val (pinned, rest) = visible.partition { it.bucket == FlowBucket.NEEDS_YOU }
            val out = mutableListOf<FlowListSection>()
            if (pinned.isNotEmpty()) out += FlowListSection(Kind.NEEDS_YOU, NEEDS_YOU_NAME, pinned, pinned.size)
            // `grouped` never puts a shell in a project group, so an all-shell group is "shells".
            fun isShells(g: FlowFleetGroup) = g.sessions.all { it.kind == "shell" }
            // The most recent project first, to ten minutes: two busy ones would keep trading places.
            fun recent(g: FlowFleetGroup) = (g.sessions.mapNotNull { it.updatedAt }.maxOrNull()?.epochSecond ?: 0) / 600
            for (group in FlowClientRules.grouped(rest).sortedWith(compareBy(::isShells).thenByDescending(::recent))) {
                val shells = isShells(group)
                val waiting = pinned.count { s -> if (shells) s.kind == "shell" else s.kind != "shell" && FlowClientRules.projectName(s) == group.project }
                out += FlowListSection(
                    kind = if (shells) Kind.SHELLS else Kind.PROJECT,
                    name = if (shells) "shells" else group.project.ifEmpty { NO_PROJECT_NAME },
                    sessions = group.sessions,
                    needsYou = waiting,
                )
            }
            if (ended.isNotEmpty()) out += FlowListSection(Kind.ENDED, ENDED_NAME, ended, 0)
            return out
        }
    }
}

/** The live copy of [FlowStoreState] the UI observes. */
class FlowStore {
    private val _state = MutableStateFlow(FlowStoreState())
    val state: StateFlow<FlowStoreState> = _state.asStateFlow()

    val value: FlowStoreState get() = _state.value

    fun apply(inbound: FlowInbound) = _state.update { it.apply(inbound) }
    fun appendLocalSteer(sessionId: String, text: String) = _state.update { it.appendLocalSteer(sessionId, text) }
    fun clearAttention(sessionId: String) = _state.update { it.clearAttention(sessionId) }
    fun setConnection(connection: FlowConnection) = _state.update { it.copy(connection = connection) }
    fun setFilter(filter: FlowBucket?) = _state.update { it.copy(filter = filter) }
    fun dismissError() = _state.update { it.copy(lastError = null) }
    // The engine's diffs go with the connection; the user's own work (comments, picks, viewed
    // marks) stays, so a reconnect doesn't throw a review away.
    fun reset() = _state.update { FlowStoreState(filter = it.filter, diffBases = it.diffBases, diffComments = it.diffComments, diffViewed = it.diffViewed) }

    // Diff (th-26f5b9)
    fun setDiffBase(id: String, base: DiffBase) = _state.update { it.withDiffBase(id, base) }
    fun dropDiffs(id: String, keep: DiffBase?) = _state.update { it.droppingDiffs(id, keep) }
    fun addComment(id: String, c: DiffComment) = _state.update { it.withComment(id, c) }
    fun removeComment(id: String, commentId: String) = _state.update { it.withoutComment(id, commentId) }
    fun toggleViewed(id: String, f: DiffFile) = _state.update { it.togglingViewed(id, f) }
    fun setDiffNotice(id: String, notice: DiffNotice?) = _state.update { it.withDiffNotice(id, notice) }
    fun endPage(id: String, base: DiffBase, path: String) = _state.update { it.copy(diffPagesLoading = it.diffPagesLoading - FlowStoreState.pageKey(id, base, path)) }

    /** The socket dropped: no page reply is coming, so none may stay "loading". */
    fun endAllPages() = _state.update { it.copy(diffPagesLoading = emptySet()) }

    /** True when the page was not already in flight — the caller sends one request, not one per recomposition. */
    fun beginPage(id: String, base: DiffBase, path: String): Boolean {
        val key = FlowStoreState.pageKey(id, base, path)
        var began = false
        _state.update { s ->
            began = key !in s.diffPagesLoading
            if (began) s.copy(diffPagesLoading = s.diffPagesLoading + key) else s
        }
        return began
    }
}
