package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.Agent
import ai.smoo.smoothflow.app.board.Outcome
import ai.smoo.smoothflow.app.board.Project
import ai.smoo.smoothflow.app.board.Story
import ai.smoo.smoothflow.app.board.StoryKey
import ai.smoo.smoothflow.app.board.WorkName
import ai.smoo.smoothflow.app.board.harnessTitle
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

/**
 * One project: who is on it, Chat, Tasks, Docs and Changes, and a line to write in, which starts an
 * agent when nobody is on it. [loose] is set for a pearl the board may not list.
 */
@Composable
fun ProjectScreen(graph: FlowGraph, root: String, id: String, loose: HomeRoute.OfPearl?, onOpen: (HomeRoute) -> Unit, onBack: () -> Unit) {
    val state by graph.board.state.collectAsStateWithLifecycle()
    val board = state.board
    val project = board?.projects?.firstOrNull { it.root == root && it.card.id == id }
    val key = StoryKey(root, id)
    val story = state.stories[key]
    val crew = project?.crew.orEmpty()
    val asking = board?.let { b -> crew.filter { it.needsYou }.map(b::job) }.orEmpty()
    val title = project?.title ?: loose?.let { WorkName.of(it.title) } ?: id

    // A tab with nothing in it is only a way to be disappointed.
    val taskCount = story?.tasks?.size ?: project?.card?.total ?: 0
    val fileCount = story?.changes?.sumOf { it.files.size } ?: 0
    val tabs = buildList {
        add(PageTab("chat", "Messages"))
        if (taskCount > 0) add(PageTab("tasks", "Tasks · $taskCount"))
        if (story?.docs?.isNotEmpty() == true) add(PageTab("docs", "Docs · ${story.docs.size}"))
        if (story?.changes?.isNotEmpty() == true) add(PageTab("changes", if (fileCount > 0) "Changes · $fileCount" else "Changes"))
    }
    var picked by rememberSaveable { mutableStateOf("chat") }
    val tab = if (tabs.any { it.id == picked }) picked else "chat"
    var doc by rememberSaveable { mutableStateOf<String?>(null) }
    var refusal by remember { mutableStateOf<String?>(null) }
    var renames by rememberSaveable { mutableStateOf(false) }
    val list = rememberLazyListState()

    WhileSeen(key) { graph.board.follow(key) }
    ScrollToEnd(list, story?.lines?.size ?: 0, tab == "chat")

    Column(Modifier.fillMaxSize().background(Flow.ground).safeDrawingPadding()) {
        TopBar(if (list.isPastHeading()) title else "", onBack) {
            if (project != null) {
                var open by remember { mutableStateOf(false) }
                Box {
                    IconButton({ open = true }, Modifier.testTag("project.options")) { Icon(Icons.Default.MoreVert, "Project options", tint = Flow.muted) }
                    DropdownMenu(open, { open = false }, containerColor = Flow.surfaceElevated) {
                        DropdownMenuItem({ Text("Rename project", style = Type.callout, color = Flow.ink) }, { open = false; renames = true }, Modifier.testTag("project.rename"))
                    }
                }
            }
        }
        LazyColumn(Modifier.weight(1f).fillMaxWidth().testTag("project.page"), list, PaddingValues(bottom = 4.dp)) {
            item("header") { Header(project, loose, title) { onOpen(HomeRoute.OfFolder(root)) } }
            if (crew.isNotEmpty()) item("crew") { CrewStrip(project!!, onOpen) }
            refusal?.let { item("refusal") { InlineError(it, Modifier.onPage()) { refusal = null } } }
            item("tabs") {
                if (tabs.size > 1) TabRow("project.tab", tabs, tab) { picked = it }
                Hairline(Modifier.padding(bottom = 16.dp))
            }
            when (tab) {
                "chat" -> {
                    if (!story?.about.isNullOrEmpty()) item("about") { FlowCard(Modifier.onPage(), Tone.RECESSED, 12.dp) { MarkdownText(story!!.about) } }
                    when {
                        story == null -> item("busy") { Busy("Reading…", Modifier.onPage()) }
                        story.lines.isNotEmpty() -> storyLines(story.lines)
                        asking.isEmpty() -> item("empty") { Note("No messages yet.", Modifier.onPage()) }
                    }
                    items(asking, key = { "ask:${it.who.name}" }) { Box(Modifier.onPage()) { BoardAskCard(graph, it, onOpen) } }
                }
                "tasks" -> if (story == null) item("busy") { Busy("Reading…", Modifier.onPage()) } else items(story.tasks) { TaskCard(it, Modifier.onPage()) }
                "docs" -> {
                    val docs = story!!.docs
                    val shown = docs.firstOrNull { it.name == doc } ?: docs.first()
                    if (docs.size > 1) {
                        item("names") {
                            Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                docs.forEach { d -> ChoiceChip(d.name, d === shown, { doc = d.name }) }
                            }
                        }
                    }
                    item("doc") { DocCard(shown, Modifier.onPage()) }
                }
                "changes" -> items(story!!.changes) { ChangeCard(it, Modifier.onPage()) }
            }
        }
        // Nothing starts on what is finished.
        if (project != null || loose?.isFinished != true) {
            Hairline()
            ProjectComposer(graph, key, crew, canStart = project != null || loose != null, hint = if (loose == null) "Say what to start on this project…" else "Anything it should know? Or just: go") { refusal = it }
        }
    }
    if (renames && project != null) {
        Rename(project.title, { renames = false }) { name ->
            graph.doing.launch { (graph.board.rename(project, name) as? Outcome.Failed)?.let { refusal = it.text } }
        }
    }
}

