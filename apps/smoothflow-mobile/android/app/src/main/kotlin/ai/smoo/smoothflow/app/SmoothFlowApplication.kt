package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.board.BoardStore
import ai.smoo.smoothflow.app.board.PhoneFiles
import ai.smoo.smoothflow.app.flow.FlowClient
import ai.smoo.smoothflow.app.flow.FlowStore
import ai.smoo.smoothflow.app.flow.MacFinder
import ai.smoo.smoothflow.app.flow.NearbyAnnouncements
import ai.smoo.smoothflow.app.flow.PairingLink
import ai.smoo.smoothflow.app.store.FlowSettings
import ai.smoo.smoothflow.app.store.FlowSettingsRepository
import ai.smoo.smoothflow.app.store.PairingRepository
import ai.smoo.smoothflow.app.store.SecureStore
import ai.smoo.smoothflow.app.ui.ShownFile
import android.app.Application
import android.os.Build
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch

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
    val client = FlowClient(store, settings, pairings, scope, Build.MODEL.orEmpty(), onReset = { board.reset() })
    /** What the person set going, such as sending a message, isn't stopped by leaving the page. */
    val doing = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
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
    val pendingPairingLink = MutableStateFlow<PairingLink?>(null)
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
        onScreen = true
        notifications.refresh()
        notifications.clear()
        client.wake()
    }

    fun disappeared() {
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
