package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.flow.FlowConnection
import ai.smoo.smoothflow.app.flow.MacFinder
import ai.smoo.smoothflow.app.flow.NearbyMacsState
import android.Manifest
import android.content.Context
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

/**
 * Connect to your Mac: tap it nearby or scan its code, over Tailscale. Notifications below, and
 * the mock server at the very end.
 */
@Composable
fun ConnectSheet(graph: FlowGraph, onSetup: (() -> Unit)? = null, onDismiss: () -> Unit) {
    val settings by graph.settings.settings.collectAsStateWithLifecycle()
    var useMock by rememberSaveable { mutableStateOf(settings.useMock) }
    var mockUrl by rememberSaveable { mutableStateOf(settings.mockUrl) }
    var pairing by rememberSaveable { mutableStateOf(false) }

    fun close(dial: Boolean) {
        val changed = useMock != settings.useMock || mockUrl != settings.mockUrl
        if (dial || changed || graph.store.value.connection is FlowConnection.Offline) {
            graph.scope.launch {
                graph.settings.update { it.copy(useMock = useMock, mockUrl = mockUrl.trim()) }
                graph.client.reconnect()
            }
        }
        onDismiss()
    }

    FlowSheet(onDismiss = { close(dial = false) }) {
        if (pairing) {
            BackHandler { pairing = false }
            TopBar("Pair a Mac", onBack = { pairing = false })
            PairPage(graph)
        } else {
            TopBar("Connect", onBack = null) {
                QuietButton("Done", { close(dial = true) }, Modifier.testTag("connect.done"), color = Flow.ink)
            }
            Column(
                Modifier.fillMaxSize().verticalScroll(rememberScrollState()).imePadding().padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                YourMac(graph, onPair = { pairing = true })
                if (graph.approvals.isPossible) ApprovalsCard(graph)
                NotificationsSection(graph, onSetup?.let { setup -> { onDismiss(); setup() } })
                Developer(useMock, { useMock = it }, mockUrl, { mockUrl = it })
            }
        }
    }
}

@Composable
private fun YourMac(graph: FlowGraph, onPair: () -> Unit) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    val settings by graph.settings.settings.collectAsStateWithLifecycle()
    val pairing by graph.client.pairing.collectAsStateWithLifecycle()
    val paired by graph.client.paired.collectAsStateWithLifecycle()
    val connected = state.connection == FlowConnection.Connected
    val mac = settings.tailnetMac
    val label = pairing.current?.daemonLabel ?: paired.firstOrNull { it.daemonDevice == mac?.device }?.daemonLabel

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SectionHeader("Your Mac")
        val offline = state.connection as? FlowConnection.Offline
        if (offline != null && !pairing.isPairing && !settings.useMock) {
            Text(offline.reason, Modifier.testTag("connect.why"), style = Type.callout, color = Flow.ink)
        }
        if (mac == null && !pairing.isPairing) NearbyMacsCard(graph.finder)
        FlowCard {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                when {
                    pairing.isPairing -> Busy("Connecting to ${pairing.waitingFor?.ifEmpty { null } ?: "your Mac"}…")
                    mac != null -> {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                            LockIcon(pairing.encrypted)
                            Column {
                                Text(label ?: mac.device, style = Type.title, color = Flow.ink)
                                Text(if (connected) "Connected · encrypted" else "Paired over Tailscale", style = Type.caption, color = if (connected) Flow.online else Flow.muted)
                            }
                        }
                        Text(TAILSCALE, style = Type.caption, color = Flow.muted)
                    }
                    else -> Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(WHERE, style = Type.callout.copy(fontWeight = FontWeight.Medium), color = Flow.ink)
                        Text(TAILSCALE, style = Type.caption, color = Flow.muted)
                    }
                }
                SecondaryButton(if (mac == null) "Scan the code" else "Manage paired Macs", onPair, Modifier.fillMaxWidth().testTag("connect.pair"), icon = Icons.Default.QrCodeScanner)
                val current = pairing.current
                if (current != null && mac == null) {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                        LockIcon(pairing.encrypted)
                        Text(
                            if (pairing.encrypted) "Encrypted with ${current.daemonLabel}" else "Paired with ${current.daemonLabel} — opening…",
                            style = Type.caption,
                            color = if (pairing.encrypted) Flow.online else Flow.muted,
                        )
                    }
                }
            }
        }
    }
}

