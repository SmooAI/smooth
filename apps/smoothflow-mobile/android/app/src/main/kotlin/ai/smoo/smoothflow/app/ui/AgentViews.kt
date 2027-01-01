package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.screen.MacAgents
import ai.smoo.smoothflow.app.screen.MacScreen
import ai.smoo.smoothflow.app.screen.ScreenTalk
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp

/** Who uses the Mac, above the bar of its screen, with what the person can do about it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun AgentStrip(screen: MacScreen, agents: ScreenTalk.Agents) {
    if (!agents.isHeld && agents.work == null && !screen.isWatching) return
    val haptics = LocalHapticFeedback.current
    Column(Modifier.fillMaxWidth().background(Color.Black)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Color.White.copy(alpha = 0.18f)))
        // The buttons go below the words when both don't fit.
        FlowRow(
            Modifier.fillMaxWidth().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)).padding(horizontal = 12.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                Modifier.align(Alignment.CenterVertically).testTag("screen.agent").semantics(mergeDescendants = true) { }.padding(end = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                StateIndicator(if (agents.isHeld || agents.work == null) Indicator.QUIET else Indicator.ON, size = 12.dp)
                Text(agentWords(agents), style = Type.callout, color = Color.White, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
            Row(Modifier.align(Alignment.CenterVertically), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (agents.isHeld) {
                    Capsule("Hand back", "screen.agent.handBack", Flow.coral) {
                        haptics.answered()
                        screen.handBack()
                    }
                } else {
                    if (screen.isWatching) {
                        Capsule("Whole screen", "screen.agent.whole") { screen.watch(false) }
                    } else if (agents.window != null) {
                        Capsule("Watch", "screen.agent.watch") { screen.watch(true) }
                    }
                    if (agents.work != null) Capsule("Take over", "screen.agent.takeOver") {
                        haptics.answered()
                        screen.takeOver()
                    }
                }
                if (agents.isHeld || agents.work != null) Capsule("Stop", "screen.agent.stop") {
                    haptics.answered()
                    screen.stopAgents()
                }
            }
        }
    }
}

internal fun agentWords(a: ScreenTalk.Agents): String = when {
    a.isHeld -> "You have taken over. ${a.work?.let { "${it.agent} waits." } ?: "Agents wait."}"
    a.work != null -> "${a.work.agent} is using ${a.work.app}"
    else -> "No agent is at work right now"
}

/** On the black of the screen's page. */
@Composable
private fun Capsule(text: String, tag: String, ground: Color = Color.White.copy(alpha = 0.16f), onClick: () -> Unit) {
    Box(
        Modifier.testTag(tag).semantics(mergeDescendants = true) { }.heightIn(min = Flow.touch).padding(vertical = 6.dp).clip(CircleShape).background(ground).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) { Text(text, style = Type.callout, fontWeight = FontWeight.Medium, color = Color.White, maxLines = 1) }
}

/** The question from the Mac's panel, in the same words. */
@Composable
fun AgentQuestion(q: ScreenTalk.Agents.Question, onAnswer: (ScreenTalk.Answer) -> Unit) {
    val haptics = LocalHapticFeedback.current
    val shape = RoundedCornerShape(16.dp)
    fun say(a: ScreenTalk.Answer) {
        haptics.answered()
        onAnswer(a)
    }
    // Another question is another card, so a second tap can't answer it.
    key(q.id) {
        Box(Modifier.fillMaxWidth().background(Color.Black).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)).padding(8.dp), contentAlignment = Alignment.Center) {
            Column(
                Modifier.widthIn(max = 620.dp).fillMaxWidth().clip(shape).background(Flow.surface).border(1.dp, Flow.amberBorder, shape).verticalScroll(rememberScrollState()).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    StateIndicator(Indicator.ASK, Modifier.padding(top = 3.dp))
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text("${q.agent} wants to use ${q.app}", Modifier.testTag("screen.question"), style = Type.title, color = Flow.ink)
                        Text(
                            if (q.isSensitive) "It could read what is there and act as you. You'll be asked again in an hour." else "It could read what is there, click and type.",
                            style = Type.callout,
                            color = Flow.muted,
                        )
                    }
                }
                Choices {
                    PrimaryButton("Allow for an hour", { say(ScreenTalk.Answer.ONCE) }, Modifier.testTag("screen.question.once"))
                    if (!q.isSensitive) SecondaryButton("Until SmoothFlow quits", { say(ScreenTalk.Answer.ALWAYS) }, Modifier.testTag("screen.question.always"))
                    SecondaryButton("Don't allow", { say(ScreenTalk.Answer.NO) }, Modifier.testTag("screen.question.no"))
                }
            }
        }
    }
}

/** Side by side on a turned phone, which has no height to spare; below one another, and as wide as the card, where they don't fit. */
@Composable
private fun Choices(content: @Composable () -> Unit) = Layout(content) { all, limits ->
    val gap = 8.dp.roundToPx()
    val isWide = all.sumOf { it.maxIntrinsicWidth(Constraints.Infinity) } + gap * (all.size - 1) <= limits.maxWidth
    val placed = all.map { it.measure(if (isWide) Constraints() else Constraints(minWidth = limits.maxWidth, maxWidth = limits.maxWidth)) }
    val height = if (isWide) placed.maxOf { it.height } else placed.sumOf { it.height } + gap * (placed.size - 1)
    layout(limits.maxWidth, height) {
        var at = 0
        for (p in placed) {
            if (isWide) p.placeRelative(at, 0) else p.placeRelative(0, at)
            at += gap + if (isWide) p.width else p.height
        }
    }
}

/** On Home: an agent uses the Mac or waits to be let in. A tap shows its window, on a phone that can. */
@Composable
fun MacAgentRow(now: MacAgents.Now, onOpen: (() -> Unit)?) {
    val asks = now.question != null
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier
            .fillMaxWidth()
            .testTag("home.agent")
            .semantics(mergeDescendants = true) { }
            .clip(shape)
            .background(if (asks) Flow.amberWash else Flow.surface)
            .border(1.dp, if (asks) Flow.amberBorder else Flow.border, shape)
            .then(if (onOpen != null) Modifier.clickable(onClickLabel = "Show it on your Mac's screen", role = Role.Button, onClick = onOpen) else Modifier)
            .heightIn(min = Flow.touch)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StateIndicator(if (asks) Indicator.ASK else if (now.held) Indicator.QUIET else Indicator.ON, size = 12.dp)
        Text(now.words, Modifier.weight(1f), style = Type.callout, color = Flow.ink)
        if (onOpen != null) Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(20.dp), tint = Flow.faint)
    }
}
