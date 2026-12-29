package ai.smoo.smoothflow.app.flow

import java.time.Instant
import java.time.OffsetDateTime
import java.util.Base64
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put

/*
 * The SmoothFlow v0 flow protocol. Every frame is one JSON object
 * `{"channel":"flow","type":"flow.…", …}`. Unknown types are ignored, never fatal.
 * Twin of the iPhone's `FlowFrames.swift`.
 */

enum class FlowState(val wire: String, val rank: Int) {
    STARTING("starting", 2),
    WORKING("working", 2),
    IDLE("idle", 3),
    NEEDS_YOU("needs_you", 0),
    LIMITED("limited", 1),
    DONE("done", 4),
    DEAD("dead", 5);

    companion object {
        fun parse(wire: String?): FlowState? = entries.firstOrNull { it.wire == wire }
    }
}

/** The sessions-list filter bucket. */
enum class FlowBucket(val label: String, val wire: String) {
    NEEDS_YOU("Needs you", "needs_you"), WORKING("Working", "working"), DONE("Done", "done"), IDLE("Idle", "idle")
}

data class FlowAttention(
    /** `permission` | `question` | `usage_limit` | `crashed` | `held` */
    val reason: String,
    val detail: String? = null,
    val resumeAt: Instant? = null,
    val requestId: String? = null,
) {
    val isPermission: Boolean get() = reason == "permission" && requestId != null
}

data class FlowSession(
    val id: String,
    val kind: String = "claude",
    val title: String,
    /** A person named it: the title stands as it is. */
    val titlePinned: Boolean = false,
    val project: String? = null,
    val worktree: String? = null,
    val branch: String? = null,
    val pearlId: String? = null,
    val agentSessionId: String? = null,
    val state: FlowState,
    val attention: FlowAttention? = null,
    val createdAt: Instant? = null,
    val updatedAt: Instant? = null,
    val endedAt: Instant? = null,
    val exitCode: Int? = null,
    val unread: Boolean = false,
    /** Free-text "what it's doing now" the engine may send; not in v0. */
    val detail: String? = null,
) {
    val bucket: FlowBucket
        get() = when (state) {
            FlowState.NEEDS_YOU, FlowState.LIMITED -> FlowBucket.NEEDS_YOU
            FlowState.WORKING, FlowState.STARTING -> FlowBucket.WORKING
            FlowState.DONE, FlowState.DEAD -> FlowBucket.DONE
            FlowState.IDLE -> FlowBucket.IDLE
        }

    val worktreeName: String? get() = worktree?.trimEnd('/')?.substringAfterLast('/')
}

/** [home] is the Mac's `$HOME` so titles abbreviate against it (th-89eb13); null from older daemons. */
data class FlowDaemonInfo(val version: String? = null, val machineLabel: String? = null, val home: String? = null)

/**
 * One row of `flow.hello.harnesses` / `flow.harnesses` (th-0f6126): a coding harness the
 * engine can launch. Pickers never invent a kind — they render exactly this list, in this
 * order (th-90c53c). Twin of iOS `FlowHarness`.
 */
data class FlowHarness(
    val name: String,
    val displayName: String = name,
    /** The session `kind` (same as `name`). */
    val kind: String = name,
    val installed: Boolean = true,
    val binaryPath: String? = null,
    /** `hooks` | `scrape` | `native` */
    val stateSource: String = "hooks",
    /** Skipped by pickers. The engine already drops hidden manifests from hello; the phone filters again. */
    val hidden: Boolean = false,
    val orderIndex: Int = 0,
    /** Why `installed` is false, when it is. */
    val reason: String? = null,
    /** `builtin` | `user` | `project` | `package` */
    val origin: String = "builtin",
    /** The doctor's verdict, once the Mac's daemon has looked (th-51bf88). */
    val health: FlowHarnessHealth? = null,
) {
    /** Startable, but the doctor found something that breaks part of a session (no hook state, a missing login, an untrusted hook). */
    val isDegraded: Boolean get() = installed && health?.verdict == "degraded"

    /** The picker text: the display name, plus why it cannot launch or needs setup (same shape as the macOS sheet). */
    val pickerLabel: String get() = when {
        !installed -> "$displayName — ${reason ?: "not installed"}"
        isDegraded -> "$displayName — needs setup"
        else -> displayName
    }

    companion object {
        /** Picker candidates: `all` in the engine's order (`order_index`, ties by wire position — sortedBy is stable), hidden ones dropped. */
        fun visible(all: List<FlowHarness>): List<FlowHarness> = all.filter { !it.hidden }.sortedBy { it.orderIndex }

        /** What a fresh composer starts: the first launchable harness, else the first listed (the engine will say why), else `claude`. */
        fun defaultKind(visible: List<FlowHarness>): String = visible.firstOrNull { it.installed }?.name ?: visible.firstOrNull()?.name ?: "claude"
    }
}

