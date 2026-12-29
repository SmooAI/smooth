package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.Work
import ai.smoo.smoothflow.app.flow.FlowBucket
import ai.smoo.smoothflow.app.flow.FlowClient
import ai.smoo.smoothflow.app.flow.FlowClientRules
import ai.smoo.smoothflow.app.flow.FlowConnection
import ai.smoo.smoothflow.app.flow.FlowListSection
import ai.smoo.smoothflow.app.flow.FlowSession
import ai.smoo.smoothflow.app.flow.FlowState
import ai.smoo.smoothflow.app.flow.FlowStoreState
import ai.smoo.smoothflow.app.pearls.SpaceSurface
import ai.smoo.smoothflow.app.store.FlowSettings
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.outlined.DesktopWindows
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle

/** Home: what needs you first (each answerable in place), then projects, then sessions. */
@Composable
fun SessionsScreen(graph: FlowGraph, onOpen: (HomeRoute) -> Unit, onConnect: () -> Unit) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    val settings by graph.settings.settings.collectAsStateWithLifecycle()
    var showsEnded by rememberSaveable { mutableStateOf(false) }
    val notificationsOff = showsNotificationsOff(graph)
    val boardState by graph.board.state.collectAsStateWithLifecycle()
    val board = boardState.board
    var showsEarlier by rememberSaveable { mutableStateOf(false) }
    var showsFolders by rememberSaveable { mutableStateOf(false) }
    var starts by rememberSaveable { mutableStateOf(false) }
    // Agents that have a session row below.
    val shown = remember(state.ordered) { state.ordered.filter { it.bucket != FlowBucket.DONE }.mapNotNull { it.agentSessionId }.toSet() }
    val work = remember(board, shown) { board?.work(shown).orEmpty().distinctBy { it.id } }
    val earlier = remember(board, shown) { board?.earlierAgents(shown).orEmpty() }
    val folders = remember(board, shown) { board?.folders(shown).orEmpty() }
    val asks = if (state.filter == null || state.filter == FlowBucket.NEEDS_YOU) remember(board) { board?.asks.orEmpty().distinctBy { it.who.name } } else emptyList()
    val showsProjects = state.filter == null && (board != null || boardState.problem != null)
    val sections = state.sections
    val pinned = sections.firstOrNull { it.kind == FlowListSection.Kind.NEEDS_YOU }
    val isConnected = state.connection == FlowConnection.Connected
    WhileSeen(isConnected) { if (isConnected) graph.macAgents.follow() }
    // Of an agent that uses the Mac, or would like to.
    val onMac = graph.macAgents.now?.takeIf { isConnected && (state.filter == null || state.filter == FlowBucket.NEEDS_YOU && it.question != null) }
    val needYou = (board?.asks?.size ?: 0) + state.count(FlowBucket.NEEDS_YOU) + if (graph.macAgents.now?.question != null) 1 else 0
    val working = maxOf(state.count(FlowBucket.WORKING), board?.agents?.count { it.isWorking } ?: 0)

    Column(Modifier.fillMaxSize().background(Flow.ground).safeDrawingPadding()) {
        Header(state, settings, { graph.watch() }.takeIf { graph.face.isPossible }, onConnect)
        FlowErrorBanner(state.lastError, graph.store::dismissError)
        Chips(state, needYou, graph.store::setFilter)
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth().testTag("sessions.list"),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (isConnected && (state.filter == null || (needYou > 0 && state.filter == FlowBucket.NEEDS_YOU))) {
                item("summary") { Summary(needYou, working, all = state.filter == null, tag = if (pinned != null) "sessions.group.needs-you" else "home.needsYou") }
            }
            if (onMac != null) item("onMac") { MacAgentRow(onMac, { graph.watch(atAgent = true) }.takeIf { graph.face.isPossible }) }
            if (state.filter == null && notificationsOff) item("notifications") { NotificationsOffLine(graph) }
            items(asks, key = { "ask:${it.who.name}" }) { BoardAskCard(graph, it, onOpen) }
            items(pinned?.sessions.orEmpty(), key = { "row:${it.id}" }) { SessionRow(it, state, graph.client, projectLabel(it)) { onOpen(HomeRoute.Session(it.id)) } }
            if (showsProjects) {
                item("projects") { ProjectsHeader(work.size) { onOpen(HomeRoute.Pearls) } }
                boardState.problem?.let { item("problem") { InlineError(it) } }
                if (work.isEmpty() && boardState.problem == null) {
                    item("none") {
                        FlowCard {
                            Text("No projects yet", style = Type.title, color = Flow.ink)
                            Text("Press Start and say what you want. An agent gets going.", Modifier.padding(top = 2.dp), style = Type.caption, color = Flow.muted)
                        }
                    }
                }
                items(work, key = { it.id }) {
                    when (it) {
                        is Work.OnProject -> ProjectSummaryCard(it.project, onOpen)
                        is Work.ByAgent -> AgentSummaryRow(graph, it.agent, onOpen, it.folder, it.helpers)
                        is Work.InFolder -> FolderCard(it.folder, onOpen)
                    }
                }
                if (earlier.isNotEmpty()) {
                    item("earlier") { FoldLine("Closed earlier", earlier.size, showsEarlier, "home.earlier") { showsEarlier = !showsEarlier } }
                    if (showsEarlier) items(earlier) { a -> AgentSummaryRow(graph, a, onOpen, board?.repos?.firstOrNull { it.root == a.root }?.project) }
                }
                if (folders.isNotEmpty()) {
                    item("folders") { FoldLine("All folders", folders.size, showsFolders, "home.folders") { showsFolders = !showsFolders } }
                    if (showsFolders) items(folders) { FolderCard(it, onOpen) }
                }
            }
            val rest = sections.filter { it.kind != FlowListSection.Kind.NEEDS_YOU }
            if (state.visible.isEmpty() && asks.isEmpty() && onMac?.question == null) {
                item("empty") { Empty(state, settings, { graph.store.setFilter(null) }, onConnect) }
            }
            if (showsProjects && rest.isNotEmpty()) item("sessions") { Text("Sessions", Modifier.padding(top = 4.dp).semantics { heading() }, style = Type.title, color = Flow.ink) }
            for (section in rest) {
                val ended = section.kind == FlowListSection.Kind.ENDED
                item("header:${section.id}") {
                    if (ended) FoldLine("Ended earlier", section.sessions.size, showsEnded, "sessions.ended") { showsEnded = !showsEnded } else GroupHeader(section)
                }
                if (!ended || showsEnded) items(section.sessions, key = { "row:${it.id}" }) { SessionRow(it, state, graph.client) { onOpen(HomeRoute.Session(it.id)) } }
            }
        }
        Hairline()
        Dock(isConnected, { starts = true }) { onOpen(HomeRoute.Search) }
    }
    if (starts) StartSheet(graph, null, onOpen) { starts = false }
}