internal const val WHERE = "On your Mac: Settings, Phones, Pair a phone."
internal const val TAILSCALE = "Tailscale must be on, on both devices."

@Composable
internal fun LockIcon(locked: Boolean) = Icon(if (locked) Icons.Default.Lock else Icons.Default.LockOpen, null, Modifier.size(18.dp), tint = if (locked) Flow.online else Flow.muted)

@Composable
internal fun Busy(text: String, modifier: Modifier = Modifier) =
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        AuroraSpinner(color = Flow.ink)
        Text(text, style = Type.callout, color = Flow.ink)
    }

/** Macs that have Settings, Phones open: tap one, compare the number, click Allow there. */
@Composable
fun NearbyMacsCard(finder: MacFinder) {
    val state by finder.state.collectAsStateWithLifecycle()
    NearbyMacsCard(state, onStart = finder::start, onPick = finder::ask)
}

@Composable
internal fun NearbyMacsCard(state: NearbyMacsState, onStart: () -> Unit, onPick: (ai.smoo.smoothflow.app.flow.NearbyMac) -> Unit) = FlowCard {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Macs nearby", Modifier.weight(1f), style = Type.title, color = Flow.ink)
            if (state is NearbyMacsState.Searching) AuroraSpinner(color = Flow.ink)
        }
        when (state) {
            NearbyMacsState.Idle -> {
                Text("SmoothFlow looks for your Mac so you can tap it to connect.", style = Type.callout, color = Flow.muted)
                PrimaryButton("Find my Mac", onStart, Modifier.fillMaxWidth().testTag("nearby.search"))
            }
            is NearbyMacsState.Searching -> if (state.macs.isEmpty()) {
                Text("On your Mac, open SmoothFlow, then Settings, Phones, and leave it open. Your Mac shows up here.", Modifier.testTag("nearby.empty"), style = Type.callout, color = Flow.muted)
            } else {
                state.macs.forEach { mac ->
                    val shape = RoundedCornerShape(8.dp)
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .heightIn(min = Flow.touch)
                            .clip(shape)
                            .background(Flow.surfaceElevated)
                            .border(1.dp, Flow.border, shape)
                            .clickable { onPick(mac) }
                            .padding(horizontal = 12.dp)
                            .testTag("nearby.mac.${mac.name}"),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Default.LaptopMac, null, Modifier.size(20.dp), tint = Flow.ink)
                        Text(mac.name, Modifier.weight(1f), style = Type.title, color = Flow.ink)
                        Icon(Icons.Default.ChevronRight, null, Modifier.size(18.dp), tint = Flow.faint)
                    }
                }
                Text("On your Mac, open Settings, Phones.", style = Type.caption, color = Flow.faint)
            }
            is NearbyMacsState.Confirming -> {
                val shape = RoundedCornerShape(12.dp)
                Text(
                    state.code,
                    Modifier
                        .fillMaxWidth()
                        .clip(shape)
                        .background(Flow.fieldGround)
                        .border(1.dp, Flow.borderStrong, shape)
                        .padding(vertical = 12.dp)
                        .testTag("nearby.code")
                        .semantics { contentDescription = "Confirmation code ${state.code}" },
                    style = Type.monoBody.copy(fontSize = 34.sp, lineHeight = 41.sp, letterSpacing = 4.sp, fontWeight = FontWeight.Bold),
                    color = Flow.ink,
                    textAlign = TextAlign.Center,
                )
                Text(
                    "Check that ${state.mac.name} shows the same number, then click Allow there.",
                    Modifier.fillMaxWidth(),
                    style = Type.callout,
                    color = Flow.muted,
                    textAlign = TextAlign.Center,
                )
                SecondaryButton("Cancel", onStart, Modifier.fillMaxWidth().testTag("nearby.cancel"))
            }
            is NearbyMacsState.Failed -> {
                Text(state.why, Modifier.testTag("nearby.error"), style = Type.callout, color = Flow.ink)
                PrimaryButton("Try again", onStart, Modifier.fillMaxWidth().testTag("nearby.retry"))
            }
        }
    }
}

