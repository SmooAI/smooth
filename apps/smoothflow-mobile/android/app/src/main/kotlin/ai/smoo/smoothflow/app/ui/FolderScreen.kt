package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.Board
import ai.smoo.smoothflow.app.board.FolderBrief
import ai.smoo.smoothflow.app.board.Outcome
import ai.smoo.smoothflow.app.board.WorkName
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.outlined.AccountTree
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Merge
import androidx.compose.material.icons.outlined.PictureAsPdf
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.TableChart
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

private const val FILES_LISTED = 5

/**
 * One folder: what it is, where things stand, who works there, the files they made, its projects
 * and the tasks somebody has started.
 */
@Composable
fun FolderScreen(graph: FlowGraph, root: String, onOpen: (HomeRoute) -> Unit, onBack: () -> Unit) {
    val state by graph.board.state.collectAsStateWithLifecycle()
    val board = state.board
    val folder = remember(board, root) { board?.folders(withUnused = true)?.firstOrNull { it.root == root } }
    val brief = state.folders[root]
    var starts by rememberSaveable { mutableStateOf(false) }
    var showsClosed by rememberSaveable { mutableStateOf(false) }
    var showsOlder by rememberSaveable { mutableStateOf(false) }
    var showsFiles by rememberSaveable { mutableStateOf(false) }
    var fetching by remember { mutableStateOf<String?>(null) }
    var refusal by remember { mutableStateOf<String?>(null) }
    var shown by remember { mutableStateOf<ShownFile?>(null) }
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val context = LocalContext.current

    WhileSeen(root) { graph.board.followFolder(root) }

    fun open(file: FolderBrief.File) {
        fetching = file.path
        refusal = null
        // Not in the app's scope: whoever leaves the page doesn't want the file any more.
        scope.launch {
            when (val got = graph.board.file(file.path, root)) {
                is Outcome.Done -> ShownFile.keep(context, file, got.value).fold({ shown = it }, { refusal = "Couldn't open ${file.title}: ${it.localizedMessage}" })
                is Outcome.Failed -> refusal = got.text
            }
            fetching = null
        }
    }

    shown?.let {
        BackHandler { shown = null }
        FileViewer(it) { shown = null }
        return
    }

    Column(Modifier.fillMaxSize().background(Flow.ground).safeDrawingPadding()) {
        TopBar(if (list.isPastHeading()) folder?.name.orEmpty() else "", onBack)
        LazyColumn(Modifier.fillMaxSize().testTag("folder.page"), list, PaddingValues(bottom = 8.dp)) {
            if (folder == null) {
                item("gone") { if (board == null) Busy("Reading…", Modifier.onPage()) else Note("This folder is not on your Mac's board any more.", Modifier.onPage()) }
                return@LazyColumn
            }
            val listed = folder.listedGoals()
            val older = folder.goals - listed.toSet()
            val work = folder.recentWork()
            val closed = board!!.closedAgents().filter { it.root == root }
            item("header") {
                Column(Modifier.onPage(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(folder.name, Modifier.testTag("folder.title").semantics { heading() }, style = Type.pageTitle, color = Flow.ink)
                    val last = folder.lastActive()
                    if (last.isNotEmpty()) Text("Last worked in: $last", style = Type.caption, color = Flow.muted)
                    if (!brief?.about.isNullOrEmpty()) Note(brief!!.about, Modifier.padding(top = 4.dp).testTag("folder.about"))
                }
            }
            if (brief != null && (brief.branch != null || brief.site != null)) item("chips") { FolderChips(brief) }
            item("start") { PrimaryButton("Start an agent here", { starts = true }, Modifier.onPage().testTag("folder.start")) }
            brief?.stands?.let {
                title("Where things stand")
                item("stands") { StandCard(it, Modifier.onPage()) }
            }
            if (folder.agents.isNotEmpty()) {
                title("Agents")
                items(folder.agents) { Box(Modifier.onPage()) { AgentSummaryRow(graph, it, onOpen) } }
            }
            if (closed.isNotEmpty()) {
                title("Closed agents")
                items(closed.take(Board.CLOSED_LISTED)) { Box(Modifier.onPage()) { AgentSummaryRow(graph, it, onOpen) } }
                val more = closed.drop(Board.CLOSED_LISTED)
                if (more.isNotEmpty()) {
                    item("closed") { Box(Modifier.onPage()) { FoldLine("Older closed agents", more.size, showsClosed, "folder.closed") { showsClosed = !showsClosed } } }
                    if (showsClosed) items(more) { Box(Modifier.onPage()) { AgentSummaryRow(graph, it, onOpen) } }
                }
            }
            val files = brief?.files.orEmpty()
            if (files.isNotEmpty()) {
                title("Files")
                refusal?.let { item("refusal") { InlineError(it, Modifier.onPage(), "folder.refusal") { refusal = null } } }
                item("files") {
                    FlowCard(Modifier.onPage(), padding = 0.dp) {
                        (if (showsFiles) files else files.take(FILES_LISTED)).forEachIndexed { i, file ->
                            if (i > 0) Hairline()
                            FileRow(file, busy = fetching == file.path, enabled = fetching == null) { open(file) }
                        }
                    }
                }
                if (files.size > FILES_LISTED && !showsFiles) item("all") { SecondaryButton("Show all ${files.size} files", { showsFiles = true }, Modifier.onPage().testTag("folder.files.all")) }
            }
            if (listed.isNotEmpty()) {
                title("Projects")
                items(listed) { Box(Modifier.onPage()) { ProjectSummaryCard(it, onOpen) } }
            }
            if (work.isNotEmpty()) {
                title("Started tasks")
                items(work) { TaskLink(it, Modifier.onPage()) { onOpen(HomeRoute.OfPearl(root, it.id, it.title, isFinished = false)) } }
            }
            if (!brief?.commits.isNullOrEmpty()) {
                title("Recent commits")
                item("commits") { CommitList(brief!!.commits, Modifier.onPage()) }
            }
            if (older.isNotEmpty()) {
                item("older") { Box(Modifier.onPage()) { FoldLine("Older projects", older.size, showsOlder, "folder.older") { showsOlder = !showsOlder } } }
                if (showsOlder) items(older) { Box(Modifier.onPage()) { ProjectSummaryCard(it, onOpen) } }
            }
        }
    }
    if (starts) StartSheet(graph, root, onOpen) { starts = false }
}

private fun LazyListScope.title(text: String) = item("title:$text") {
    Text(text, Modifier.padding(horizontal = 16.dp).padding(top = 4.dp, bottom = 8.dp).semantics { heading() }, style = Type.title, color = Flow.ink)
}

/** Branch, changes, pull request and repository, as far as there are any. */
@Composable
private fun FolderChips(brief: FolderBrief) {
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        brief.branch?.let { FolderChip(Icons.Outlined.AccountTree, it) }
        brief.changes?.let { FolderChip(Icons.Default.Edit, it) }
        val pull = brief.pull
        if (pull != null) brief.pullSite?.let { FolderChip(Icons.Outlined.Merge, pull.label, Modifier.testTag("folder.pull"), it, "Pull request ${pull.label}, ${pull.title}") }
        brief.site?.let { FolderChip(Icons.Default.Link, brief.siteName.orEmpty(), link = it) }
    }
}