@Composable
private fun ProjectsHeader(count: Int, onPearls: () -> Unit) = Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
    val canDraw = SpaceSurface.isPossible(LocalContext.current)
    Row(Modifier.weight(1f).semantics(mergeDescendants = true) { heading() }, horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        Text("Projects", style = Type.title, color = Flow.ink)
        if (count > 0) Text("$count", Modifier.clip(CircleShape).background(Flow.surfaceElevated).padding(horizontal = 7.dp, vertical = 2.dp), style = Type.caption, color = Flow.muted)
    }
    if (canDraw) QuietButton("Pearls", onPearls, Modifier.testTag("home.pearls"))
}

/** Always in reach: something new, and everything there is. */
@Composable
private fun Dock(canStart: Boolean, onStart: () -> Unit, onSearch: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        val tint = if (canStart) Color.White else Flow.faint
        Row(
            Modifier
                .testTag("home.start")
                .semantics(mergeDescendants = true) { contentDescription = "Start something new" }
                .clip(CircleShape)
                .background(if (canStart) Flow.coral else Flow.surfaceElevated)
                .clickable(enabled = canStart, role = Role.Button, onClick = onStart)
                .heightIn(min = Flow.touch)
                .padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(Icons.Default.Add, null, Modifier.size(18.dp), tint = tint)
            Text("Start", style = Type.title, color = tint)
        }
        Row(
            Modifier.weight(1f).testTag("home.search").clip(CircleShape).background(Flow.surface).border(1.dp, Flow.border, CircleShape).clickable(role = Role.Button, onClick = onSearch).heightIn(min = Flow.touch).padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(Icons.Default.Search, null, Modifier.size(18.dp), tint = Flow.muted)
            Text("Search", style = Type.callout, color = Flow.muted)
        }
    }
}

