package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.flow.FlowConnection
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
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
    @Serializable data class OfFolder(val root: String) : HomeRoute
    @Serializable data class OfProject(val root: String, val id: String) : HomeRoute
    @Serializable data class OfAgent(val name: String, val terminal: Boolean = false) : HomeRoute

    /** A pearl that the board may not list. */
    @Serializable data class OfPearl(val root: String, val id: String, val title: String, val isFinished: Boolean) : HomeRoute
    @Serializable data object Search : HomeRoute

    /** Every pearl in 3D. */
    @Serializable data object Pearls : HomeRoute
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
    val outside by graph.outsidePairing.link.collectAsStateWithLifecycle()
    val approvalLink by graph.pendingApprovalLink.collectAsStateWithLifecycle()
    val state by graph.store.state.collectAsStateWithLifecycle()
    val settings by graph.settings.settings.collectAsStateWithLifecycle()

    LaunchedEffect(Unit) {
        graph.settings.ready()
        val now = graph.settings.value
        if (!now.setupDone && now.tailnetMac == null) showSetup = true
        ready = true
    }
    LaunchedEffect(pending) {
        pending?.let {
            showConnect = false
            pages.show(HomeRoute.Session(it))
            graph.pendingSessionId.value = null
        }
    }
    LaunchedEffect(approvalLink) {
        if (approvalLink != null) {
            showConnect = false
            showSetup = false
            showPair = false
            graph.outsidePairing.drop()
        }
    }
    val isOffline = state.connection is FlowConnection.Offline
    LaunchedEffect(ready, isOffline, settings.useMock, settings.tailnetMac, showSetup) {
        // Without a Mac there is nothing else to do here.
        if (ready && isOffline && !settings.useMock && settings.tailnetMac == null && !showSetup && !showPair) showConnect = true
    }
    // Projects and agents are fresh on every page, for as long as the app is in front.
    val isConnected = state.connection == FlowConnection.Connected
    WhileSeen(isConnected) { if (isConnected) graph.board.follow() }
    val approvals = graph.approvals
    LaunchedEffect(Unit) { approvals.read() }
    WhileSeen(isConnected, approvals.mac?.blob) { if (isConnected) approvals.follow() }
    LaunchedEffect(showConnect, showSetup) { if (!showConnect && !showSetup) graph.finder.stop() }

    val hasPearls = HomeRoute.Pearls in pages.stack
    LaunchedEffect(hasPearls) { if (!hasPearls) graph.space = null }

    val askOutside: @Composable () -> Unit = {
        outside?.let { link ->
            key(link) {
                AskToPair(
                    link,
                    replaces = settings.tailnetMac != null,
                    onConnect = {
                        if (graph.outsidePairing.connect(link)) {
                            showConnect = false
                            showSetup = false
                            showPair = true
                        }
                    },
                    onCancel = graph.outsidePairing::drop,
                )
            }
        }
    }
    val held = rememberSaveableStateHolder()
    Surface(Modifier.fillMaxSize(), color = Flow.ground) {
        if (!ready) return@Surface
        if (showSetup) {
            SetupFlow(graph) { showSetup = false }
            askOutside()
            return@Surface
        }
        graph.watched?.let {
            MacScreenView(it, graph::unwatch)
            return@Surface
        }
        BackHandler(pages.stack.isNotEmpty()) { pages.back() }
        val top = pages.stack.lastOrNull()
        // Beneath the page, not over it: Home has its own buttons at the bottom.
        Column(Modifier.fillMaxSize()) {
            val hasLater = approvals.waiting.isNotEmpty() && approvals.shown == null
            val below = WindowInsets.navigationBars.union(WindowInsets.ime).only(WindowInsetsSides.Bottom)
            Box(Modifier.weight(1f).then(if (hasLater) Modifier.consumeWindowInsets(below) else Modifier)) {
                held.SaveableStateProvider("${pages.stack.size}:$top") {
                    when (top) {
                        null -> SessionsScreen(graph, onOpen = pages::open, onConnect = { showConnect = true })
                        is HomeRoute.Session -> SessionScreen(graph, top.id, pages::back)
                        is HomeRoute.OfFolder -> FolderScreen(graph, top.root, pages::open, pages::back)
                        is HomeRoute.OfProject -> ProjectScreen(graph, top.root, top.id, null, pages::open, pages::back)
                        is HomeRoute.OfAgent -> AgentScreen(graph, top.name, top.terminal, pages::open, pages::back)
                        is HomeRoute.OfPearl -> ProjectScreen(graph, top.root, top.id, top, pages::open, pages::back)
                        HomeRoute.Pearls -> PearlsScreen(graph, pages::open, pages::back)
                        HomeRoute.Search -> SearchScreen(graph, pages::open, pages::back)
                    }
                }
            }
            if (hasLater) SignInLater(approvals, Modifier.windowInsetsPadding(below))
        }
        // The question comes alone: another sheet could open over it.
        if (showConnect && outside == null) ConnectSheet(graph, onSetup = { showConnect = false; showSetup = true }, onDismiss = { showConnect = false })
        if (showPair && outside == null) PairSheet(graph) { showPair = false }
        askOutside()
        approvalLink?.let { ConnectApprovals(graph, it) { graph.pendingApprovalLink.value = null } }
        // Not over another sheet: it comes right after.
        approvals.shown?.takeIf { openSheets == 0 }?.let { asked -> key(asked.id) { SignInQuestion(graph, asked) } }
    }
}
