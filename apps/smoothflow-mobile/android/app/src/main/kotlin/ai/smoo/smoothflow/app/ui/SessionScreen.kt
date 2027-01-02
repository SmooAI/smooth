package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.PhoneFiles
import ai.smoo.smoothflow.app.flow.FlowCenterTab
import ai.smoo.smoothflow.app.flow.FlowClientRules
import ai.smoo.smoothflow.app.flow.FlowEvent
import ai.smoo.smoothflow.app.flow.FlowState
import ai.smoo.smoothflow.app.flow.FlowTabGate
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardReturn
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay

private enum class SessionTab(val label: String) { CHAT("Chat"), TERMINAL("Terminal"), DIFF("Diff"), PEARL("Pearl") }

/** One session: Chat, Terminal, Diff and Pearl over a line to write in. */
@Composable
fun SessionScreen(graph: FlowGraph, sessionId: String, onBack: () -> Unit) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    val session = state.sessions[sessionId]
    val handoff = state.handoffs[sessionId]
    // Diff needs a git repository. It is disabled then, never hidden.
    val gate = session?.let { FlowTabGate.of(it, state.harnesses, handoff) } ?: FlowTabGate.NOTHING
    // What is done opens on what there is to review.
    var tab by rememberSaveable { mutableStateOf(if (session?.state == FlowState.DONE && gate.diff) SessionTab.DIFF else SessionTab.CHAT) }
    var steer by rememberSaveable { mutableStateOf("") }

    LaunchedEffect(sessionId) {
        graph.client.markRead(sessionId)
        if (handoff == null) graph.client.requestHandoff(sessionId)
    }
    // The packet can arrive and say "not a repo" while Diff is showing.
    LaunchedEffect(gate.diff) { if (!gate.diff && tab == SessionTab.DIFF) tab = SessionTab.TERMINAL }

    Column(Modifier.fillMaxSize().background(Flow.ground).safeDrawingPadding()) {
        TopBar("Sessions", onBack) {
            session?.let {
                val kind = Indicator.of(it.state, it.attention)
                Row(Modifier.padding(end = 12.dp).testTag("session.state.${it.state.wire}").semantics(mergeDescendants = true) {}, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    StateIndicator(kind)
                    Text(if (it.state == FlowState.NEEDS_YOU) "waiting" else it.state.wire, style = Type.label, color = kind.color)
                }
            }
        }
        Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(session?.let { FlowClientRules.tabTitle(it, state.home) } ?: sessionId, style = Type.heroTitle, color = Flow.ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
            val parts = listOfNotNull(
                session?.let { FlowClientRules.reference(it, state.home) },
                session?.worktreeName?.let { "../$it" },
                handoff?.handoff?.head?.take(7),
                handoff?.handoff?.dirty?.takeIf { it.isNotEmpty() }?.let { "+${it.size}" },
            )
            val path = if (parts.isEmpty()) session?.branch.orEmpty() else parts.joinToString(" · ")
            if (path.isNotEmpty()) Text(path, style = Type.mono, color = Flow.muted, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
        }
        FlowErrorBanner(state.lastError, graph.store::dismissError)
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            SessionTab.entries.forEach { t ->
                val isOn = tab == t
                val files = state.diff(sessionId, state.diffBase(sessionId))?.files?.size ?: handoff?.dirtyPaths?.size ?: 0
                Pill(
                    if (t == SessionTab.DIFF) "Diff · $files" else t.label,
                    isOn,
                    { tab = t },
                    Modifier.testTag("session.tab.${t.name.lowercase()}").semantics(mergeDescendants = true) {
                        selected = isOn
                        if (t == SessionTab.DIFF) gate.whyNot(FlowCenterTab.DIFF)?.let { stateDescription = it }
                    },
                    enabled = t != SessionTab.DIFF || gate.diff,
                )
            }
        }
        Hairline()
        Box(Modifier.weight(1f)) {
            when (tab) {
                SessionTab.CHAT -> ChatTab(graph, sessionId)
                SessionTab.TERMINAL -> TerminalTab(graph, sessionId)
                SessionTab.DIFF -> DiffTab(graph, sessionId)
                SessionTab.PEARL -> PearlTab(graph, sessionId)
            }
        }
        if (tab != SessionTab.TERMINAL) {
            Hairline()
            val files = graph.board.files("session:$sessionId")
            Composer(steer, { steer = it }, "Steer this session…", "session.steer", files.canGo(steer), files) {
                graph.client.steer(sessionId, files.message(steer))
                steer = ""
                files.clear()
            }
        }
    }
}