private fun projectLabel(session: FlowSession) = if (session.kind == "shell") "shell" else FlowClientRules.projectName(session)

@Composable
private fun Header(state: FlowStoreState, settings: FlowSettings, onScreen: (() -> Unit)?, onConnect: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Text("SmoothFlow", Modifier.semantics { heading() }, style = Type.pageTitle, color = Flow.ink)
        Spacer(Modifier.weight(1f))
        if (onScreen != null && state.connection == FlowConnection.Connected) {
            IconButton(onScreen, Modifier.size(Flow.touch).testTag("home.screen")) { Icon(Icons.Outlined.DesktopWindows, "See your Mac's screen", Modifier.size(20.dp), tint = Flow.muted) }
        }
        Row(
            Modifier.heightIn(min = Flow.touch).clip(CircleShape).clickable(role = Role.Button, onClick = onConnect).padding(horizontal = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StateIndicator(
                when (state.connection) {
                    FlowConnection.Connected -> Indicator.ON
                    FlowConnection.Connecting -> Indicator.QUIET
                    is FlowConnection.Offline -> Indicator.DEAD
                },
            )
            Text(
                when (state.connection) {
                    FlowConnection.Connected -> "${state.daemon?.machineLabel ?: if (settings.useMock) "mock" else "—"} · connected"
                    FlowConnection.Connecting -> "connecting…"
                    is FlowConnection.Offline -> "offline · tap to connect"
                },
                Modifier.testTag("sessions.connection"),
                style = Type.caption,
                color = Flow.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun Summary(needYou: Int, working: Int, all: Boolean, tag: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
        if (needYou > 0) {
            Row(Modifier.testTag(tag).semantics(mergeDescendants = true) { heading() }, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                StateIndicator(Indicator.ASK)
                Text(if (needYou == 1) "One needs you" else "$needYou need you", style = Type.heroTitle, color = Flow.ink)
            }
        } else {
            Text(if (working > 0) "Running smoothly" else "All quiet", style = Type.title, color = Flow.muted)
        }
        Spacer(Modifier.weight(1f))
        if (working > 0 && all) {
            Row(
                Modifier.clip(CircleShape).background(Flow.surfaceElevated).border(1.dp, Flow.border, CircleShape).padding(horizontal = 10.dp, vertical = 3.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                StateIndicator(Indicator.ON)
                Text("$working working", style = Type.caption, color = Flow.muted)
            }
        }
    }
}

@Composable
private fun Chips(state: FlowStoreState, needYou: Int, onFilter: (FlowBucket?) -> Unit) {
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FlowBucket.entries.forEach { bucket ->
            val isOn = state.filter == bucket
            val count = if (bucket == FlowBucket.NEEDS_YOU) needYou else state.count(bucket)
            val hot = bucket == FlowBucket.NEEDS_YOU && count > 0
            Row(
                Modifier
                    .testTag("sessions.filter.${bucket.wire}")
                    .semantics(mergeDescendants = true) { selected = isOn }
                    .heightIn(min = Flow.touch)
                    .padding(vertical = 8.dp)
                    .clip(CircleShape)
                    .background(if (isOn) Flow.ink else if (hot) Flow.amberWash else Flow.surfaceElevated)
                    .border(1.dp, if (isOn) Flow.ink else if (hot) Flow.amberBorder else Flow.border, CircleShape)
                    .clickable(role = Role.Button) { onFilter(if (isOn) null else bucket) }
                    .padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (hot) StateIndicator(Indicator.ASK, size = 12.dp)
                Text("${bucket.label} · $count", style = Type.label, color = if (isOn) Flow.ground else if (hot) Flow.amber else Flow.muted, maxLines = 1)
            }
        }
    }
}

/** A line that folds away what is seldom needed. */
@Composable
fun FoldLine(title: String, count: Int, isOpen: Boolean, tag: String, onToggle: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = Flow.touch).testTag(tag).clickable(role = Role.Button, onClick = onToggle).semantics { stateDescription = if (isOpen) "open" else "closed" },
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(if (isOpen) Icons.Default.KeyboardArrowDown else Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(18.dp), tint = Flow.muted)
        Text(title, style = Type.caption.copy(fontWeight = FontWeight.Medium), color = Flow.muted)
        Text("$count", style = Type.caption, color = Flow.muted)
    }
}

@Composable
private fun GroupHeader(section: FlowListSection) {
    Row(
        Modifier.fillMaxWidth().padding(top = 4.dp).testTag("sessions.group.${section.name}").semantics(mergeDescendants = true) { heading() },
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text((if (section.kind == FlowListSection.Kind.SHELLS) "Terminals" else section.name).uppercase(), Modifier.weight(1f, fill = false), style = Type.section, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text("${section.sessions.size}", style = Type.caption, color = Flow.faint)
        if (section.needsYou > 0) Text("· ${section.needsYou} need${if (section.needsYou == 1) "s" else ""} you", style = Type.caption.copy(fontWeight = FontWeight.SemiBold), color = Flow.amber)
    }
}

/** One session: the work's name first, its reference quietly beside it, and its state as a shape. */
@Composable
private fun SessionRow(session: FlowSession, state: FlowStoreState, client: FlowClient, project: String? = null, onOpen: () -> Unit) {
    val needsYou = session.bucket == FlowBucket.NEEDS_YOU || session.attention?.reason == "held"
    FlowCard(Modifier.testTag("sessions.row.${session.id}.${session.state.wire}"), if (needsYou) Tone.ATTENTION else Tone.STANDARD, onClick = onOpen) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            StateIndicator(Indicator.of(session.state, session.attention))
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(FlowClientRules.tabTitle(session, state.home), style = Type.title, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val meta = listOfNotNull(FlowClientRules.reference(session, state.home), project?.takeIf { it.isNotEmpty() }).joinToString(" · ")
                if (meta.isNotEmpty()) Text(meta, style = Type.caption, color = Flow.faint, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (session.unread && !needsYou) Box(Modifier.size(6.dp).clip(CircleShape).background(Flow.ink).semantics { contentDescription = "Unread" })
        }
        Spacer(Modifier.height(8.dp))
        if (session.state == FlowState.NEEDS_YOU && session.attention?.isPermission == true) {
            ApprovalCard(session, client, compact = true)
        } else {
            Text(subtitle(session), style = Type.callout, color = if (needsYou) Flow.amber else Flow.muted, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }
}

internal fun subtitle(session: FlowSession): String {
    val attention = session.attention
    val shell = session.kind == "shell"
    if (attention != null && !(shell && session.state == FlowState.DEAD)) {
        return when (attention.reason) {
            "usage_limit" -> "usage limit · resumes at ${attention.resumeAt?.clockLabel() ?: "?"}"
            "question" -> "question · ${attention.detail ?: "needs an answer"}"
            "crashed" -> "crashed · ${attention.detail ?: "tap to resume"}"
            "held" -> "held · ${attention.detail ?: "another process owns this session"}"
            else -> attention.detail ?: attention.reason
        }
    }
    val age = ageLabel(session.updatedAt)
    return when (session.state) {
        FlowState.DONE -> session.detail ?: "done · tap to review"
        FlowState.DEAD -> if (shell) "closed" else "exited ${session.exitCode ?: ""} · tap to resume"
        FlowState.IDLE -> session.detail ?: "idle · $age"
        FlowState.STARTING -> "starting…"
        else -> session.detail?.let { "$it · $age" } ?: "working · $age"
    }
}

@Composable
private fun Empty(state: FlowStoreState, settings: FlowSettings, onShowAll: () -> Unit, onConnect: () -> Unit) {
    val empty = EmptyBoard.of(state.connection, state.filter, state.sessions.isNotEmpty(), settings.useMock, settings.tailnetMac != null)
    FlowCard(Modifier.padding(top = 12.dp)) {
        Text(empty.title, Modifier.testTag("sessions.empty"), style = Type.title, color = Flow.ink)
        Spacer(Modifier.height(4.dp))
        Text(empty.hint, style = Type.callout, color = Flow.muted)
        val offline = state.connection as? FlowConnection.Offline
        if (offline != null) Text(offline.reason, Modifier.padding(top = 4.dp), style = Type.caption, color = Flow.faint)
        if (empty.showAll) {
            SecondaryButton("Show all", onShowAll, Modifier.padding(top = 8.dp).testTag("sessions.empty.showAll"))
        } else if (offline != null) {
            PrimaryButton("Connect to your Mac", onConnect, Modifier.padding(top = 8.dp))
        }
    }
}