/**
 * The harness doctor's verdict on one harness, as the Mac's daemon reports it (th-51bf88 /
 * SMOODEV-3242). Twin of iOS `FlowHarnessHealth`.
 */
data class FlowHarnessHealth(
    /** `works` | `degraded` | `not_installed` */
    val verdict: String,
    /** Why it is not `works`: the first failing check. */
    val reason: String? = null,
    /** The one command that fixes [reason], to run on the Mac. */
    val fix: String? = null,
)

data class FlowScreen(val id: String, val cols: Int, val rows: Int, val text: String)

/** A Chat-tab card. `user` cards are also appended locally when this phone steers. */
data class FlowEvent(
    val id: String,
    val sessionId: String,
    val at: Instant? = null,
    /** `user` | `agent` | `tool` | `system` */
    val kind: String,
    val text: String,
)

data class FlowHandoff(
    val pearl: Pearl? = null,
    val handoff: Handoff? = null,
    val checkpoints: List<Checkpoint> = emptyList(),
    val blocks: List<String> = emptyList(),
    val pr: PullRequest? = null,
) {
    data class Pearl(val id: String? = null, val title: String? = null, val status: String? = null)
    data class Handoff(
        val worktree: String? = null,
        val branch: String? = null,
        val head: String? = null,
        val dirty: List<String> = emptyList(),
        val agentSessionId: String? = null,
        val next: String? = null,
    )
    data class Checkpoint(val at: Instant? = null, val note: String, val auto: Boolean = false)
    data class PullRequest(val number: Int? = null, val url: String? = null, val ci: String? = null)

    val dirtyPaths: List<String> get() = handoff?.dirty.orEmpty()
}

data class FlowError(val ref: Int? = null, val code: String, val message: String)

/** Everything the engine sends a client. */
sealed interface FlowInbound {
    data class Hello(val daemon: FlowDaemonInfo, val sessions: List<FlowSession>, val harnesses: List<FlowHarness> = emptyList()) : FlowInbound
    /** The picker list changed (`PUT /api/flow/harnesses/prefs` on the Mac); same shape as `flow.hello.harnesses`. */
    data class Harnesses(val harnesses: List<FlowHarness>) : FlowInbound
    data class Session(val session: FlowSession) : FlowInbound
    data class SessionRemoved(val id: String) : FlowInbound
    /** Raw PTY bytes (already base64-decoded). Only while attached; ≤16 KiB. */
    data class Output(val id: String, val seq: Long, val data: ByteArray) : FlowInbound
    data class Screen(val screen: FlowScreen) : FlowInbound
    data class Attention(val id: String, val attention: FlowAttention?) : FlowInbound
    data class Event(val event: FlowEvent) : FlowInbound
    data class Handoff(val id: String, val packet: FlowHandoff) : FlowInbound
    /** The reply to `flow.diff` (th-26f5b9) — never broadcast. [path] set = one file's page. */
    data class Diff(val id: String, val base: DiffBase, val path: String?, val diff: DiffPayload) : FlowInbound
    /** A hunk action or a review went through. */
    data class DiffResultFrame(val result: DiffResult) : FlowInbound
    /** Broadcast: the session's diff may have changed — re-request it if it's on screen. */
    data class DiffChanged(val id: String) : FlowInbound
    data class Error(val error: FlowError) : FlowInbound
    /** The answer to a `flow.board` question: [status] is `th`'s own, [data] what it said. */
    data class Board(val ref: Int, val status: Int, val data: JsonElement) : FlowInbound
}

enum class FlowDecision(val wire: String) { ALLOW("allow"), DENY("deny"), ALLOW_SESSION("allow_session") }