/** The line at the bottom to write a message in. */
@Composable
fun Composer(
    text: String,
    onText: (String) -> Unit,
    hint: String,
    tag: String,
    canSend: Boolean,
    files: PhoneFiles,
    icon: ImageVector = Icons.Default.ArrowUpward,
    label: String = "Send",
    /** Over the line: whom it goes to. */
    above: (@Composable () -> Unit)? = null,
    /** In place of sending, while there is something to stop. */
    onStop: (() -> Unit)? = null,
    stopLabel: String = "Stop",
    onSend: () -> Unit,
) {
    val send = { if (canSend) onSend() }
    Column(Modifier.fillMaxWidth().background(Flow.panelGround).padding(vertical = if (above == null) 10.dp else 6.dp)) {
        above?.invoke()
        AttachedRow(files)
        Row(Modifier.padding(horizontal = 16.dp), verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            AttachButton(files, "$tag.attach")
            FlowField(
                text, onText, hint, Modifier.weight(1f),
                keyboard = KeyboardOptions(KeyboardCapitalization.Sentences, autoCorrectEnabled = true, imeAction = ImeAction.Send),
                actions = KeyboardActions(onSend = { send() }),
                field = Modifier.testTag("$tag.field"),
            )
            if (onStop != null) SquareButton(Icons.Default.Stop, stopLabel, onStop, Modifier.testTag("$tag.stop"))
            else SquareButton(icon, label, send, Modifier.testTag("$tag.send"), enabled = canSend, main = true)
        }
    }
}

@Composable
private fun ChatTab(graph: FlowGraph, sessionId: String) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    val events = state.events(sessionId)
    val session = state.sessions[sessionId]
    val attention = session?.attention
    val list = rememberLazyListState()
    LaunchedEffect(events.size, attention) {
        val last = events.size + if (attention != null) 1 else 0
        if (last > 0) list.animateScrollToItem(last - 1)
    }
    LazyColumn(Modifier.fillMaxSize(), list, PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        items(events, key = { it.id }) { EventCard(it) }
        if (session != null && attention != null) {
            item("attention") {
                FlowCard(tone = Tone.ATTENTION) {
                    if (attention.isPermission) {
                        ApprovalCard(session, graph.client)
                    } else {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            StateIndicator(Indicator.ASK, Modifier.padding(top = 3.dp))
                            Text(if (attention.reason == "usage_limit") "Usage limit · resumes at ${attention.resumeAt?.clockLabel() ?: "?"}" else attention.detail ?: attention.reason, style = Type.callout, color = Flow.ink)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun EventCard(event: FlowEvent) {
    when (event.kind) {
        "user" -> Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            Spacer(Modifier.width(48.dp))
            val shape = RoundedCornerShape(12.dp)
            Text(event.text, Modifier.clip(shape).background(Flow.surfaceElevated).border(1.dp, Flow.border, shape).padding(horizontal = 12.dp, vertical = 10.dp), style = Type.callout, color = Flow.ink)
        }
        "tool" -> FlowCard(tone = Tone.RECESSED, padding = 12.dp) { SelectionContainer { Text(event.text, style = Type.mono, color = Flow.muted) } }
        else -> FlowCard(padding = 12.dp) {
            Text(event.kind, style = Type.section, color = Flow.muted)
            Spacer(Modifier.height(4.dp))
            MarkdownText(event.text)
        }
    }
}

private val keys = listOf("⏎" to byteArrayOf(0x0D), "^C" to byteArrayOf(0x03), "esc" to byteArrayOf(0x1B), "↑" to byteArrayOf(0x1B, 0x5B, 0x41), "↓" to byteArrayOf(0x1B, 0x5B, 0x42), "⇥" to byteArrayOf(0x09))

/** The terminal as plain text, refreshed every 2 s, when libghostty-vt can't start on this phone. */
@Composable
internal fun SnapshotTerminalTab(graph: FlowGraph, sessionId: String) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    var line by rememberSaveable { mutableStateOf("") }
    val shape = RoundedCornerShape(12.dp)
    LaunchedEffect(sessionId) {
        while (true) {
            graph.client.snapshot(sessionId)
            delay(2000)
        }
    }
    fun send() {
        graph.client.input(sessionId, "$line\r".toByteArray())
        line = ""
    }
    Column(Modifier.fillMaxSize().padding(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 16.dp).clip(shape).border(1.dp, Flow.border, shape).verticalScroll(rememberScrollState()).horizontalScroll(rememberScrollState())) {
            Text(state.screens[sessionId]?.text ?: "…", Modifier.padding(10.dp).testTag("session.terminal.screen"), style = Type.mono.copy(fontSize = 11.sp), color = Flow.ink)
        }
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            keys.forEach { (label, bytes) -> TerminalKey("session.terminal.key.$label", label, { graph.client.input(sessionId, bytes) }) { Text(label, style = Type.mono, color = it) } }
        }
        Row(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FlowField(
                line, { line = it }, "Type a line…", Modifier.weight(1f), style = Type.monoBody, singleLine = true,
                keyboard = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Send), actions = KeyboardActions(onSend = { send() }),
            )
            SquareButton(Icons.AutoMirrored.Filled.KeyboardReturn, "Send line", ::send, main = true)
        }
    }
}

