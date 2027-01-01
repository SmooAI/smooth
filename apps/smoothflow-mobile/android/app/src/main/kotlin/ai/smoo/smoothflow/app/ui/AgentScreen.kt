package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.Outcome
import ai.smoo.smoothflow.app.board.Story
import ai.smoo.smoothflow.app.board.StoryKey
import ai.smoo.smoothflow.app.board.WorkName
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

/** One agent: the conversation with it, its terminal, what was sent to it with `th msg`, its task and docs, and a line to write to it. */
@Composable
fun AgentScreen(graph: FlowGraph, name: String, terminal: Boolean, onOpen: (HomeRoute) -> Unit, onBack: () -> Unit) {
    val state by graph.board.state.collectAsStateWithLifecycle()
    val board = state.board
    val agent = board?.known(name)
    val job = agent?.let(board::job)
    val storyKey = job?.root?.let { root -> job.about?.let { StoryKey(root, it.id) } }
    // The agent by itself: what was said to it, its steps, the files it wrote. Not kept by repo, so any of them can answer.
    val ownKey = agent?.let { (job?.root ?: board.repos.firstOrNull()?.root)?.let { root -> StoryKey(root, name) } }
    val story = state.stories[storyKey]
    val own = state.stories[ownKey]
    val talk = story ?: own
    val docs = remember(story, own) { Story.docs(story, own) }
    val tasks = story?.tasks.orEmpty() + own?.tasks.orEmpty()

    val tabs = buildList {
        add(PageTab("chat", "Chat"))
        if (agent?.canBeShown == true) add(PageTab("terminal", "Terminal"))
        // Only what was sent with `th msg`, not the whole conversation.
        if (talk?.lines?.isNotEmpty() == true) add(PageTab("messages", "Messages"))
        if (job?.card != null || own?.tasks?.isNotEmpty() == true) add(PageTab("task", "Task"))
        if (docs.isNotEmpty()) add(PageTab("docs", "Docs"))
    }
    var picked by rememberSaveable { mutableStateOf(if (terminal) "terminal" else "chat") }
    val tab = if (tabs.any { it.id == picked }) picked else "chat"
    var sending by remember { mutableStateOf(false) }
    var refusal by remember { mutableStateOf<String?>(null) }
    val list = rememberLazyListState()
    val haptics = LocalHapticFeedback.current
    val draftKey = "agent:$name"
    val text = graph.board.drafts[draftKey].orEmpty()
    val files = graph.board.files(draftKey)
    val talking = graph.board.talking(name)
    val question = talking.question
    /** Its question can't be answered with words. */
    val isAskedElsewhere = tab == "chat" && question?.takesWords == false
    val canSend = files.canGo(text) && !sending && agent != null && !isAskedElsewhere
    /** Something half-written is there to be sent; it reads that when it gets to it. */
    val canStop = tab == "chat" && talking.isWorking && talking.conversation?.canType == true && question == null && text.isBlank() && files.items.isEmpty()
    val focus = LocalFocusManager.current

    WhileSeen(storyKey) { storyKey?.let { graph.board.follow(it) } }
    WhileSeen(ownKey) { ownKey?.let { graph.board.follow(it) } }
    ScrollToEnd(list, talk?.lines?.size ?: 0, tab == "messages")
    // The question needs the height more than an empty field.
    LaunchedEffect(isAskedElsewhere) { if (isAskedElsewhere && text.isBlank()) focus.clearFocus() }

    fun send() {
        if (agent == null || !canSend) return
        sending = true
        if (tab == "chat") {
            haptics.answered()
            graph.doing.launch {
                if (talking.say(files.message(text))) {
                    graph.board.drafts.remove(draftKey)
                    files.clear()
                }
                sending = false
            }
            return
        }
        refusal = null
        if (agent.needsYou) haptics.answered()
        graph.doing.launch {
            when (val result = graph.board.send(files.message(text), agent)) {
                is Outcome.Done -> {
                    graph.board.drafts.remove(draftKey)
                    files.clear()
                    listOfNotNull(storyKey, ownKey).forEach { graph.board.read(it) }
                }
                is Outcome.Failed -> refusal = result.text
            }
            sending = false
        }
    }

    /** Resume, or the line to write to it. */
    val foot = @Composable {
        Hairline()
        if (agent != null && !agent.isLive) {
            // Nobody reads a message now, so in its place is the way to get it back.
            Box(Modifier.background(Flow.panelGround).padding(horizontal = 16.dp, vertical = 10.dp)) {
                ResumeButton(graph, agent, { refusal = it }, Modifier.fillMaxWidth(), main = true) { picked = "terminal" }
            }
        } else {
            val hint = if (tab != "chat" || question == null) "Message $name…" else if (question.takesWords) "Or write your own answer…" else "Answer above first"
            Composer(
                text, { graph.board.drafts[draftKey] = it }, hint, "agent.composer", canSend, files, label = "Send message",
                onStop = if (canStop) ({ graph.doing.launch { talking.stop() } }) else null, stopLabel = "Stop $name",
                onSend = ::send,
            )
        }
    }

    Column(Modifier.fillMaxSize().background(Flow.ground).safeDrawingPadding()) {
        if (tab == "terminal" || tab == "chat") {
            // These scroll by themselves, and need the height.
            TopBar(name, onBack, under = agent?.let { "${it.runsOn} · ${it.doing}" }, underColor = if (agent?.needsYou == true) Flow.amber else Flow.muted) {
                agent?.let { StateIndicator(Indicator.of(it), Modifier.padding(end = 16.dp)) }
            }
            if (tabs.size > 1) TabRow("agent.tab", tabs, tab) { picked = it }
            Hairline()
            if (tab == "terminal") {
                Box(Modifier.weight(1f)) { TerminalTab(graph, "agent:$name") }
                return@Column
            }
            TalkPage(talking, graph.doing, Modifier.weight(1f).fillMaxWidth(), if (tabs.any { it.id == "terminal" }) ({ picked = "terminal" }) else null)
            val why = refusal ?: talking.refusal
            val beside = Modifier.padding(horizontal = 16.dp, vertical = 4.dp)
            if (why != null) InlineError(why, beside) { refusal = null; talking.refusal = null }
            else talking.note?.let { Text(it, beside, style = Type.caption, color = Flow.muted) }
            foot()
            return@Column
        }
        TopBar(if (list.isPastHeading()) name else "", onBack)
        LazyColumn(Modifier.weight(1f).fillMaxWidth().testTag("agent.page"), list, PaddingValues(bottom = 4.dp)) {
            item("header") {
                Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 4.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        if (agent != null) StateIndicator(Indicator.of(agent))
                        Text(name, Modifier.testTag("agent.name").semantics { heading() }, style = Type.heroTitle, color = Flow.ink)
                    }
                    if (agent != null) Text("${agent.runsOn} · ${agent.doing}", Modifier.padding(top = 4.dp), style = Type.caption, color = if (agent.needsYou) Flow.amber else Flow.muted)
                    if (agent?.summary?.isNotEmpty() == true) Note(agent.summary, Modifier.padding(top = 4.dp))
                    val project = job?.project
                    val root = job?.root
                    if (project != null && root != null) {
                        Box(Modifier.testTag("agent.project").clickable(role = Role.Button) { onOpen(HomeRoute.OfProject(root, project.id)) }.heightIn(min = Flow.touch), contentAlignment = Alignment.CenterStart) {
                            Text("on ${WorkName.of(project.title)}", style = Type.caption.copy(fontWeight = FontWeight.Medium, textDecoration = TextDecoration.Underline), color = Flow.ink)
                        }
                    } else {
                        Spacer(Modifier.height(8.dp))
                    }
                }
            }
            refusal?.let { item("refusal") { InlineError(it, Modifier.onPage()) { refusal = null } } }
            item("tabs") {
                if (tabs.size > 1) TabRow("agent.tab", tabs, tab) { picked = it }
                Hairline(Modifier.padding(bottom = 16.dp))
            }
            when (tab) {
                "messages" -> {
                    when {
                        talk != null && talk.lines.isNotEmpty() -> storyLines(talk.lines)
                        talk != null && agent?.needsYou != true -> item("empty") { Note("No messages yet.", Modifier.onPage()) }
                        talk != null -> Unit
                        ownKey != null || board == null -> item("busy") { Busy("Reading…", Modifier.onPage()) }
                        agent == null -> item("gone") { Note("$name is not running any more.", Modifier.onPage()) }
                        !agent.needsYou -> item("hint") { Note("Send a message to $name below.", Modifier.onPage()) }
                    }
                    if (job != null && job.who.needsYou) item("ask") { Box(Modifier.onPage()) { BoardAskCard(graph, job, onOpen = null) } }
                }
                "task" -> {
                    job?.card?.let { card ->
                        item("card") {
                            FlowCard(Modifier.onPage()) {
                                Text(WorkName.of(card.title), style = Type.title, color = Flow.ink)
                                Text(card.references, Modifier.padding(top = 4.dp), style = Type.mono, color = Flow.muted)
                                if (!story?.about.isNullOrEmpty()) {
                                    Hairline(Modifier.padding(vertical = 8.dp))
                                    MarkdownText(story!!.about)
                                }
                            }
                        }
                    }
                    items(tasks) { TaskCard(it, Modifier.onPage(), withId = false) }
                }
                "docs" -> items(docs) { DocCard(it, Modifier.onPage()) }
            }
        }
        foot()
    }
}

/** A new line at the end comes into view, as does the end when the page opens. */
@Composable
fun ScrollToEnd(list: androidx.compose.foundation.lazy.LazyListState, lines: Int, isOn: Boolean) {
    // What was seen before leaving the page is no news on coming back to it.
    var seen by rememberSaveable { mutableIntStateOf(0) }
    LaunchedEffect(lines, isOn) {
        if (isOn && lines != seen && lines > 0) {
            withFrameNanos {}
            list.animateScrollToItem(maxOf(0, list.layoutInfo.totalItemsCount - 1))
        }
        if (isOn) seen = lines
    }
}