/** What "Turn on" does: Android's own question, or its settings once the person has said no. */
@Composable
fun rememberTurnOnNotifications(graph: FlowGraph): () -> Unit {
    val context = LocalContext.current
    val settings by graph.settings.settings.collectAsStateWithLifecycle()
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { graph.notifications.asked() }
    return {
        if (canAsk(settings.askedForNotifications)) ask.launch(Manifest.permission.POST_NOTIFICATIONS) else openNotificationSettings(graph, context)
    }
}

internal fun canAsk(asked: Boolean) = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !asked

internal fun openNotificationSettings(graph: FlowGraph, context: Context) {
    runCatching { context.startActivity(graph.notifications.settingsIntent()) }
}

@Composable
private fun NotificationsSection(graph: FlowGraph, onSetup: (() -> Unit)?) {
    val status by graph.notifications.status.collectAsStateWithLifecycle()
    val settings by graph.settings.settings.collectAsStateWithLifecycle()
    val turnOn = rememberTurnOnNotifications(graph)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SectionHeader("Notifications")
        FlowCard {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(if (status.isAllowed) Icons.Default.NotificationsActive else Icons.Default.NotificationsOff, null, Modifier.size(20.dp), tint = if (status.isAllowed) Flow.online else Flow.muted)
                Column {
                    Text(if (status.isAllowed) "Notifications are on" else "Notifications are off", style = Type.title, color = Flow.ink)
                    Text("While SmoothFlow is open in the background, it tells you when an agent pauses or asks a question.", style = Type.caption, color = Flow.muted)
                }
            }
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (status.isAllowed) {
                    SecondaryButton(if (status.testSent) "Sent" else "Send me one", graph.notifications::sendSample)
                } else {
                    SecondaryButton(if (canAsk(settings.askedForNotifications)) "Turn on" else "Open Settings", turnOn)
                }
                if (onSetup != null) SecondaryButton("Run setup", onSetup, Modifier.testTag("connect.setup"))
            }
        }
    }
}

@Composable
private fun Developer(useMock: Boolean, onUseMock: (Boolean) -> Unit, mockUrl: String, onMockUrl: (String) -> Unit) {
    var open by rememberSaveable { mutableStateOf(false) }
    Column {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = Flow.touch)
                .clickable { open = !open }
                .semantics { stateDescription = if (open) "expanded" else "collapsed" }
                .testTag("connect.developer"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SectionHeader("Developer", Modifier.weight(1f))
            Icon(if (open) Icons.Default.ExpandLess else Icons.Default.ExpandMore, null, tint = Flow.muted)
        }
        if (open) FlowCard {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Use mock server", Modifier.weight(1f), style = Type.callout, color = Flow.ink)
                Switch(
                    useMock,
                    onUseMock,
                    Modifier.testTag("connect.useMock").semantics { contentDescription = "Use mock server" },
                    colors = SwitchDefaults.colors(uncheckedTrackColor = Flow.surfaceElevated, uncheckedThumbColor = Flow.muted, uncheckedBorderColor = Flow.borderStrong),
                )
            }
            Spacer(Modifier.height(8.dp))
            FlowField(
                mockUrl, onMockUrl, "ws://host:8787/ws", Modifier.fillMaxWidth().testTag("connect.mockURL"),
                style = Type.monoBody, singleLine = true, keyboard = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
            )
            Spacer(Modifier.height(8.dp))
            Text("Local mock server (node server.mjs)", style = Type.caption, color = Flow.muted)
        }
    }
}