/** Everything a client sends the engine.  */
sealed interface FlowOutbound {
    /** "Tell me what you have": the Mac answers with its own `flow.hello`. */
    data object Hello : FlowOutbound
    data class Attach(val id: String, val cols: Int, val rows: Int) : FlowOutbound
    data class Detach(val id: String) : FlowOutbound
    data class Input(val id: String, val data: ByteArray) : FlowOutbound
    data class Resize(val id: String, val cols: Int, val rows: Int) : FlowOutbound
    data class Snapshot(val id: String) : FlowOutbound
    data class New(val kind: String, val prompt: String?, val worktree: String? = null, val project: String? = null, val pearlId: String? = null, val title: String? = null) : FlowOutbound
    data class Send(val id: String, val text: String) : FlowOutbound
    data class Approve(val id: String, val requestId: String, val decision: FlowDecision) : FlowOutbound
    data class Kill(val id: String, val resume: Boolean) : FlowOutbound
    data class MarkRead(val id: String) : FlowOutbound
    data class Handoff(val id: String) : FlowOutbound
    // th-26f5b9. Each carries a client `seq` the engine echoes as `flow.error.ref`, so a
    // `stale` / `blocked` error finds its way back to the Diff screen.
    data class Diff(val id: String, val base: DiffBase, val path: String?, val seq: Int) : FlowOutbound
    data class DiffRevert(val id: String, val base: DiffBase, val hunkId: String, val seq: Int) : FlowOutbound
    data class DiffStage(val id: String, val hunkId: String, val seq: Int) : FlowOutbound
    data class DiffUnstage(val id: String, val hunkId: String, val seq: Int) : FlowOutbound
    data class DiffReview(val id: String, val base: DiffBase, val comments: List<DiffComment>, val seq: Int) : FlowOutbound

    /** A question to the Mac about its projects, `{ask, with}`; the answer names our [seq]. */
    data class Board(val ask: String, val with: JsonElement, val seq: Int) : FlowOutbound

    val type: String
        get() = when (this) {
            Hello -> "flow.hello"
            is Attach -> "flow.attach"
            is Detach -> "flow.detach"
            is Input -> "flow.input"
            is Resize -> "flow.resize"
            is Snapshot -> "flow.snapshot"
            is New -> "flow.new"
            is Send -> "flow.send"
            is Approve -> "flow.approve"
            is Kill -> "flow.kill"
            is MarkRead -> "flow.mark_read"
            is Handoff -> "flow.handoff"
            is Diff -> "flow.diff"
            is DiffRevert -> "flow.diff.revert"
            is DiffStage -> "flow.diff.stage"
            is DiffUnstage -> "flow.diff.unstage"
            is DiffReview -> "flow.diff.review"
            is Board -> "flow.board"
        }

    fun toJson(): JsonObject = buildJsonObject {
        put("channel", "flow")
        put("type", type)
        when (val f = this@FlowOutbound) {
            Hello -> Unit
            is Attach -> { put("id", f.id); put("cols", f.cols); put("rows", f.rows) }
            is Resize -> { put("id", f.id); put("cols", f.cols); put("rows", f.rows) }
            is Detach -> put("id", f.id)
            is Snapshot -> put("id", f.id)
            is MarkRead -> put("id", f.id)
            is Handoff -> put("id", f.id)
            is Input -> { put("id", f.id); put("data_b64", Base64.getEncoder().encodeToString(f.data)) }
            is New -> {
                put("kind", f.kind)
                put("prompt", f.prompt?.let(::JsonPrimitive) ?: JsonNull)
                put("worktree", f.worktree?.let(::JsonPrimitive) ?: JsonNull)
                put("project", f.project?.let(::JsonPrimitive) ?: JsonNull)
                put("pearl_id", f.pearlId?.let(::JsonPrimitive) ?: JsonNull)
                put("title", f.title?.let(::JsonPrimitive) ?: JsonNull)
                put("argv", JsonNull)
            }
            is Send -> { put("id", f.id); put("text", f.text) }
            is Approve -> { put("id", f.id); put("request_id", f.requestId); put("decision", f.decision.wire) }
            is Kill -> { put("id", f.id); put("resume", f.resume) }
            is Diff -> { put("id", f.id); put("base", f.base.wire); put("path", f.path?.let(::JsonPrimitive) ?: JsonNull); put("seq", f.seq) }
            is DiffRevert -> { put("id", f.id); put("base", f.base.wire); put("hunk_id", f.hunkId); put("seq", f.seq) }
            // Stage / unstage are index operations: the uncommitted view only.
            is DiffStage -> { put("id", f.id); put("base", DiffBase.UNCOMMITTED.wire); put("hunk_id", f.hunkId); put("seq", f.seq) }
            is DiffUnstage -> { put("id", f.id); put("base", DiffBase.UNCOMMITTED.wire); put("hunk_id", f.hunkId); put("seq", f.seq) }
            is DiffReview -> {
                put("id", f.id)
                put("base", f.base.wire)
                put("comments", JsonArray(f.comments.map { it.toJson() }))
                put("seq", f.seq)
            }
            is Board -> { put("ask", f.ask); put("with", f.with); put("seq", f.seq) }
        }
    }
}

