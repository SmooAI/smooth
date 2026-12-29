package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.Agent
import ai.smoo.smoothflow.app.board.Folder
import ai.smoo.smoothflow.app.board.Job
import ai.smoo.smoothflow.app.board.Outcome
import ai.smoo.smoothflow.app.board.Project
import ai.smoo.smoothflow.app.board.Story
import ai.smoo.smoothflow.app.board.WorkName
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.RadioButtonUnchecked
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.launch

/** Goes on for as long as this is on screen and the app in front. */
@Composable
fun WhileSeen(vararg keys: Any?, work: suspend () -> Unit) {
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(owner, *keys) { owner.repeatOnLifecycle(Lifecycle.State.STARTED) { work() } }
}

/** An agent's question on Home, or on a project's or agent's page, answerable in place. */
@Composable
fun BoardAskCard(graph: FlowGraph, job: Job, onOpen: ((HomeRoute) -> Unit)?) {
    val name = job.who.name
    val key = "ask:$name"
    val text = graph.board.drafts[key].orEmpty()
    var sending by remember(name) { mutableStateOf(false) }
    var refusal by remember(name) { mutableStateOf<String?>(null) }
    val haptics = LocalHapticFeedback.current
    fun send() {
        if (text.isBlank() || sending) return
        sending = true
        refusal = null
        haptics.answered()
        graph.doing.launch {
            when (val result = graph.board.send(text.trim(), job.who)) {
                is Outcome.Done -> graph.board.drafts.remove(key)
                is Outcome.Failed -> refusal = result.text
            }
            sending = false
        }
    }
    FlowCard(Modifier.testTag("board.ask.$name"), Tone.ATTENTION) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            StateIndicator(Indicator.ASK)
            Text(listOfNotNull(job.project?.let { WorkName.of(it.title) }, "$name asks").joinToString(" · "), Modifier.weight(1f), style = Type.label, color = Flow.amber)
            Text(job.who.ago, style = Type.caption, color = Flow.muted)
        }
        Text(job.who.question ?: "Waiting for your answer", Modifier.padding(vertical = 12.dp), style = Type.title, color = Flow.ink)
        FlowField(
            text, { graph.board.drafts[key] = it }, "Your answer",
            keyboard = KeyboardOptions(KeyboardCapitalization.Sentences, autoCorrectEnabled = true, imeAction = ImeAction.Send),
            actions = KeyboardActions(onSend = { send() }),
            field = Modifier.testTag("board.ask.field.$name"),
        )
        refusal?.let { InlineError(it, Modifier.padding(top = 12.dp)) { refusal = null } }
        Row(Modifier.padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PrimaryButton(if (sending) "Sending…" else "Answer", ::send, Modifier.testTag("board.ask.send.$name"), enabled = text.isNotBlank() && !sending)
            if (onOpen != null) SecondaryButton("Open $name", { onOpen(HomeRoute.OfAgent(name)) }, Modifier.testTag("board.ask.open.$name"))
        }
    }
}

/** A folder: its name, when it was last worked in, and what is going on. */
@Composable
fun FolderCard(folder: Folder, onOpen: (HomeRoute) -> Unit) {
    FlowCard(Modifier.testTag("home.folder.${folder.name}"), if (folder.needsYou) Tone.ATTENTION else Tone.STANDARD, 12.dp, { onOpen(HomeRoute.OfFolder(folder.root)) }) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            StateIndicator(Indicator.of(folder))
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(folder.name, style = Type.title, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                folder.doing()?.let { Text(it, style = Type.caption, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            }
            Text(folder.lastActive(), style = Type.caption, color = Flow.faint)
            Chevron()
        }
    }
}

@Composable
fun Chevron() = Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(18.dp), tint = Flow.faint)

/** Where something is worked on. */
@Composable
fun FolderTag(name: String, modifier: Modifier = Modifier) =
    Text(name, modifier.clip(CircleShape).background(Flow.surfaceElevated).padding(horizontal = 8.dp, vertical = 3.dp), style = Type.caption, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)