/** What the session works on: its task, branch, checkpoints, and what waits for it. */
@Composable
private fun PearlTab(graph: FlowGraph, sessionId: String) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    val packet = state.handoffs[sessionId]
    val session = state.sessions[sessionId]
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        FlowCard {
            Text(packet?.pearl?.title ?: session?.let { FlowClientRules.tabTitle(it, state.home) } ?: "No task linked", style = Type.title, color = Flow.ink)
            Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(packet?.pearl?.id ?: session?.pearlId ?: "No pearl", style = Type.mono, color = Flow.muted)
                packet?.pearl?.status?.let { Text(it.replace('_', ' '), Modifier.clip(CircleShape).background(Flow.surfaceElevated).padding(horizontal = 8.dp, vertical = 2.dp), style = Type.caption, color = Flow.muted) }
            }
        }
        packet?.handoff?.let { h ->
            FlowCard {
                SectionHeader("Branch")
                h.branch?.let { Text(it, Modifier.padding(top = 4.dp), style = Type.monoBody, color = Flow.ink) }
                h.head?.let { Text("head ${it.take(7)}", Modifier.padding(top = 4.dp), style = Type.mono, color = Flow.muted) }
                h.next?.let {
                    Hairline(Modifier.padding(vertical = 8.dp))
                    Text("Next: $it", style = Type.callout, color = Flow.ink)
                }
            }
        }
        packet?.checkpoints?.takeIf { it.isNotEmpty() }?.let { checkpoints ->
            FlowCard {
                SectionHeader("Checkpoints")
                checkpoints.forEach {
                    Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(it.at?.clockLabel().orEmpty(), Modifier.alignByBaseline(), style = Type.mono, color = Flow.faint)
                        Text(it.note, Modifier.alignByBaseline(), style = Type.callout, color = Flow.ink)
                    }
                }
            }
        }
        packet?.blocks?.takeIf { it.isNotEmpty() }?.let {
            FlowCard {
                SectionHeader("Blocks")
                Text(it.joinToString(" · "), Modifier.padding(top = 4.dp), style = Type.monoBody, color = Flow.ink)
            }
        }
        if (packet == null) Busy("Loading…")
        if (session?.state == FlowState.DEAD || session?.state == FlowState.DONE) {
            SecondaryButton("Resume session", { graph.client.kill(sessionId, resume = true) }, Modifier.fillMaxWidth())
        }
    }
}
