package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.board.Conversation
import ai.smoo.smoothflow.app.board.Talking
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * What was said with one agent: its words across the page, the person's in bubbles, and what it did
 * in between as a line that opens. Twin of the iPhone's `TalkView`.
 */
@Composable
fun TalkPage(talking: Talking, doing: CoroutineScope, modifier: Modifier = Modifier, /** None when there is no terminal to show. */ openTerminal: (() -> Unit)?) {
    WhileSeen(talking) { talking.follow() }
    val list = rememberLazyListState()
    val here = rememberCoroutineScope()
    /** Work that is opened, by its id. */
    var opened by rememberSaveable { mutableStateOf(emptyList<String>()) }
    var step by remember { mutableStateOf<Conversation.Step?>(null) }
    val talk = talking.conversation
    val question = talking.question
    val slack = with(LocalDensity.current) { 60.dp.toPx() }
    val isAtEnd by remember(list) { derivedStateOf { list.firstVisibleItemIndex <= 1 && list.firstVisibleItemScrollOffset < slack } }

    var sentBefore by remember(talking) { mutableIntStateOf(talking.sent.size) }
    LaunchedEffect(talking.sent.size) {
        if (talking.sent.size > sentBefore) list.scrollToItem(0)
        sentBefore = talking.sent.size
    }

    Box(modifier) {
        if (talk == null) {
            Box(Modifier.padding(16.dp)) { talking.problem?.let { Note(it, Modifier.testTag("talk.problem")) } ?: Waiting("Reading…") }
            return@Box
        }
        // From the end up: it opens there and stays there while it grows, unless somebody reads
        // further up, and what comes before doesn't move what is on the screen.
        LazyColumn(
            Modifier.fillMaxSize().testTag("talk.page"), list, PaddingValues(16.dp),
            reverseLayout = true,
            verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.Top),
        ) {
            // Always there, so the end is the same one whatever comes.
            item("end") {
                when {
                    question != null -> QuestionCard(question, talking, doing, openTerminal)
                    talk.isWorking -> Waiting("Working…", Modifier.testTag("talk.working"))
                    talk.items.isEmpty() && talking.sent.isEmpty() -> Note("Nothing was said yet.")
                    else -> Spacer(Modifier.height(1.dp))
                }
            }
            items(talking.sent.asReversed()) { Bubble(it.text, Modifier.alpha(0.6f).semantics { stateDescription = "Sent, not read yet" }) }
            items(talk.items.asReversed(), key = { it.id }) { item ->
                when (item.by) {
                    Conversation.By.YOU -> Bubble(item.text)
                    Conversation.By.AGENT -> Column {
                        MarkdownText(item.text, style = Type.body)
                        if (item == talk.items.last() && !talk.isWorking) CopyButton(item.text)
                    }
                    Conversation.By.NOTE -> Text(item.text, Modifier.fillMaxWidth(), style = Type.caption, color = Flow.muted, textAlign = TextAlign.Center)
                    Conversation.By.WORK -> Work(item, item.id in opened, { opened = if (item.id in opened) opened - item.id else opened + item.id }) { step = it }
                }
            }
            if (!talk.isStart) {
                item("earlier") {
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                        QuietButton(if (talking.isReadingEarlier) "Reading…" else "Show earlier", { doing.launch { talking.readEarlier() } }, Modifier.testTag("talk.earlier"), enabled = !talking.isReadingEarlier)
                    }
                }
            }
        }
        if (!isAtEnd) {
            val asks = question != null
            val smooth = animationsOn()
            Box(
                Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = 8.dp)
                    .testTag("talk.end")
                    .size(Flow.touch)
                    .clip(CircleShape)
                    .background(Flow.surfaceElevated)
                    .border(1.dp, if (asks) Flow.amberBorder else Flow.borderStrong, CircleShape)
                    .clickable(role = Role.Button) { here.launch { if (smooth) list.animateScrollToItem(0) else list.scrollToItem(0) } },
                contentAlignment = Alignment.Center,
            ) { Icon(Icons.Default.ArrowDownward, if (asks) "Go to the question" else "Go to the end", Modifier.size(20.dp), tint = if (asks) Flow.amber else Flow.ink) }
        }
    }
    step?.let { StepSheet(it, talking) { step = null } }
}

@Composable
private fun Waiting(text: String, modifier: Modifier = Modifier) = Row(modifier.semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
    AuroraSpinner(size = 18.dp, color = Flow.ink)
    Note(text)
}

@Composable
private fun Bubble(text: String, modifier: Modifier = Modifier) {
    val (words, files) = remember(text) { Conversation.parts(text) }
    Box(modifier.fillMaxWidth().padding(start = 48.dp), contentAlignment = Alignment.CenterEnd) {
        Column(Modifier.clip(RoundedCornerShape(18.dp)).background(Flow.surfaceElevated).padding(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            if (words.isNotEmpty()) SelectionContainer { Text(words, style = Type.body, color = Flow.ink) }
            files.forEach {
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.AttachFile, null, Modifier.size(14.dp), tint = Flow.muted)
                    Text(it, Modifier.testTag("talk.file"), style = Type.caption, color = Flow.muted, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                }
            }
        }
    }
}