@Composable
private fun Header(project: Project?, loose: HomeRoute.OfPearl?, title: String, onFolder: () -> Unit) {
    Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 4.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (project != null) StateIndicator(Indicator.of(project))
            Text(title, Modifier.testTag("project.title").semantics { heading() }, style = Type.heroTitle, color = Flow.ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        val meta = when {
            project != null -> listOfNotNull(project.card.references, project.card.tasksDone, project.lead?.let { "led by $it" }).joinToString(" · ")
            loose != null -> "${loose.id} · ${if (loose.isFinished) "finished" else "nobody is on it"}"
            else -> null
        }
        if (meta != null) Text(meta, Modifier.padding(top = 2.dp), style = Type.caption, color = Flow.muted, maxLines = 2, overflow = TextOverflow.Ellipsis)
        if (project != null) {
            Row(
                Modifier.testTag("project.folder").clickable(role = Role.Button, onClick = onFolder).semantics(mergeDescendants = true) { contentDescription = "Open the folder ${project.repo}" }.heightIn(min = Flow.touch).padding(end = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Outlined.Folder, null, Modifier.size(18.dp), tint = Flow.ink)
                Text(project.repo, style = Type.label, color = Flow.ink)
            }
        } else {
            Spacer(Modifier.height(8.dp))
        }
    }
}

@Composable
private fun CrewStrip(project: Project, onOpen: (HomeRoute) -> Unit) {
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        project.crew.forEach { a ->
            Row(
                Modifier
                    .testTag("project.crew.${a.name}")
                    .heightIn(min = Flow.touch)
                    .padding(vertical = 4.dp)
                    .clip(CircleShape)
                    .background(if (a.needsYou) Flow.amberWash else Flow.surface)
                    .border(1.dp, if (a.needsYou) Flow.amberBorder else Flow.border, CircleShape)
                    .clickable(role = Role.Button) { onOpen(HomeRoute.OfAgent(a.name)) }
                    .padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                StateIndicator(Indicator.of(a), size = 12.dp)
                Text(a.name, style = Type.label, color = Flow.ink)
                Text(role(a, project.lead), style = Type.caption, color = if (a.needsYou) Flow.amber else Flow.muted)
            }
        }
    }
}

private fun role(a: Agent, lead: String?) = if (a.needsYou) "asks you" else if (a.name == lead) "leads" else a.modelName ?: a.harnessName