object FlowFrames {
    /** Phones never receive more than this per `flow.output` frame. */
    const val MAX_OUTPUT_BYTES = 16 * 1024

    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    fun parseInstant(s: String?): Instant? = s?.let { runCatching { OffsetDateTime.parse(it).toInstant() }.getOrNull() }

    /** Decode one inbound frame. Null for anything that isn't a flow frame we know. */
    fun decode(raw: String): FlowInbound? {
        val obj = runCatching { json.parseToJsonElement(raw).jsonObject }.getOrNull() ?: return null
        return decode(obj)
    }

    @Suppress("ReturnCount", "CyclomaticComplexMethod")
    fun decode(obj: JsonObject): FlowInbound? {
        val channel = obj.str("channel")
        if (channel != null && channel != "flow") return null
        return when (obj.str("type")) {
            "flow.hello" -> FlowInbound.Hello(
                daemon = obj.obj("daemon")?.let { FlowDaemonInfo(it.str("version"), it.str("machine_label"), it.str("home")?.takeIf(String::isNotEmpty)) } ?: FlowDaemonInfo(),
                sessions = (obj["sessions"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonObject)?.let(::session) },
                harnesses = harnessList(obj),
            )
            "flow.harnesses" -> FlowInbound.Harnesses(harnessList(obj))
            "flow.session" -> obj.obj("session")?.let(::session)?.let(FlowInbound::Session)
            "flow.session.removed" -> obj.str("id")?.let(FlowInbound::SessionRemoved)
            "flow.output" -> {
                val id = obj.str("id") ?: return null
                val bytes = runCatching { Base64.getDecoder().decode(obj.str("data_b64") ?: return null) }.getOrNull() ?: return null
                if (bytes.size > MAX_OUTPUT_BYTES) return null
                FlowInbound.Output(id, obj.num("seq")?.toLong() ?: 0L, bytes)
            }
            "flow.screen" -> {
                val id = obj.str("id") ?: return null
                FlowInbound.Screen(FlowScreen(id, obj.num("cols")?.toInt() ?: 0, obj.num("rows")?.toInt() ?: 0, obj.str("text") ?: ""))
            }
            "flow.attention" -> obj.str("id")?.let { FlowInbound.Attention(it, obj.obj("attention")?.let(::attention)) }
            "flow.event" -> {
                val id = obj.str("id") ?: return null
                val kind = obj.str("kind") ?: return null
                FlowInbound.Event(FlowEvent(obj.str("event_id") ?: "$id-${System.nanoTime()}", id, parseInstant(obj.str("at")), kind, obj.str("text") ?: ""))
            }
            "flow.handoff" -> obj.str("id")?.let { FlowInbound.Handoff(it, handoff(obj)) }
            "flow.diff" -> {
                val id = obj.str("id") ?: return null
                val base = DiffBase.parse(obj.str("base")) ?: return null
                FlowInbound.Diff(id, base, obj.str("path"), obj.obj("diff")?.let(DiffWire::payload) ?: return null)
            }
            "flow.diff.result" -> {
                val id = obj.str("id") ?: return null
                FlowInbound.DiffResultFrame(DiffResult(id, obj.str("action") ?: return null, obj.str("hunk_id"), obj.str("file"), obj.str("message")))
            }
            "flow.diff.changed" -> obj.str("id")?.let(FlowInbound::DiffChanged)
            "flow.board" -> {
                val ref = obj.num("ref")?.toInt() ?: return null
                FlowInbound.Board(ref, obj.num("status")?.toInt() ?: 0, obj["data"] ?: JsonNull)
            }
            "flow.error" -> {
                val code = obj.str("code") ?: return null
                FlowInbound.Error(FlowError(obj.num("ref")?.toInt(), code, obj.str("message") ?: ""))
            }
            else -> null
        }
    }

