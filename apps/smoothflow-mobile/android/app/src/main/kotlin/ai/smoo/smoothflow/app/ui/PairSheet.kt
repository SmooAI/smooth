package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.flow.OutsidePairing
import ai.smoo.smoothflow.app.flow.PairingLink
import ai.smoo.smoothflow.app.guard.GuardProblem
import ai.smoo.smoothflow.app.guard.PhoneApproval
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Error
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/** A link from outside the app: which Mac, and where. Its name is only what the sender says, so the address is as large. */
@Composable
fun AskToPair(link: PairingLink, replaces: Boolean, onConnect: () -> Unit, onCancel: () -> Unit) = FlowSheet(onCancel) {
    Column(Modifier.verticalScroll(rememberScrollState()).fillMaxWidth().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Connect to ${OutsidePairing.name(link)}?", Modifier.testTag("outside.title").semantics { heading() }, style = Type.heroTitle, color = Flow.ink)
            Text(OutsidePairing.host(link) ?: "The link doesn't say where it is.", Modifier.testTag("outside.host"), style = Type.heroTitle, color = Flow.ink)
        }
        Text(
            "A link from outside SmoothFlow asks for this. Connect only if you know this address." + if (replaces) " It takes the place of the Mac you use now." else "",
            style = Type.callout,
            color = Flow.muted,
        )
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            PrimaryButton("Connect", onConnect, Modifier.fillMaxWidth().testTag("outside.connect"))
            SecondaryButton("Cancel", onCancel, Modifier.fillMaxWidth().testTag("outside.cancel"))
        }
    }
}

/** Pair a Mac as a sheet of its own. */
@Composable
fun PairSheet(graph: FlowGraph, onDismiss: () -> Unit) = FlowSheet(onDismiss) {
    TopBar("Pair a Mac", onBack = null) { QuietButton("Close", onDismiss, Modifier.testTag("pair.close")) }
    PairPage(graph)
}

/** Scan the code from Settings, Phones on the Mac, or paste its link; and the Macs paired so far. */
@Composable
fun PairPage(graph: FlowGraph) {
    val context = LocalContext.current
    val client = graph.client
    val state by client.pairing.collectAsStateWithLifecycle()
    val paired by client.paired.collectAsStateWithLifecycle()
    var pasted by rememberSaveable { mutableStateOf("") }
    // A one-time code: sent once, also when the phone is turned meanwhile.
    var sent by rememberSaveable { mutableStateOf<String?>(null) }

    fun pair(text: String) {
        if (PhoneApproval.Link.looksLike(text)) {
            try {
                graph.pendingApprovalLink.value = PhoneApproval.Link.parse(text)
            } catch (e: GuardProblem) {
                client.say(e.text)
            }
            return
        }
        val link = runCatching { PairingLink.parse(text) }.getOrNull() ?: return client.say("That isn't a SmoothFlow pairing link.")
        if (sent == link.url && state.isPairing) return
        sent = link.url
        client.beginPairing(link)
    }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).imePadding().padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            SectionHeader("Scan the code")
            FlowCard(padding = 12.dp) {
                Text("Use your camera to scan the code shown on your Mac.", style = Type.callout, color = Flow.muted)
                Spacer(Modifier.height(12.dp))
                PrimaryButton(
                    "Scan the code",
                    {
                        val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
                        GmsBarcodeScanning.getClient(context, options).startScan()
                            .addOnSuccessListener { it.rawValue?.let(::pair) }
                            .addOnFailureListener { client.say("The scanner didn't open. Scan the code with the camera app, or paste its link below.") }
                    },
                    Modifier.fillMaxWidth().testTag("pair.camera.open"),
                    icon = Icons.Default.QrCodeScanner,
                )
                Spacer(Modifier.height(12.dp))
                Text(WHERE, style = Type.caption, color = Flow.muted)
                Text("$TAILSCALE Everything between you and your Mac is encrypted.", style = Type.caption, color = Flow.faint)
            }
        }
        if (state.isPairing) FlowCard { Busy("Waiting for ${state.waitingFor?.ifEmpty { null } ?: "your Mac"}…") }
        state.message?.let { message ->
            val ok = message.startsWith("Paired")
            FlowCard {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Icon(if (ok) Icons.Default.CheckCircle else Icons.Default.Error, null, Modifier.size(20.dp), tint = if (ok) Flow.online else Flow.danger)
                    Text(message, Modifier.testTag("pair.message"), style = Type.callout, color = Flow.ink)
                }
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            SectionHeader("Or paste the link")
            FlowCard {
                FlowField(
                    pasted, { pasted = it }, "smoothflow://pair?…", Modifier.fillMaxWidth().testTag("pair.link"),
                    style = Type.monoBody, singleLine = true, keyboard = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
                )
                Spacer(Modifier.height(12.dp))
                SecondaryButton("Pair", { pair(pasted) }, Modifier.fillMaxWidth().testTag("pair.submit"), enabled = (PairingLink.looksLike(pasted) || PhoneApproval.Link.looksLike(pasted)) && !state.isPairing)
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            SectionHeader("Paired Macs")
            FlowCard {
                if (paired.isEmpty()) Text("None yet.", style = Type.callout, color = Flow.muted)
                paired.forEachIndexed { i, p ->
                    if (i > 0) Hairline(Modifier.padding(vertical = 12.dp))
                    Row(Modifier.testTag("pair.row.${p.daemonDevice}"), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        LockIcon(state.encrypted && state.current?.daemonDevice == p.daemonDevice)
                        Column(Modifier.weight(1f)) {
                            Text(p.daemonLabel, style = Type.title, color = Flow.ink)
                            Text("${p.daemonDevice} · ${whenPaired(p.pairedAtMs)}", style = Type.caption, color = Flow.muted)
                        }
                        DestructiveButton("Forget", { client.unpair(p.daemonDevice) })
                    }
                }
            }
        }
    }
}

private val moment = DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT)

private fun whenPaired(at: Long): String = moment.format(Instant.ofEpochMilli(at).atZone(ZoneId.systemDefault()))
