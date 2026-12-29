package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.flow.FlowConnection
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

/** The first launch: one step at a time, why in a sentence, one main button, always skippable. */
@Composable
fun SetupFlow(graph: FlowGraph, onFinish: () -> Unit) {
    var connecting by rememberSaveable { mutableStateOf(false) }
    var showPair by rememberSaveable { mutableStateOf(false) }
    var showConnect by rememberSaveable { mutableStateOf(false) }
    val state by graph.store.state.collectAsStateWithLifecycle()
    LaunchedEffect(state.connection) { if (state.connection == FlowConnection.Connected) showPair = false }
    val finish = {
        graph.scope.launch { graph.settings.update { it.copy(setupDone = true) } }
        onFinish()
    }
    BackHandler { if (connecting) connecting = false else finish() }

    Column(Modifier.fillMaxSize().background(Flow.ground).safeDrawingPadding().testTag("setup")) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f).clearAndSetSemantics {}, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                listOf(!connecting, connecting).forEach { here ->
                    Box(Modifier.size(if (here) 24.dp else 8.dp, 5.dp).clip(CircleShape).background(if (here) Flow.ink else Flow.borderStrong))
                }
            }
            QuietButton("Skip", { if (connecting) finish() else connecting = true }, Modifier.testTag("setup.skip"))
        }
        BoxWithConstraints(Modifier.weight(1f)) {
            Column(
                Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).heightIn(min = maxHeight).padding(horizontal = 24.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.Center,
            ) {
                if (connecting) ConnectStep(graph, onScan = { showPair = true }, onOther = { showConnect = true }, onDone = finish)
                else NotificationsStep(graph, onContinue = { connecting = true })
            }
        }
    }
    if (showPair) PairSheet(graph) { showPair = false }
    if (showConnect) ConnectSheet(graph) { showConnect = false }
}

@Composable
private fun Heading(title: String, why: String) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    Text(title, Modifier.semantics { heading() }, style = Type.pageTitle, color = Flow.ink)
    Text(why, style = Type.body, color = Flow.muted)
}

@Composable
private fun NotificationsStep(graph: FlowGraph, onContinue: () -> Unit) {
    val context = LocalContext.current
    val status by graph.notifications.status.collectAsStateWithLifecycle()
    val settings by graph.settings.settings.collectAsStateWithLifecycle()
    val turnOn = rememberTurnOnNotifications(graph)
    Column(verticalArrangement = Arrangement.spacedBy(24.dp)) {
        ExampleNotification()
        Heading("Know when an agent needs you", "SmoothFlow only alerts you when an agent pauses for approval or asks a question, and only while it is connected to your Mac.")
        when {
            status.isAllowed -> Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Yes("Notifications are on")
                SecondaryButton(if (status.testSent) "Sent — check the top of your screen" else "Send me one", graph.notifications::sendSample, Modifier.fillMaxWidth().testTag("setup.notifications.test"))
                PrimaryButton("Continue", onContinue, Modifier.fillMaxWidth().testTag("setup.notifications.continue"))
            }
            canAsk(settings.askedForNotifications) -> PrimaryButton("Allow notifications", turnOn, Modifier.fillMaxWidth().testTag("setup.notifications.allow"))
            else -> Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                PrimaryButton("Open Settings", { openNotificationSettings(graph, context) }, Modifier.fillMaxWidth().testTag("setup.notifications.settings"))
                Text("Turn on notifications for SmoothFlow, then come back here.", style = Type.caption, color = Flow.muted)
            }
        }
    }
}

@Composable
private fun Yes(text: String) = Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
    Icon(Icons.Default.CheckCircle, null, Modifier.size(20.dp), tint = Flow.online)
    Text(text, style = Type.title, color = Flow.ink)
}

/** What an alert looks like. */
@Composable
private fun ExampleNotification() {
    val shape = RoundedCornerShape(22.dp)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(Flow.surface)
            .border(1.dp, Flow.amberBorder, shape)
            .padding(16.dp)
            .clearAndSetSemantics { contentDescription = "Example notification from SmoothFlow: Faster login, bob asks, Redis or memory?" },
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            val small = RoundedCornerShape(7.dp)
            Box(Modifier.size(28.dp).clip(small).background(Flow.surfaceElevated).border(1.dp, Flow.borderStrong, small), Alignment.Center) { StateIndicator(Indicator.ASK) }
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("SmoothFlow", Modifier.weight(1f), style = Type.section, color = Flow.ink)
                    Text("now", style = Type.micro, color = Flow.faint)
                }
                Text("Faster login · bob asks", style = Type.label.copy(fontWeight = FontWeight.SemiBold), color = Flow.ink)
            }
        }
        Text("Redis or memory?", Modifier.padding(start = 36.dp), style = Type.callout, color = Flow.muted)
    }
}

@Composable
private fun ConnectStep(graph: FlowGraph, onScan: () -> Unit, onOther: () -> Unit, onDone: () -> Unit) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    val settings by graph.settings.settings.collectAsStateWithLifecycle()
    val pairing by graph.client.pairing.collectAsStateWithLifecycle()
    Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Heading("Connect to your Mac", WHERE)
        when {
            pairing.isPairing -> FlowCard { Busy("Connecting to your Mac…") }
            settings.tailnetMac != null || state.connection == FlowConnection.Connected -> FlowCard {
                val label = pairing.current?.daemonLabel?.ifEmpty { null } ?: state.daemon?.machineLabel?.ifEmpty { null }
                Yes("Connected to ${label ?: "your Mac"}")
                Spacer(Modifier.height(12.dp))
                PrimaryButton("Done", onDone, Modifier.fillMaxWidth().testTag("setup.connect.done"))
            }
            else -> {
                NearbyMacsCard(graph.finder)
                FlowCard {
                    Text("Or scan the code", style = Type.title, color = Flow.ink)
                    Text(TAILSCALE, style = Type.caption, color = Flow.muted)
                    Spacer(Modifier.height(8.dp))
                    SecondaryButton("Scan the code", onScan, Modifier.fillMaxWidth().testTag("setup.connect.scan"))
                }
                QuietButton("Other ways", onOther, Modifier.fillMaxWidth().testTag("setup.connect.other"))
            }
        }
    }
}

@Composable
fun showsNotificationsOff(graph: FlowGraph): Boolean {
    val status by graph.notifications.status.collectAsStateWithLifecycle()
    val settings by graph.settings.settings.collectAsStateWithLifecycle()
    return status.hasChecked && !status.isAllowed && !settings.notificationsLineDismissed
}

/** A quiet line on Home while notifications are off. */
@Composable
fun NotificationsOffLine(graph: FlowGraph, modifier: Modifier = Modifier) {
    val turnOn = rememberTurnOnNotifications(graph)
    FlowCard(modifier.testTag("home.notifications.banner"), padding = 0.dp) {
        Row(Modifier.padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Default.NotificationsOff, null, Modifier.size(18.dp), tint = Flow.muted)
            Text("Notifications are off", Modifier.weight(1f).padding(start = 8.dp), style = Type.callout, color = Flow.muted)
            QuietButton("Turn on", turnOn, Modifier.testTag("home.notifications.turnOn"), color = Flow.ink)
            IconButton({ graph.scope.launch { graph.settings.update { it.copy(notificationsLineDismissed = true) } } }, Modifier.testTag("home.notifications.dismiss")) {
                Icon(Icons.Default.Close, "Dismiss notification reminder", Modifier.size(16.dp), tint = Flow.faint)
            }
        }
    }
}