@Composable
private fun FolderChip(icon: ImageVector, text: String, modifier: Modifier = Modifier, link: String? = null, says: String = text) {
    val context = LocalContext.current
    val tap = if (link == null) Modifier else Modifier.clickable(role = Role.Button) { runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link))) } }
    Row(
        modifier.semantics(mergeDescendants = true) { contentDescription = says }.heightIn(min = Flow.touch).padding(vertical = 7.dp).clip(CircleShape).background(Flow.surface).border(1.dp, Flow.border, CircleShape).then(tap).padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(14.dp), tint = Flow.muted)
        Text(text, style = Type.caption.copy(textDecoration = if (link == null) null else TextDecoration.Underline), color = Flow.ink, maxLines = 1)
    }
}

@Composable
private fun StandCard(stand: FolderBrief.Stand, modifier: Modifier) {
    FlowCard(modifier.testTag("folder.stands")) {
        MarkdownText(stand.text)
        if (!stand.next.isNullOrEmpty()) {
            Text("Next", Modifier.padding(top = 8.dp, bottom = 2.dp), style = Type.label, color = Flow.muted)
            MarkdownText(stand.next)
        }
        Text(stand.source, Modifier.padding(top = 8.dp), style = Type.caption, color = Flow.muted)
    }
}

@Composable
private fun FileRow(file: FolderBrief.File, busy: Boolean, enabled: Boolean, onOpen: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().testTag("folder.file.${file.title}").clickable(enabled = enabled, onClick = onOpen).heightIn(min = Flow.touch).padding(horizontal = 12.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(fileIcon(file.kind), null, Modifier.size(22.dp), tint = Flow.muted)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(file.title, style = Type.callout, color = Flow.ink, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            Text(file.source, style = Type.caption, color = Flow.muted, maxLines = 1, overflow = TextOverflow.StartEllipsis)
        }
        if (busy) AuroraSpinner(color = Flow.ink)
    }
}

private fun fileIcon(kind: String): ImageVector = when (kind) {
    "md" -> Icons.Outlined.Description
    "pdf" -> Icons.Outlined.PictureAsPdf
    "html" -> Icons.Outlined.Public
    "csv" -> Icons.Outlined.TableChart
    else -> Icons.Outlined.Image
}

@Composable
private fun TaskLink(card: Board.Card, modifier: Modifier, onOpen: () -> Unit) {
    val who = card.who?.takeIf { it.isLive }
    FlowCard(modifier.testTag("folder.task.${card.id}"), padding = 12.dp, onClick = onOpen) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            StateIndicator(if (who != null) Indicator.ON else Indicator.QUIET)
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(WorkName.of(card.title), style = Type.callout, color = Flow.ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(who?.name ?: "Nobody on this now", style = Type.caption, color = Flow.muted)
            }
        }
    }
}

@Composable
private fun CommitList(commits: List<FolderBrief.Commit>, modifier: Modifier) {
    FlowCard(modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            commits.forEach { c ->
                Column(Modifier.semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(c.title, style = Type.callout, color = Flow.ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Text(c.source, style = Type.caption, color = Flow.muted)
                }
            }
        }
    }
}
