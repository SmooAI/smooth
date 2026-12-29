package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.flow.FlowConnection
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Modifier
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

/** What can be opened from Home. */
@Serializable
sealed interface HomeRoute {
    @Serializable data class Session(val id: String) : HomeRoute
}

/** The pages opened over Home, the last one on top. */
class Pages(first: List<HomeRoute> = emptyList()) {
    var stack by mutableStateOf(first)
        private set

    fun open(route: HomeRoute) {
        if (stack.lastOrNull() != route) stack = stack + route
    }

    fun back() {
        stack = stack.dropLast(1)
    }

    /** Only this one over Home: from a notification or a link. */
    fun show(route: HomeRoute) {
        stack = listOf(route)
    }

    companion object {
        val Saver = Saver<Pages, String>({ Json.encodeToString(it.stack) }, { Pages(Json.decodeFromString(it)) })
    }
}

@Composable
fun App(graph: FlowGraph) {
    val pages = rememberSaveable(saver = Pages.Saver) { Pages() }
    var showConnect by rememberSaveable { mutableStateOf(false) }
    var showPair by rememberSaveable { mutableStateOf(false) }
    var showSetup by rememberSaveable { mutableStateOf(false) }
    var ready by remember { mutableStateOf(false) }
    val pending by graph.pendingSessionId.collectAsStateWithLifecycle()
    val pendingPair by graph.pendingPairingLink.collectAsStateWithLifecycle()
    val state by graph.store.state.collectAsStateWithLifecycle()
    val settings by graph.settings.settings.collectAsStateWithLifecycle()

    LaunchedEffect(Unit) {
        graph.settings.ready()
        val now = graph.settings.value
        if (!now.setupDone && now.tailnetMac == null && graph.pendingPairingLink.value == null) showSetup = true
        ready = true
    }
    LaunchedEffect(pending) {
        pending?.let {
            showConnect = false
            pages.show(HomeRoute.Session(it))
            graph.pendingSessionId.value = null
        }
    }
    LaunchedEffect(pendingPair) {
        if (pendingPair != null) {
            showConnect = false
            showSetup = false
            showPair = true
        }
    }
    val isOffline = state.connection is FlowConnection.Offline
    LaunchedEffect(ready, isOffline, settings.useMock, settings.tailnetMac, showSetup) {
        // Without a Mac there is nothing else to do here.
        if (ready && isOffline && !settings.useMock && settings.tailnetMac == null && !showSetup && !showPair) showConnect = true
    }
    LaunchedEffect(showConnect, showSetup) { if (!showConnect && !showSetup) graph.finder.stop() }

    val held = rememberSaveableStateHolder()
    Surface(Modifier.fillMaxSize(), color = Flow.ground) {
        if (!ready) return@Surface
        if (showSetup) {
            SetupFlow(graph) { showSetup = false }
            return@Surface
        }
        BackHandler(pages.stack.isNotEmpty()) { pages.back() }
        val top = pages.stack.lastOrNull()
        held.SaveableStateProvider("${pages.stack.size}:$top") {
            when (top) {
                null -> SessionsScreen(graph, onOpen = pages::open, onConnect = { showConnect = true })
                is HomeRoute.Session -> SessionScreen(graph, top.id, pages::back)
            }
        }
        if (showConnect) ConnectSheet(graph, onSetup = { showConnect = false; showSetup = true }, onDismiss = { showConnect = false })
        if (showPair) {
            PairSheet(graph, pendingPair) {
                showPair = false
                graph.pendingPairingLink.value = null
            }
        }
    }
}