@Composable
private fun Work(item: Conversation.Item, isOpen: Boolean, onToggle: () -> Unit, onStep: (Conversation.Step) -> Unit) = Column {
    val only = item.steps.singleOrNull()
    Row(
        Modifier
            .testTag("talk.work")
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .clickable(role = Role.Button) { if (only != null) onStep(only) else onToggle() }
            .semantics { if (only == null) stateDescription = if (isOpen) "Open" else "Closed" }
            .heightIn(min = 40.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(item.text, Modifier.weight(1f, fill = false), style = Type.callout, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (item.steps.any { it.isFailed }) Icon(Icons.Default.ErrorOutline, "A step failed", Modifier.size(16.dp), tint = Flow.danger)
        val turn by animateFloatAsState(if (isOpen) 90f else 0f, flowSpec(), label = "open")
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(16.dp).rotate(turn), tint = Flow.muted)
    }
    if (isOpen && only == null) {
        val line = Flow.border
        Column(Modifier.drawBehind { drawRect(line, size = size.copy(width = 1.dp.toPx())) }.padding(start = 12.dp)) {
            item.steps.forEach { one ->
                Row(
                    Modifier.testTag("talk.step").fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable(role = Role.Button) { onStep(one) }.heightIn(min = 40.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val (icon, says) = if (one.isFailed) Icons.Default.Close to "Failed" else if (one.isRunning) Icons.Default.MoreHoriz to "Running" else Icons.Default.Check to "Done"
                    Icon(icon, says, Modifier.size(14.dp), tint = if (one.isFailed) Flow.danger else Flow.faint)
                    Text(one.title, style = Type.callout, color = Flow.muted, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

@Composable
private fun CopyButton(text: String) {
    val clipboard = LocalContext.current.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    var copies by remember { mutableIntStateOf(0) }
    var isCopied by remember { mutableStateOf(false) }
    LaunchedEffect(copies) {
        if (copies == 0) return@LaunchedEffect
        isCopied = true
        delay(1500)
        isCopied = false
    }
    Box(Modifier.testTag("talk.copy").size(Flow.touch).clickable(role = Role.Button) { clipboard?.setPrimaryClip(ClipData.newPlainText("", text)); copies++ }, contentAlignment = Alignment.CenterStart) {
        Icon(if (isCopied) Icons.Default.Check else Icons.Default.ContentCopy, if (isCopied) "Copied" else "Copy", Modifier.size(16.dp), tint = Flow.muted)
    }
}

/** What its terminal asks, with the choices it gives. */
@Composable
private fun QuestionCard(question: Conversation.Question, talking: Talking, doing: CoroutineScope, openTerminal: (() -> Unit)?) {
    val haptics = LocalHapticFeedback.current
    FlowCard(Modifier.testTag("talk.question"), Tone.ATTENTION) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                StateIndicator(Indicator.ASK)
                Text("${talking.agent} asks", style = Type.label, color = Flow.amber)
            }
            // As its terminal shows it, where commands and paths stand.
            if (question.text.isNotEmpty()) SelectionContainer { Text(question.text, style = Type.callout, color = Flow.ink) }
            question.choices.forEach { (place, name, more) ->
                val shape = RoundedCornerShape(12.dp)
                Column(
                    Modifier
                        .testTag("talk.option.$place")
                        .fillMaxWidth()
                        .clip(shape)
                        .background(Flow.surfaceElevated)
                        .border(1.dp, Flow.borderStrong, shape)
                        .clickable(enabled = !talking.isBusy, role = Role.Button) {
                            haptics.answered()
                            doing.launch { talking.choose(place, question) }
                        }
                        .heightIn(min = Flow.touch)
                        .padding(horizontal = 12.dp, vertical = 6.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.CenterVertically),
                ) {
                    Text(name, style = Type.title, color = Flow.ink)
                    if (more.isNotEmpty()) Text(more, style = Type.caption, color = Flow.muted)
                }
            }
            if (question.options.isEmpty()) {
                if (openTerminal != null) SecondaryButton("Answer in its terminal", openTerminal, Modifier.testTag("talk.terminal").fillMaxWidth())
                else Text("Answer this one in its window on your Mac.", style = Type.caption, color = Flow.muted)
            }
        }
    }
}

/** One step: what was asked for, and what came back. */
@Composable
private fun StepSheet(step: Conversation.Step, talking: Talking, onDone: () -> Unit) = FlowSheet(onDone) {
    LaunchedEffect(step.id) { talking.detail(step) }
    Row(Modifier.padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(step.title, Modifier.weight(1f).semantics { heading() }, style = Type.title, color = Flow.ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        QuietButton("Done", onDone, Modifier.testTag("talk.step.done"), color = Flow.ink)
    }
    Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        val detail = talking.details[step.id]
        val refusal = talking.refusal
        when {
            detail != null -> {
                Part("Asked for", detail.asked)
                Part("Came back", detail.cameBack.ifEmpty { if (step.isRunning) "Still running." else "Nothing." })
            }
            refusal != null -> Note(refusal)
            else -> Waiting("Reading…")
        }
    }
}

@Composable
private fun Part(title: String, text: String) = Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
    val shape = RoundedCornerShape(8.dp)
    Text(title, Modifier.semantics { heading() }, style = Type.section, color = Flow.muted)
    SelectionContainer { Text(text, Modifier.fillMaxWidth().clip(shape).background(Flow.fieldGround).border(1.dp, Flow.border, shape).padding(10.dp), style = Type.mono, color = Flow.ink) }
}