@Composable
fun ProjectSummaryCard(project: Project, onOpen: (HomeRoute) -> Unit) {
    val card = project.card
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier
            .testTag("home.project.${card.id}")
            .fillMaxWidth()
            .clip(shape)
            .background(Flow.surface)
            .border(1.dp, if (project.needsYou) Flow.amberBorder else Flow.border, shape)
            .clickable { onOpen(HomeRoute.OfProject(project.root, card.id)) }
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            StateIndicator(Indicator.of(project))
            Text(project.title, Modifier.weight(1f), style = Type.title, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            FolderTag(project.repo, Modifier.widthIn(max = 160.dp))
        }
        if (card.total > 0) {
            Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
                Text(card.tasksDone, style = Type.caption, color = Flow.muted)
                Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(Flow.surfaceElevated)) {
                    val part = (card.done.toFloat() / card.total).coerceIn(0f, 1f)
                    if (part > 0) Box(Modifier.fillMaxHeight().fillMaxWidth(part).widthIn(min = 6.dp).clip(CircleShape).background(if (project.needsYou) Flow.amber else Flow.online))
                }
            }
        }
        Text(
            if (project.crew.isEmpty()) "Nobody on this yet" else project.crew.joinToString(" · ") { "${it.name} on ${it.runsOn}" },
            style = Type.caption, color = Flow.muted, maxLines = 2, overflow = TextOverflow.Ellipsis,
        )
    }
}

/**
 * An agent in a list: a tap opens it, and beside that is the one thing to do with it, its terminal
 * while it runs and Resume once it has closed.
 */
@Composable
fun AgentSummaryRow(graph: FlowGraph, agent: Agent, onOpen: (HomeRoute) -> Unit, folder: String? = null, helpers: List<Agent> = emptyList()) {
    var refusal by remember(agent.name) { mutableStateOf<String?>(null) }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        FlowCard(tone = if (agent.needsYou || helpers.any { it.needsYou }) Tone.ATTENTION else Tone.STANDARD, padding = 0.dp) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Row(
                    Modifier.weight(1f).testTag("home.agent.${agent.name}").clickable { onOpen(HomeRoute.OfAgent(agent.name)) }.heightIn(min = Flow.touch).padding(start = 12.dp, top = 12.dp, bottom = 12.dp, end = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StateIndicator(Indicator.of(agent))
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(agent.name, Modifier.weight(1f, fill = false), style = Type.title, color = if (agent.isLive) Flow.ink else Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            if (folder != null) FolderTag(folder, Modifier.widthIn(max = 140.dp))
                        }
                        Text(agentLine(agent), style = Type.caption, color = if (agent.needsYou) Flow.amber else Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(agent.runsOn, Modifier.testTag("home.runsOn.${agent.name}"), style = Type.caption, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                Box(Modifier.padding(end = 12.dp)) {
                    if (agent.isLive) {
                        SquareButton(Icons.Default.Terminal, "Terminal of ${agent.name}", { onOpen(HomeRoute.OfAgent(agent.name, terminal = true)) }, Modifier.testTag("home.terminal.${agent.name}"))
                    } else {
                        ResumeButton(graph, agent, { refusal = it })
                    }
                }
            }
            helpers.forEach { HelperLine(it, agent.name, onOpen) }
            if (helpers.isNotEmpty()) Spacer(Modifier.height(4.dp))
        }
        refusal?.let { InlineError(it) { refusal = null } }
    }
}

/** "Quiet for 4m", or what it does while it runs; and both once it has closed. */
internal fun agentLine(agent: Agent): String {
    val doing = agent.doing.replaceFirstChar(Char::uppercase)
    return if (agent.summary.isEmpty()) doing else if (agent.isLive) agent.summary else "$doing · ${agent.summary}"
}

/** Its page has the terminal and Resume, so the line is only a way there. */
@Composable
private fun HelperLine(a: Agent, by: String, onOpen: (HomeRoute) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .testTag("home.agent.${a.name}")
            .clickable { onOpen(HomeRoute.OfAgent(a.name)) }
            .semantics { stateDescription = "Started by $by" }
            .heightIn(min = Flow.touch)
            .padding(start = 34.dp, end = 12.dp, top = 4.dp, bottom = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StateIndicator(Indicator.of(a))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(a.name, style = Type.callout, color = if (a.isLive) Flow.ink else Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(a.runsOn, style = Type.caption, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Text(if (a.needsYou) "asks you" else if (a.isLive) a.ago else "closed", style = Type.caption, color = if (a.needsYou) Flow.amber else Flow.muted)
        Chevron()
    }
}

/** Opens a closed agent again, where it left off. Coral on the agent's own page; in a list, one per row would be too many. */
@Composable
fun ResumeButton(graph: FlowGraph, agent: Agent, onRefusal: (String?) -> Unit, modifier: Modifier = Modifier, main: Boolean = false, onDone: () -> Unit = {}) {
    val state by graph.board.state.collectAsStateWithLifecycle()
    val busy = agent.name in state.resuming
    val label = if (busy) "Opening…" else "Resume"
    val look = modifier.testTag("resume.${agent.name}").semantics { contentDescription = "$label ${agent.name}" }
    val go: () -> Unit = {
        onRefusal(null)
        graph.doing.launch {
            when (val result = graph.board.resume(agent)) {
                is Outcome.Done -> onDone()
                is Outcome.Failed -> onRefusal(result.text)
            }
        }
    }
    if (main) PrimaryButton(label, go, look, enabled = !busy) else SecondaryButton(label, go, look, enabled = !busy)
}

/** A choice that fills in when it is the one: a folder, a harness, whom a message goes to. */
@Composable
fun ChoiceChip(text: String, selected: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier, icon: ImageVector? = null) {
    val tint = if (selected) Flow.ground else if (icon == null) Flow.ink else Flow.muted
    Row(
        modifier
            .semantics(mergeDescendants = true) { this.selected = selected }
            .heightIn(min = Flow.touch)
            .padding(vertical = 6.dp)
            .clip(CircleShape)
            .background(if (selected) Flow.ink else Flow.surfaceElevated)
            .border(1.dp, if (selected) Flow.ink else Flow.border, CircleShape)
            .clickable(role = Role.RadioButton, onClick = onClick)
            .padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) Icon(icon, null, Modifier.size(16.dp), tint = tint)
        Text(text, style = Type.label, color = tint, maxLines = 1)
    }
}

/** One of a page's tabs: what it is called in tests, and on screen. */
data class PageTab(val id: String, val label: String)

@Composable
fun TabRow(prefix: String, tabs: List<PageTab>, selected: String, onSelect: (String) -> Unit) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        tabs.forEach { t ->
            val isOn = t.id == selected
            Pill(t.label, isOn, { onSelect(t.id) }, Modifier.testTag("$prefix.${t.id}").semantics(mergeDescendants = true) { this.selected = isOn })
        }
    }
}

