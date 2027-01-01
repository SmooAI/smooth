package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.board.BoardStore
import ai.smoo.smoothflow.app.board.PhoneFiles
import ai.smoo.smoothflow.app.flow.FlowClient
import ai.smoo.smoothflow.app.flow.FlowStore
import ai.smoo.smoothflow.app.flow.MacFinder
import ai.smoo.smoothflow.app.flow.NearbyAnnouncements
import ai.smoo.smoothflow.app.flow.OutsidePairing
import ai.smoo.smoothflow.app.flow.str
import ai.smoo.smoothflow.app.guard.Approvals
import ai.smoo.smoothflow.app.guard.ChipKey
import ai.smoo.smoothflow.app.guard.FaceKey
import ai.smoo.smoothflow.app.guard.GuardProblem
import ai.smoo.smoothflow.app.guard.PhoneApproval
import ai.smoo.smoothflow.app.screen.MacAgents
import ai.smoo.smoothflow.app.screen.MacScreen
import ai.smoo.smoothflow.app.store.FlowSettings
import ai.smoo.smoothflow.app.store.FlowSettingsRepository
import ai.smoo.smoothflow.app.store.PairingRepository
import ai.smoo.smoothflow.app.store.SecureStore
import ai.smoo.smoothflow.app.ui.PearlSpace
import ai.smoo.smoothflow.app.ui.ShownFile
import android.app.Application
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject

/** Everything the app is made of, built once per process. */
@OptIn(ExperimentalCoroutinesApi::class)
class FlowGraph(app: Application) {
    /** One thing at a time: the connection, pairing and the search for Macs need no locks. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default.limitedParallelism(1))
    private val secure = SecureStore(app)
    val settings = FlowSettingsRepository(
        secure.text("settings"),
        FlowSettings(useMock = BuildConfig.DEBUG, mockUrl = BuildConfig.MOCK_URL),
        scope,
    )
    val pairings = PairingRepository(secure.text("pairings"))
    val store = FlowStore()
    val client = FlowClient(store, settings, pairings, scope, Build.MODEL.orEmpty(), onReset = { board.reset() }, onForget = { mac -> withContext(Dispatchers.Main.immediate) { MacScreen.forget(mac, screens, face) } })
    /** What the person set going, such as sending a message, isn't stopped by leaving the page. */
    val doing = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    /** The key that needs the person's finger or face; the tests put a pretended one here. */
    var face: FaceKey = ChipKey(app)
    /** The Macs that let this phone see their screen. */
    internal val screens = secure.text("screens")

    /** Sign-ins on the Mac that this phone may approve. */
    val approvals = Approvals({ face }, secure.text("approvals")) { client.askBoard("vault", it) }

    /** Agents that use the Mac's apps. */
    val macAgents = MacAgents { client.askBoard("agents", JsonObject(emptyMap())) }

    /** The Mac's screen, while it is looked at. */
    var watched by mutableStateOf<MacScreen?>(null)
        private set

    fun watch(atAgent: Boolean = false) {
        watched?.close()
        watched = screen().apply {
            goesToAgent = atAgent
            open()
        }
    }

    fun unwatch() {
        watched?.close()
        watched = null
    }

    /** For one time looking at it. */
    internal fun screen() = MacScreen(doing, settings.value.deviceId, settings.value.tailnetMac?.device ?: "mock", Build.MODEL.orEmpty(), face, screens) {
        val answer = client.reached { client.askBoard("screen", JsonObject(emptyMap())) }
        client.screenAddress((answer as? JsonObject)?.str("ticket") ?: throw GuardProblem("Update SmoothFlow here and on the Mac."))
    }

    /** The pearls in 3D, for as long as their page is open or beneath another one. */
    var space by mutableStateOf<PearlSpace?>(null)
    var hasSeenPearls = false

    private val attached = File(app.cacheDir, "attached")
    val board: BoardStore = BoardStore({ ask -> PhoneFiles(doing, attached, ask = ask) }, client::askBoard)
    val finder = MacFinder(
        scope,
        heard = NearbyAnnouncements(app)::heard,
        knock = { url, ticket, onNumber -> MacFinder.knock(url, ticket, settings.value.deviceId, Build.MODEL.orEmpty().ifBlank { "Android" }, onNumber = onNumber) },
        onLink = client::beginPairing,
    )
    val notifications = Notifications(app, settings, scope)

    /** Links that opened the app, waiting for their screen. */
    val outsidePairing = OutsidePairing(client::beginPairing)

    /** The code from the vault's window on the Mac (`smoothflow://approvals?…`). */
    val pendingApprovalLink = MutableStateFlow<PhoneApproval.Link?>(null)
    val pendingSessionId = MutableStateFlow<String?>(null)

    @Volatile private var onScreen = false

    fun start() {
        client.reconnect()
        scope.launch {
            var before = store.value
            store.state.collect { now ->
                if (!onScreen) Alert.between(before, now).forEach(notifications::post)
                before = now
            }
        }
    }

    fun appeared() {
        watched?.back()
        onScreen = true
        notifications.refresh()
        notifications.clear()
        client.wake()
    }

    fun disappeared() {
        watched?.left()
        onScreen = false
    }
}

class SmoothFlowApplication : Application() {
    lateinit var graph: FlowGraph
        private set

    override fun onCreate() {
        super.onCreate()
        graph = FlowGraph(this)
        graph.start()
        graph.scope.launch(Dispatchers.IO) {
            ShownFile.forgetAll(this@SmoothFlowApplication)
            listOf("attached", "camera").forEach { PhoneFiles.forgetOld(File(cacheDir, it)) }
        }
    }
}