    private fun harnessList(o: JsonObject): List<FlowHarness> = (o["harnesses"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonObject)?.let(::harness) }

    // `name` is the only required key: the wire omits `hidden` when false and `reason` when installed.
    private fun harness(o: JsonObject): FlowHarness? {
        val name = o.str("name") ?: return null
        return FlowHarness(
            name = name,
            displayName = o.str("display_name") ?: name,
            kind = o.str("kind") ?: name,
            installed = o.bool("installed"),
            binaryPath = o.str("binary_path"),
            stateSource = o.str("state_source") ?: "hooks",
            hidden = o.bool("hidden"),
            orderIndex = o.num("order_index")?.toInt() ?: 0,
            reason = o.str("reason"),
            origin = o.str("origin") ?: "",
            health = (o["health"] as? JsonObject)?.let { h -> h.str("verdict")?.let { FlowHarnessHealth(it, h.str("reason"), h.str("fix")) } },
        )
    }

    private fun attention(o: JsonObject): FlowAttention? {
        val reason = o.str("reason") ?: return null
        return FlowAttention(reason, o.str("detail"), parseInstant(o.str("resume_at")), o.str("request_id"))
    }

    private fun session(o: JsonObject): FlowSession? {
        val id = o.str("id") ?: return null
        val state = FlowState.parse(o.str("state")) ?: return null
        return FlowSession(
            id = id,
            kind = o.str("kind") ?: "claude",
            title = o.str("title") ?: id,
            titlePinned = o.bool("title_pinned"),
            project = o.str("project"),
            worktree = o.str("worktree"),
            branch = o.str("branch"),
            pearlId = o.str("pearl_id"),
            agentSessionId = o.str("agent_session_id"),
            state = state,
            attention = o.obj("attention")?.let(::attention),
            createdAt = parseInstant(o.str("created_at")),
            updatedAt = parseInstant(o.str("updated_at")),
            endedAt = parseInstant(o.str("ended_at")),
            exitCode = o.num("exit_code")?.toInt(),
            unread = o.bool("unread"),
            detail = o.str("detail"),
        )
    }

    private fun strings(o: JsonObject?, key: String): List<String> =
        (o?.get(key) as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.content }

    private fun handoff(o: JsonObject): FlowHandoff = FlowHandoff(
        pearl = o.obj("pearl")?.let { FlowHandoff.Pearl(it.str("id"), it.str("title"), it.str("status")) },
        handoff = o.obj("handoff")?.let {
            FlowHandoff.Handoff(it.str("worktree"), it.str("branch"), it.str("head"), strings(it, "dirty"), it.str("agent_session_id"), it.str("next"))
        },
        checkpoints = (o["checkpoints"] as? JsonArray).orEmpty().mapNotNull { el ->
            val c = el as? JsonObject ?: return@mapNotNull null
            FlowHandoff.Checkpoint(parseInstant(c.str("at")), c.str("note") ?: return@mapNotNull null, c.bool("auto"))
        },
        blocks = strings(o, "blocks"),
        pr = o.obj("pr")?.let { FlowHandoff.PullRequest(it.num("number")?.toInt(), it.str("url"), it.str("ci")) },
    )
}

/** The links that open this app. */
object FlowDeepLink {
    fun sessionId(url: String?): String? {
        val u = url ?: return null
        val m = Regex("^smoothflow://session/([^/?#]+)").find(u) ?: return null
        return m.groupValues[1].takeIf { it.isNotEmpty() }
    }

    /** `smoothflow://pair?…` (SMOODEV-3141) — from a QR the camera app scanned, or any link. */
    fun pairingLink(url: String?): PairingLink? {
        val u = url ?: return null
        if (!PairingLink.looksLike(u)) return null
        return runCatching { PairingLink.parse(u) }.getOrNull()
    }
}
