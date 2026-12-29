package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.flow.FlowConnection
import ai.smoo.smoothflow.app.guard.Approvals
import ai.smoo.smoothflow.app.guard.PhoneApproval
import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.RadioButtonChecked
import androidx.compose.material.icons.filled.RadioButtonUnchecked
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

/** "ivy wants to sign in to github.com". Yes is a finger or a face. */
@Composable
fun SignInQuestion(graph: FlowGraph, waiting: Approvals.Waiting) = FlowSheet({ graph.approvals.putOff(waiting) }, counts = false) {
    val approvals = graph.approvals
    val q = waiting.question
    val haptics = LocalHapticFeedback.current
    var chosen by remember(q.id) { mutableStateOf(q.choices.first()) }
    var problem by remember(q.id) { mutableStateOf<String?>(null) }
    var isBusy by remember(q.id) { mutableStateOf(false) }

    fun answer(what: suspend () -> String?) {
        isBusy = true
        problem = null
        haptics.answered()
        graph.doing.launch {
            problem = what()
            isBusy = false
        }
    }
    Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            StateIndicator(Indicator.ASK)
            Text("${q.agent} wants to sign in to ${q.site}", Modifier.testTag("signin.title").semantics { heading() }, style = Type.heroTitle, color = Flow.ink)
        }
        if (q.choices.size > 1) Column(Modifier.selectableGroup()) {
            q.choices.forEach { c ->
                val isOn = c == chosen
                Row(
                    Modifier.fillMaxWidth().heightIn(min = Flow.touch).clip(RoundedCornerShape(8.dp)).selectable(isOn, enabled = !isBusy, role = Role.RadioButton) { chosen = c }.padding(vertical = 4.dp).testTag("signin.choice.${c.id}"),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(if (isOn) Icons.Default.RadioButtonChecked else Icons.Default.RadioButtonUnchecked, null, Modifier.size(22.dp), tint = if (isOn) Flow.ink else Flow.faint)
                    Column {
                        Text(c.username.ifEmpty { c.title }, style = Type.body, color = Flow.ink)
                        Text(c.title, style = Type.caption, color = Flow.muted)
                    }
                }
            }
        }
        Text(signInDetail(q, chosen), Modifier.testTag("signin.detail"), style = Type.callout, color = Flow.muted)
        problem?.let { Text(it, Modifier.testTag("signin.problem"), style = Type.callout, color = Flow.danger) }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            PrimaryButton(if (isBusy) "Signing in…" else "Sign in with ${approvals.faceName}", { answer { approvals.yes(waiting, chosen) } }, Modifier.fillMaxWidth().testTag("signin.yes"), enabled = !isBusy)
            SecondaryButton("Don't allow", { answer { approvals.no(waiting) } }, Modifier.fillMaxWidth().testTag("signin.no"), enabled = !isBusy)
        }
    }
}

internal fun signInDetail(q: PhoneApproval.Question, chosen: PhoneApproval.Choice): String {
    val who = if (q.choices.size > 1) "" else "As ${chosen.username.ifEmpty { chosen.title }}. "
    val frame = q.around?.let { " The sign-in form is inside a page of $it." }.orEmpty()
    return "${who}It won't see the password, but it will be signed in as you. Lasts an hour.$frame"
}

/** A question that was put off. */
@Composable
fun SignInLater(approvals: Approvals, modifier: Modifier = Modifier) {
    val q = approvals.waiting.firstOrNull()?.question ?: return
    if (approvals.shown != null) return
    Row(
        modifier
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .fillMaxWidth()
            .heightIn(min = Flow.touch)
            .clip(RoundedCornerShape(12.dp))
            .background(Flow.surfaceElevated)
            .clickable(role = Role.Button, onClick = approvals::bringBack)
            .padding(12.dp)
            .testTag("signin.later"),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StateIndicator(Indicator.ASK)
        Text("${q.agent} wants to sign in to ${q.site}", Modifier.weight(1f), style = Type.callout, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text("Answer", style = Type.callout, fontWeight = FontWeight.SemiBold, color = Flow.ink)
    }
}

/** After the code on the Mac was scanned. */
@Composable
fun ConnectApprovals(graph: FlowGraph, link: PhoneApproval.Link, onDismiss: () -> Unit) = FlowSheet(onDismiss) {
    val approvals = graph.approvals
    val state by graph.store.state.collectAsStateWithLifecycle()
    val isConnected = state.connection == FlowConnection.Connected
    var problem by remember { mutableStateOf<String?>(null) }
    var isSent by remember { mutableStateOf(false) }
    var isBusy by remember { mutableStateOf(false) }
    val isIn = isSent && approvals.mac?.isIn == true

    Column(Modifier.verticalScroll(rememberScrollState()).fillMaxWidth().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Text(if (isIn) "You can approve from here now" else "Approve sign-ins with ${approvals.faceName}", Modifier.testTag("approvals.title").semantics { heading() }, style = Type.heroTitle, color = Flow.ink)
        Text(
            when {
                isIn -> "When an agent on ${link.name} needs one of your logins, SmoothFlow asks you here too. The first answer counts, here or on the Mac."
                isSent -> "${link.name} asks for Touch ID now, so that only you can let a phone in."
                !isConnected -> "Pair this phone with ${link.name} first, then scan the code again."
                else -> "${link.name} will ask this phone when an agent needs one of your logins. Your passwords stay on the Mac."
            },
            style = Type.callout,
            color = Flow.muted,
        )
        problem?.let { Text(it, Modifier.testTag("approvals.problem"), style = Type.callout, color = Flow.danger) }
        when {
            isIn -> PrimaryButton("Done", onDismiss, Modifier.fillMaxWidth().testTag("approvals.done"))
            isSent -> Busy("Waiting for your finger on ${link.name}…")
            else -> PrimaryButton(
                if (isBusy) "Connecting…" else "Connect",
                {
                    isBusy = true
                    graph.doing.launch {
                        problem = approvals.connect(link, graph.settings.value.deviceId, Build.MODEL.orEmpty())
                        isSent = problem == null
                        isBusy = false
                    }
                },
                Modifier.fillMaxWidth().testTag("approvals.connect"),
                enabled = !isBusy && isConnected,
            )
        }
    }
}

/** In Connect: whether this phone approves, and for which Mac. */
@Composable
fun ApprovalsCard(graph: FlowGraph) {
    val approvals = graph.approvals
    LaunchedEffect(approvals) { approvals.read() }
    val mac = approvals.mac
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SectionHeader("Approve sign-ins")
        FlowCard {
            if (mac != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(if (mac.isIn) "On for ${mac.name}" else "Waiting for ${mac.name}", Modifier.testTag("approvals.state"), style = Type.title, color = Flow.ink)
                        Text(approvals.problem ?: if (mac.isIn) "With ${approvals.faceName}, while SmoothFlow is open." else "It needs your finger there once.", style = Type.caption, color = Flow.muted)
                    }
                    SecondaryButton("Turn off", { graph.doing.launch { approvals.forget() } }, Modifier.testTag("approvals.off"))
                }
            } else {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Let agents sign in with your logins, approved by ${approvals.faceName} on this phone.", style = Type.callout, color = Flow.ink)
                    Text("On your Mac: Settings, Vault, Open the vault, Connect a phone.", style = Type.caption, color = Flow.muted)
                }
            }
        }
    }
}