@Composable
private fun ChangeCard(change: Story.Change, modifier: Modifier) {
    FlowCard(modifier) {
        Text(change.branch, style = Type.mono.copy(fontWeight = FontWeight.SemiBold), color = Flow.ink)
        Hairline(Modifier.padding(vertical = 8.dp))
        change.files.forEach { f ->
            Row(Modifier.padding(vertical = 2.dp).semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(f.path, Modifier.weight(1f), style = Type.mono, color = Flow.ink, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                Text("+${f.added}", style = Type.mono, color = Flow.added)
                Text("−${f.removed}", style = Type.mono, color = Flow.danger)
            }
        }
    }
}

@Composable
private fun ProjectComposer(graph: FlowGraph, key: StoryKey, crew: List<Agent>, canStart: Boolean, hint: String, onRefusal: (String?) -> Unit) {
    val state by graph.board.state.collectAsStateWithLifecycle()
    val harnesses = state.board?.harnesses.orEmpty()
    var to by rememberSaveable { mutableStateOf<String?>(null) }
    var on by rememberSaveable { mutableStateOf<String?>(null) }
    val target = crew.firstOrNull { it.name == to } ?: crew.firstOrNull { it.needsYou } ?: crew.firstOrNull()
    val harness = on?.takeIf { it in harnesses } ?: harnesses.firstOrNull()
    var sending by remember { mutableStateOf(false) }
    val haptics = LocalHapticFeedback.current
    val draftKey = "project:${key.id}"
    val text = graph.board.drafts[draftKey].orEmpty()
    val files = graph.board.files(draftKey)
    fun go() {
        if (sending || !files.canGo(text)) return
        sending = true
        onRefusal(null)
        if (target?.needsYou == true) haptics.answered()
        graph.doing.launch {
            val said = files.message(text)
            when (val result = if (target != null) graph.board.send(said, target) else graph.board.start(key, said, harness)) {
                is Outcome.Done -> {
                    graph.board.drafts.remove(draftKey)
                    files.clear()
                    graph.board.read(key)
                }
                is Outcome.Failed -> onRefusal(result.text)
            }
            sending = false
        }
    }
    Composer(
        text, { graph.board.drafts[draftKey] = it }, if (target != null) "Message ${target.name}…" else hint, "project.composer",
        canSend = files.canGo(text) && !sending && (target != null || canStart),
        files = files,
        icon = if (crew.isEmpty()) Icons.Default.PlayArrow else Icons.Default.ArrowUpward,
        label = if (crew.isEmpty()) "Start agent" else "Send message",
        above = {
            if (crew.size > 1) Choices("To", crew.map { it.name to it.name }, target?.name) { to = it }
            else if (crew.isEmpty() && harnesses.isNotEmpty()) Choices("Start on", harnesses.map { it to harnessTitle(it) }, harness) { on = it }
        },
        onSend = ::go,
    )
}

@Composable
private fun Choices(label: String, all: List<Pair<String, String>>, selected: String?, onPick: (String) -> Unit) {
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(label, style = Type.caption, color = Flow.muted)
        all.forEach { (id, name) -> ChoiceChip(name, id == selected, { onPick(id) }, Modifier.testTag("project.composer.to.$id")) }
    }
}

@Composable
private fun Rename(old: String, onClose: () -> Unit, onSave: (String) -> Unit) {
    var name by rememberSaveable { mutableStateOf(old) }
    AlertDialog(
        onDismissRequest = onClose,
        containerColor = Flow.surface,
        title = { Text("Rename project", style = Type.heroTitle, color = Flow.ink) },
        text = { FlowField(name, { name = it }, "Project name", singleLine = true, field = Modifier.testTag("project.rename.field")) },
        confirmButton = { QuietButton("Save", { onSave(name.trim()); onClose() }, Modifier.testTag("project.rename.save"), Flow.ink, enabled = name.isNotBlank()) },
        dismissButton = { QuietButton("Cancel", onClose) },
    )
}