/** The page has scrolled past its heading, so the bar on top says the name. */
@Composable
fun LazyListState.isPastHeading(): Boolean {
    val past by remember(this) { derivedStateOf { firstVisibleItemIndex > 0 || firstVisibleItemScrollOffset > 80 } }
    return past
}

/** Something on a page: at the sides 16, and 12 to the next. */
fun Modifier.onPage() = fillMaxWidth().padding(horizontal = 16.dp).padding(bottom = 12.dp)

fun LazyListScope.storyLines(lines: List<Story.Line>) = items(lines) { StoryLineRow(it, Modifier.onPage()) }

@Composable
fun StoryLineRow(line: Story.Line, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(12.dp)
    when {
        line.by == null -> Row(modifier.padding(horizontal = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (line.at.isNotEmpty()) Text(line.at, Modifier.alignByBaseline(), style = Type.mono, color = Flow.faint)
            Text(line.text, Modifier.alignByBaseline(), style = Type.caption, color = Flow.muted)
        }
        line.isMine -> Column(modifier.padding(start = 48.dp), horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            MarkdownText(line.text, Modifier.clip(shape).background(Flow.surfaceElevated).border(1.dp, Flow.border, shape).padding(horizontal = 12.dp, vertical = 10.dp), fill = false)
            if (line.at.isNotEmpty()) Text(line.at, style = Type.micro, color = Flow.faint)
        }
        else -> FlowCard(modifier, padding = 12.dp) {
            Row(Modifier.padding(bottom = 4.dp)) {
                Text(line.by, Modifier.weight(1f), style = Type.caption.copy(fontWeight = FontWeight.SemiBold), color = Flow.muted)
                if (line.at.isNotEmpty()) Text(line.at, style = Type.micro, color = Flow.faint)
            }
            MarkdownText(line.text)
        }
    }
}

@Composable
fun TaskCard(task: Story.Task, modifier: Modifier = Modifier, withId: Boolean = true) {
    FlowCard(modifier.semantics(mergeDescendants = true) { stateDescription = if (task.isDone) "done" else "open" }, padding = 12.dp) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Icon(if (task.isDone) Icons.Default.CheckCircle else Icons.Default.RadioButtonUnchecked, null, Modifier.size(20.dp), tint = if (task.isDone) Flow.online else Flow.faint)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(WorkName.of(task.title), style = Type.title.copy(textDecoration = if (task.isDone) TextDecoration.LineThrough else null), color = if (task.isDone) Flow.muted else Flow.ink)
                if (withId) Text(task.id, style = Type.mono, color = Flow.faint)
            }
        }
    }
}

@Composable
fun DocCard(doc: Story.Doc, modifier: Modifier = Modifier) {
    FlowCard(modifier) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(doc.name, Modifier.weight(1f).semantics { heading() }, style = Type.title, color = Flow.ink)
            if (doc.by.isNotEmpty()) Text("by ${doc.by}", style = Type.caption, color = Flow.muted)
        }
        Hairline(Modifier.padding(vertical = 10.dp))
        MarkdownText(doc.content)
    }
}

@Composable
fun Note(text: String, modifier: Modifier = Modifier) = Text(text, modifier, style = Type.callout, color = Flow.muted)
