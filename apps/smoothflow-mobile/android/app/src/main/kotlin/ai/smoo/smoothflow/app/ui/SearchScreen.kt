package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.Board
import ai.smoo.smoothflow.app.board.BoardPlace
import ai.smoo.smoothflow.app.board.Outcome
import ai.smoo.smoothflow.app.board.Pearl
import ai.smoo.smoothflow.app.board.PearlFinder
import ai.smoo.smoothflow.app.board.SearchHits
import ai.smoo.smoothflow.app.board.WorkName
import ai.smoo.smoothflow.app.flow.FlowClientRules
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Cancel
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/**
 * One field for everything on the Mac: folders, projects, agents, sessions and pearls. Before
 * anything is typed it lists every project and agent, the most recent first.
 */
@Composable
fun SearchScreen(graph: FlowGraph, onOpen: (HomeRoute) -> Unit, onBack: () -> Unit) {
    val boardState by graph.board.state.collectAsStateWithLifecycle()
    val state by graph.store.state.collectAsStateWithLifecycle()
    val board = boardState.board
    var typed by rememberSaveable { mutableStateOf("") }
    var pearls by remember { mutableStateOf<PearlFinder?>(null) }
    var found by remember { mutableStateOf(emptyList<Pearl>()) }
    var problem by remember { mutableStateOf<String?>(null) }
    val words = remember(typed) { PearlFinder.words(typed) }
    val hits = remember(words, board, state.ordered) { SearchHits.of(words, board, state.ordered, state.home) }
    // A project that is listed above isn't listed again as a pearl.
    val others = if (words.isEmpty()) emptyList() else found.filter { p -> hits.projects.none { it.card.id == p.id } }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val list = rememberLazyListState()

    LaunchedEffect(Unit) { if (typed.isEmpty()) focus.requestFocus() }
    WhileSeen {
        while (pearls == null) {
            when (val got = graph.board.graph()) {
                is Outcome.Done -> pearls = withContext(Dispatchers.Default) { PearlFinder(got.value) }
                is Outcome.Failed -> {
                    problem = got.text
                    delay(5.seconds)
                }
            }
        }
    }
    LaunchedEffect(words, pearls) { found = pearls?.let { p -> withContext(Dispatchers.Default) { p.find(typed) } }.orEmpty() }
    LaunchedEffect(list.isScrollInProgress) { if (list.isScrollInProgress) keyboard?.hide() }

    Column(Modifier.fillMaxSize().background(Flow.ground).safeDrawingPadding()) {
        TopBar("Search", onBack)
        Row(
            Modifier.padding(horizontal = 16.dp, vertical = 8.dp).fillMaxWidth().heightIn(min = Flow.touch).clip(CircleShape).background(Flow.fieldGround).border(1.dp, Flow.borderStrong, CircleShape).padding(start = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(Icons.Default.Search, null, Modifier.size(20.dp), tint = Flow.muted)
            BasicTextField(
                typed, { typed = it },
                Modifier.weight(1f).focusRequester(focus).testTag("search.field"),
                textStyle = Type.callout.copy(color = Flow.ink),
                singleLine = true,
                keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() }),
                cursorBrush = SolidColor(Flow.coral),
                decorationBox = { inner ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (typed.isEmpty()) Text("Projects, agents, sessions, pearls", style = Type.callout, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        inner()
                    }
                },
            )
            if (typed.isNotEmpty()) IconButton({ typed = ""; focus.requestFocus() }, Modifier.testTag("search.clear")) { Icon(Icons.Default.Cancel, "Clear", Modifier.size(20.dp), tint = Flow.faint) }
        }
        LazyColumn(Modifier.weight(1f).fillMaxWidth().testTag("search.list"), list, PaddingValues(bottom = 16.dp)) {
            section("Folders", hits.folders) { f -> HitRow("folder.${f.name}", Indicator.of(f), f.name, listOf(f.lastActive())) { onOpen(HomeRoute.OfFolder(f.root)) } }
            section("Projects", hits.projects) { p ->
                HitRow("project.${p.card.id}", Indicator.of(p), p.title, listOf(p.repo, if (p.card.isDone) "finished" else p.card.tasksDone, p.crew.joinToString(", ") { it.name })) { onOpen(HomeRoute.OfProject(p.root, p.card.id)) }
            }
            section("Agents", hits.agents) { a -> HitRow("agent.${a.name}", Indicator.of(a), a.name, listOf(a.runsOn, a.summary.ifEmpty { a.doing })) { onOpen(HomeRoute.OfAgent(a.name)) } }
            section("Sessions", hits.sessions) { s -> HitRow("session.${s.id}", null, FlowClientRules.tabTitle(s, state.home), listOf(FlowClientRules.projectName(s), s.kind)) { onOpen(HomeRoute.Session(s.id)) } }
            section("Pearls", others) { p -> HitRow("pearl.${p.id}", null, WorkName.of(p.title), listOf(p.project, p.id, p.statusName.lowercase())) { onOpen(route(p, pearls?.roots?.get(p.project).orEmpty(), board)) } }
            val nothing = hits.isEmpty && others.isEmpty()
            val note = when {
                words.isEmpty() -> if (nothing) "Type to search your Mac." else null
                pearls == null -> problem ?: "Reading your pearls…"
                nothing -> "Nothing matches “${typed.trim()}”."
                else -> null
            }
            if (note != null) item("note") { Note(note, Modifier.padding(horizontal = 16.dp, vertical = 16.dp).testTag("search.note")) }
        }
    }
}

/** A pearl's own page, or the one of the project or agent that has it. */
internal fun route(pearl: Pearl, root: String, board: Board?): HomeRoute = when (val place = board?.place(pearl.id)) {
    is BoardPlace.OfProject -> HomeRoute.OfProject(place.root, place.id)
    is BoardPlace.OfAgent -> HomeRoute.OfAgent(place.name)
    null -> HomeRoute.OfPearl(root, pearl.id, pearl.title, pearl.isFinished)
}

private fun <T> LazyListScope.section(name: String, hits: List<T>, row: @Composable (T) -> Unit) {
    if (hits.isEmpty()) return
    item("header:$name") { Text(name, Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp).semantics { heading() }, style = Type.label, color = Flow.muted) }
    items(hits) { row(it) }
}

@Composable
private fun HitRow(id: String, mark: Indicator?, title: String, about: List<String>, onOpen: () -> Unit) {
    Column(Modifier.testTag("search.$id").clickable(onClick = onOpen).padding(horizontal = 16.dp)) {
        Row(Modifier.fillMaxWidth().padding(vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            if (mark != null) StateIndicator(mark)
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, style = Type.title, color = Flow.ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(about.filter { it.isNotEmpty() }.joinToString(" · "), style = Type.caption, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        Hairline()
    }
}
