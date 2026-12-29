package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.flow.DiffBase
import ai.smoo.smoothflow.app.flow.DiffComment
import ai.smoo.smoothflow.app.flow.DiffFile
import ai.smoo.smoothflow.app.flow.DiffHunk
import ai.smoo.smoothflow.app.flow.DiffLine
import ai.smoo.smoothflow.app.flow.DiffLineKind
import ai.smoo.smoothflow.app.flow.DiffNotice
import ai.smoo.smoothflow.app.flow.DiffPayload
import ai.smoo.smoothflow.app.flow.DiffRules
import ai.smoo.smoothflow.app.flow.DiffStyle
import ai.smoo.smoothflow.app.flow.FlowStoreState
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.Circle
import androidx.compose.material.icons.outlined.ModeComment
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle

/*
 * The Diff tab (Client Spec §14): the engine's structured diff as a review tool for a phone. The
 * file list comes first (tree order, noise collapsed); a file opens as a unified diff with
 * per-hunk Revert (confirmed) and Stage / Unstage, and holding a line comments on it. The
 * comments go back to the agent as ONE message with "Send review". Lines wrap rather than scroll
 * sideways, so every action stays in one vertical scroll.
 */

/** Code is on the same dark ground in light and dark mode, like the iPhone's and the Mac's. */
internal object DiffPalette {
    val base = Color(0xFF1A1715)
    val mantle = Color(0xFF231F1C)
    val overlay0 = Color(0xFF857C72)
    val overlay2 = Color(0xFFA89F94)
    val text = Color(0xFFEFEAE2)
    val green = Color(0xFF58C08A)
    val red = Color(0xFFE5686B)
    private val mauve = Color(0xFFC98BD0)
    private val peach = Color(0xFFE0B25A)
    private val yellow = Color(0xFFF0C878)
    private val blue = Color(0xFF7C9FF0)
    private val sky = Color(0xFF78CFD1)
    private val lavender = Color(0xFF9DB8F6)
    private val pink = Color(0xFFDBA6E0)
    private val rosewater = Color(0xFFF7F3EC)

    fun line(kind: DiffLineKind): Color = when (kind) {
        DiffLineKind.ADD -> green.copy(alpha = 0.14f)
        DiffLineKind.DEL -> red.copy(alpha = 0.14f)
        DiffLineKind.CTX -> Color.Transparent
    }

    fun word(kind: DiffLineKind): Color = (if (kind == DiffLineKind.ADD) green else red).copy(alpha = 0.36f)

    /** The color for a token kind name, null for plain text. */
    fun token(name: String?): Color? = when (name) {
        "keyword" -> mauve
        "string" -> green
        "comment", "punctuation" -> overlay2
        "number", "constant" -> peach
        "function", "tag" -> blue
        "type", "attribute" -> yellow
        "variable" -> text
        "property" -> lavender
        "operator" -> sky
        "macro", "link" -> rosewater
        "escape" -> pink
        "heading" -> red
        else -> null
    }
}

private val code = Type.mono.copy(fontSize = 11.5.sp)

@Composable
private fun badgeColor(status: String): Color = when (status) {
    "added" -> Flow.added
    "deleted" -> Flow.danger
    "renamed", "copied" -> Flow.ink
    else -> Flow.muted
}

/** One line as an annotated string from the engine's spans. */
internal fun styledLine(l: DiffLine, legend: List<String>): AnnotatedString = buildAnnotatedString {
    for (run in DiffStyle.runs(l, legend)) {
        withStyle(SpanStyle(color = DiffPalette.token(run.token) ?: DiffPalette.text, background = if (run.word) DiffPalette.word(l.kind) else Color.Unspecified)) { append(run.text) }
    }
    if (l.truncated) withStyle(SpanStyle(color = DiffPalette.overlay0)) { append(" …") }
    if (l.noEol) withStyle(SpanStyle(color = DiffPalette.red)) { append(" ⏎̸") }
}

@Composable
private fun Counts(added: Int, deleted: Int) = Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
    Text("+$added", style = Type.mono, color = Flow.added)
    Text("−$deleted", style = Type.mono, color = Flow.danger)
}

@Composable
private fun IconAction(icon: ImageVector, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true) =
    IconButton(onClick, modifier.size(Flow.touch), enabled = enabled) { Icon(icon, label, Modifier.size(20.dp), tint = if (enabled) Flow.muted else Flow.faint.copy(alpha = 0.5f)) }

@Composable
internal fun DiffTab(graph: FlowGraph, sessionId: String) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    val base = state.diffBase(sessionId)
    val diff = state.diff(sessionId, base)
    val isShell = state.sessions[sessionId]?.kind == "shell"
    var openPath by rememberSaveable(sessionId) { mutableStateOf<String?>(null) }

    DisposableEffect(sessionId) {
        graph.client.diffAppeared(sessionId)
        onDispose { graph.client.diffDisappeared(sessionId) }
    }
    LaunchedEffect(sessionId, base) {
        if (graph.store.value.diff(sessionId, base) == null) graph.client.requestDiff(sessionId)
    }
    // A refresh can drop the open file (reverted away): fall back to the list.
    LaunchedEffect(diff?.files?.map { it.path }) {
        val p = openPath
        if (p != null && diff != null && diff.files.none { it.path == p }) openPath = null
    }
    BackHandler(openPath != null) { openPath = null }

    Column(Modifier.fillMaxSize().padding(top = 4.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        BasePicker(state, sessionId, base, onPick = { b ->
            openPath = null
            graph.store.setDiffBase(sessionId, b)
        }, onRefresh = { graph.client.requestDiff(sessionId) })
        state.diffNotices[sessionId]?.let { NoticeBanner(it) { graph.store.setDiffNotice(sessionId, null) } }
        Box(Modifier.weight(1f)) {
            val open = openPath?.let { p -> diff?.files?.indexOfFirst { it.path == p }?.takeIf { it >= 0 } }
            when {
                diff == null -> AuroraSpinner(Modifier.padding(16.dp), color = Flow.ink)
                open != null -> DiffFileView(graph, state, sessionId, diff, open, isShell) { openPath = it }
                else -> FileList(state, sessionId, diff) { openPath = it }
            }
        }
        if (!isShell && state.comments(sessionId).isNotEmpty()) ReviewBar(graph, state, sessionId, base)
    }
}

@Composable
private fun BasePicker(state: FlowStoreState, sessionId: String, base: DiffBase, onPick: (DiffBase) -> Unit, onRefresh: () -> Unit) {
    Row(Modifier.padding(end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()).padding(start = 16.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            DiffBase.entries.forEach { b ->
                val isOn = b == base
                val from = if (b == DiffBase.BRANCH) state.diff(sessionId, DiffBase.BRANCH)?.from?.label else null
                Box(
                    Modifier
                        .testTag("diff.base.${b.wire}")
                        .semantics { selected = isOn }
                        .heightIn(min = Flow.touch)
                        .padding(vertical = 8.dp)
                        .clip(CircleShape)
                        .background(if (isOn) Flow.ink else Flow.surfaceElevated)
                        .border(1.dp, if (isOn) Flow.ink else Flow.border, CircleShape)
                        .clickable(role = Role.Tab) { if (!isOn) onPick(b) }
                        .padding(horizontal = 12.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(DiffRules.baseLabel(b, from?.let(DiffRules::branchRef)), style = Type.caption.copy(fontWeight = if (isOn) FontWeight.SemiBold else FontWeight.Medium), color = if (isOn) Flow.ground else Flow.muted, maxLines = 1)
                }
            }
        }
        IconAction(Icons.Default.Refresh, "Refresh diff", onRefresh, Modifier.testTag("diff.refresh"))
    }
}

@Composable
private fun NoticeBanner(n: DiffNotice, onDismiss: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.padding(horizontal = 16.dp).fillMaxWidth().clip(shape).background(if (n.isError) Flow.dangerWash else Flow.surface).border(1.dp, if (n.isError) Flow.dangerBorder else Flow.border, shape).padding(start = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(n.text, Modifier.weight(1f).padding(vertical = 8.dp).testTag("diff.notice"), style = Type.callout, color = Flow.ink)
        IconAction(Icons.Default.Close, "Dismiss", onDismiss)
    }
}

@Composable
private fun FileList(state: FlowStoreState, sessionId: String, diff: DiffPayload, open: (String) -> Unit) {
    val links = LocalUriHandler.current
    val rows = remember(diff.files) { DiffRules.tree(diff.files.map { it.path }) }
    LazyColumn(Modifier.fillMaxSize().testTag("diff.files"), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        val pr = state.handoffs[sessionId]?.pr
        val url = pr?.url?.takeIf { it.startsWith("https://") }
        if (pr != null && url != null) {
            item {
                FlowCard(padding = 12.dp, onClick = { runCatching { links.openUri(url) } }) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("PR #${pr.number ?: 0}", style = Type.title, color = Flow.ink)
                        Text(pr.ci.orEmpty(), Modifier.weight(1f), style = Type.label, color = if (pr.ci == "green") Flow.online else Flow.danger)
                        Icon(Icons.AutoMirrored.Filled.OpenInNew, "Open in the browser", Modifier.size(18.dp), tint = Flow.muted)
                    }
                }
            }
        }
        item { Summary(diff) }
        items(rows) { row ->
            val index = row.file
            if (index == null) Text("${row.name}/", Modifier.padding(start = (row.depth * 12).dp, top = 4.dp), style = Type.mono, color = Flow.muted)
            else FileRow(state, sessionId, diff.files[index], row.depth) { open(diff.files[index].path) }
        }
    }
}

@Composable
private fun Summary(d: DiffPayload) {
    Column(Modifier.padding(bottom = 2.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(Modifier.testTag("diff.summary").semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("${d.files.size} file${if (d.files.size == 1) "" else "s"}", style = Type.section, color = Flow.ink)
            Counts(d.added, d.deleted)
            if (d.turn?.live == true) {
                Row(Modifier.testTag("diff.live"), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                    StateIndicator(Indicator.ON, size = 10.dp)
                    Text("turn running · live", style = Type.caption, color = Flow.online)
                }
            }
        }
        d.note?.takeIf { it.isNotEmpty() }?.let { Text(it, Modifier.testTag("diff.note"), style = Type.callout, color = Flow.muted) }
        if (d.truncated) Text("${d.filesOmitted} more file${if (d.filesOmitted == 1) "" else "s"} not shown — the diff is too large to send whole.", Modifier.testTag("diff.truncated"), style = Type.callout, color = Flow.muted)
    }
}

@Composable
private fun FileRow(state: FlowStoreState, sessionId: String, f: DiffFile, depth: Int, onOpen: () -> Unit) {
    val viewed = state.isViewed(sessionId, f)
    val display = DiffRules.display(f, viewed)
    val comments = state.comments(sessionId).count { it.file == f.path }
    val shape = RoundedCornerShape(8.dp)
    Row(
        Modifier
            .padding(start = (depth * 12).dp)
            .fillMaxWidth()
            .heightIn(min = Flow.touch)
            .testTag("diff.file.${f.path}")
            .semantics { stateDescription = if (viewed) "viewed" else if (display.collapsed) "collapsed" else "" }
            .clip(shape)
            .background(Flow.surface)
            .border(1.dp, Flow.border, shape)
            .clickable(onClick = onOpen)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(f.badge, Modifier.width(14.dp), style = Type.mono.copy(fontWeight = FontWeight.Bold), color = badgeColor(f.status))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(f.name, style = Type.monoBody, color = if (display.collapsed) Flow.muted else Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val why = display.reason
            when {
                why != null && why != "viewed" -> Text(DiffRules.noticeText(f, display), style = Type.micro, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                f.hunksOmitted == "budget" -> Text("large · loads on open", style = Type.micro, color = Flow.muted)
            }
        }
        if (comments > 0) {
            Icon(Icons.Outlined.ModeComment, "Comments", Modifier.size(14.dp), tint = Flow.ink)
            Text("$comments", style = Type.micro, color = Flow.ink)
        }
        Counts(f.added, f.deleted)
        Icon(if (viewed) Icons.Default.CheckCircle else Icons.Outlined.Circle, null, Modifier.size(18.dp), tint = if (viewed) Flow.online else Flow.faint)
    }
}

@Composable
private fun ReviewBar(graph: FlowGraph, state: FlowStoreState, sessionId: String, base: DiffBase) {
    val comments = state.comments(sessionId)
    var expanded by rememberSaveable { mutableStateOf(false) }
    FlowCard(Modifier.padding(horizontal = 16.dp).padding(bottom = 4.dp), padding = 12.dp) {
        Row(Modifier.fillMaxWidth().clickable(role = Role.Button) { expanded = !expanded }.semantics { stateDescription = if (expanded) "open" else "closed" }.heightIn(min = 36.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("${comments.size} pending comment${if (comments.size == 1) "" else "s"}", Modifier.weight(1f).testTag("diff.review.pending"), style = Type.callout.copy(fontWeight = FontWeight.Medium), color = Flow.ink)
            Icon(if (expanded) Icons.Default.KeyboardArrowDown else Icons.Default.KeyboardArrowUp, null, Modifier.size(20.dp), tint = Flow.muted)
        }
        if (expanded) {
            LazyColumn(Modifier.heightIn(max = 200.dp)) {
                items(comments, key = { it.id }) { c ->
                    Row {
                        Column(Modifier.weight(1f).padding(vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(c.location, style = Type.mono, color = Flow.muted)
                            Text(c.text, style = Type.callout, color = Flow.ink)
                        }
                        IconAction(Icons.Default.Delete, "Delete comment", { graph.store.removeComment(sessionId, c.id) })
                    }
                }
            }
        }
        PrimaryButton("Send review to agent (${comments.size})", { graph.client.sendReview(sessionId, base) }, Modifier.padding(top = 8.dp).fillMaxWidth().testTag("diff.review.send"))
    }
}

/** What holding a line (or the file's Comment button) is about to comment on. */
private data class CommentTarget(val file: String, val hunkId: String?, val line: Int?, val side: String) {
    val title: String get() = line?.let { "$file:$it" } ?: file
}

@Composable
private fun DiffFileView(graph: FlowGraph, state: FlowStoreState, sessionId: String, diff: DiffPayload, index: Int, isShell: Boolean, open: (String?) -> Unit) {
    val file = diff.files[index]
    val order = remember(diff.files) { DiffRules.fileOrder(diff.files.map { it.path }) }
    val viewed = state.isViewed(sessionId, file)
    val display = DiffRules.display(file, viewed)
    var shown by remember { mutableStateOf(setOf<String>()) }
    var revert by remember { mutableStateOf<DiffHunk?>(null) }
    var target by remember { mutableStateOf<CommentTarget?>(null) }
    val expanded = !display.collapsed || DiffRules.viewedKey(file) in shown
    val comments = state.comments(sessionId)

    if (expanded && file.hunksOmitted != null) {
        LaunchedEffect(file.path, diff.base) { graph.client.requestDiffPage(sessionId, diff.base, file.path) }
    }

    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        FileHeader(graph, sessionId, diff, index, order, viewed, isShell, open) { target = CommentTarget(file.path, null, null, "new") }
        LazyColumn(Modifier.fillMaxSize().testTag("diff.file.view"), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            items(comments.filter { it.file == file.path && !it.hasRange }, key = { it.id }) { c -> CommentCard(c) { graph.store.removeComment(sessionId, c.id) } }
            when {
                !expanded -> item { FileNotice(DiffRules.noticeText(file, display)) { shown = shown + DiffRules.viewedKey(file) } }
                file.hunksOmitted != null -> item { Busy("Loading ${file.name}…", Modifier.testTag("diff.file.loading").padding(vertical = 8.dp)) }
                file.hunks.isEmpty() -> item { FileNotice(DiffRules.noticeText(file, DiffRules.Display(true, "no_content", false))) }
                else -> {
                    itemsIndexed(file.hunks, key = { _, h -> h.id }) { hi, h ->
                        HunkCard(graph, sessionId, diff, file, h, hi, comments, isShell, onRevert = { revert = h }) { l ->
                            l.anchor?.let { (side, n) -> target = CommentTarget(file.path, h.id, n, side) }
                        }
                    }
                    if (file.truncated && file.hunks.none { it.truncated }) item { FileNotice("File truncated — more changes than the viewer shows") }
                }
            }
        }
    }

    revert?.let { h ->
        AlertDialog(
            onDismissRequest = { revert = null },
            containerColor = Flow.surface,
            title = { Text("Revert this hunk?", style = Type.heroTitle, color = Flow.ink) },
            text = { Text("Undoes these lines in the worktree. Edits made since then make it refuse instead.", style = Type.callout, color = Flow.muted) },
            dismissButton = { QuietButton("Cancel", { revert = null }, Modifier.testTag("diff.revert.cancel"), color = Flow.ink) },
            confirmButton = {
                QuietButton("Revert hunk", {
                    graph.client.revertHunk(sessionId, diff.base, h.id)
                    revert = null
                }, Modifier.testTag("diff.revert.confirm"), color = Flow.danger)
            },
        )
    }

    target?.let { t ->
        var draft by remember(t) { mutableStateOf("") }
        FlowSheet({ target = null }) {
            Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                QuietButton("Cancel", { target = null })
                Text("Comment", Modifier.weight(1f), style = Type.title, color = Flow.ink, textAlign = TextAlign.Center)
                QuietButton("Add", {
                    graph.store.addComment(sessionId, DiffComment(t.file, t.hunkId, t.line, t.line, t.side, draft.trim()))
                    target = null
                }, Modifier.testTag("diff.comment.add"), color = Flow.coral, enabled = draft.isNotBlank())
            }
            Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(t.title, style = Type.mono, color = Flow.muted)
                FlowField(draft, { draft = it }, "What should the agent change?", minLines = 3, maxLines = 8, style = Type.body, field = Modifier.testTag("diff.comment.field"))
                Text("Comments wait here until you send the review — the agent gets them all as one message.", style = Type.caption, color = Flow.muted)
            }
        }
    }
}

@Composable
private fun FileHeader(graph: FlowGraph, sessionId: String, diff: DiffPayload, index: Int, order: List<Int>, viewed: Boolean, isShell: Boolean, open: (String?) -> Unit, onComment: () -> Unit) {
    val file = diff.files[index]
    val prev = DiffRules.nextFile(order, index, forward = false)
    val next = DiffRules.nextFile(order, index, forward = true)
    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.testTag("diff.files.back").clickable(role = Role.Button) { open(null) }.heightIn(min = Flow.touch).padding(end = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.AutoMirrored.Filled.ArrowBack, null, Modifier.size(18.dp), tint = Flow.ink)
                Text("Files", style = Type.callout.copy(fontWeight = FontWeight.Medium), color = Flow.ink)
            }
            Spacer(Modifier.weight(1f))
            Text("${order.indexOf(index) + 1} of ${order.size}", style = Type.caption, color = Flow.muted)
            IconAction(Icons.Default.KeyboardArrowUp, "Previous file", { prev?.let { open(diff.files[it].path) } }, Modifier.testTag("diff.file.previous"), enabled = prev != null)
            IconAction(Icons.Default.KeyboardArrowDown, "Next file", { next?.let { open(diff.files[it].path) } }, Modifier.testTag("diff.file.next"), enabled = next != null)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(file.badge, style = Type.mono.copy(fontWeight = FontWeight.Bold), color = badgeColor(file.status))
            Column(Modifier.weight(1f)) {
                Text(file.path, Modifier.testTag("diff.file.path"), style = Type.mono, color = Flow.ink)
                file.oldPath?.let { Text("from $it", style = Type.micro, color = Flow.muted) }
            }
            Counts(file.added, file.deleted)
        }
        Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FileAction(if (viewed) "Viewed" else "Mark viewed", if (viewed) Icons.Default.CheckCircle else Icons.Outlined.Circle, "diff.file.viewed", if (viewed) Flow.online else Flow.ink, if (viewed) "on" else "off") {
                graph.store.toggleViewed(sessionId, file)
                // Marking a file viewed collapses it and moves on to the next one.
                if (!viewed) open(next?.let { diff.files[it].path })
            }
            if (!isShell) FileAction("Comment on file", Icons.Outlined.ModeComment, "diff.file.comment", Flow.ink, null, onComment)
        }
    }
}

@Composable
private fun FileAction(text: String, icon: ImageVector, tag: String, color: Color, state: String?, onClick: () -> Unit) {
    val shape = RoundedCornerShape(8.dp)
    Row(
        Modifier.heightIn(min = Flow.touch).testTag(tag).semantics { state?.let { stateDescription = it } }.clip(shape).background(Flow.surfaceElevated).border(1.dp, Flow.border, shape).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(16.dp), tint = color)
        Text(text, style = Type.label, color = color)
    }
}

@Composable
private fun FileNotice(text: String, onShow: (() -> Unit)? = null) = FlowCard(padding = 12.dp) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(text, Modifier.weight(1f).testTag("diff.file.notice"), style = Type.callout, color = Flow.muted)
        if (onShow != null) SecondaryButton("Show", onShow, Modifier.testTag("diff.file.show"))
    }
}

@Composable
private fun CommentCard(c: DiffComment, onDelete: () -> Unit) = FlowCard(Modifier.testTag("diff.comment"), padding = 0.dp) {
    Row(Modifier.padding(start = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(Icons.Outlined.ModeComment, null, Modifier.size(16.dp), tint = Flow.muted)
        Text(c.text, Modifier.weight(1f).padding(vertical = 8.dp), style = Type.callout, color = Flow.ink)
        IconAction(Icons.Default.Close, "Delete comment", onDelete)
    }
}

@Composable
private fun HunkCard(graph: FlowGraph, sessionId: String, diff: DiffPayload, file: DiffFile, h: DiffHunk, hi: Int, comments: List<DiffComment>, isShell: Boolean, onRevert: () -> Unit, onComment: (DiffLine) -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().testTag("diff.hunk.${h.id}").clip(shape).background(DiffPalette.base).border(1.dp, Flow.border, shape)) {
        Row(Modifier.fillMaxWidth().background(DiffPalette.mantle).padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(h.header, Modifier.weight(1f), style = Type.mono.copy(fontSize = 11.sp), color = DiffPalette.overlay2, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (h.staged) Text("staged", Modifier.testTag("diff.hunk.${h.id}.staged"), style = Type.micro.copy(fontWeight = FontWeight.Bold), color = DiffPalette.green)
        }
        h.lines.forEachIndexed { li, l ->
            LineRow(h, li, l, diff.legend, isShell) { onComment(l) }
            comments.filter { DiffRules.anchors(it, file, hi, li) }.forEach { c ->
                Box(Modifier.padding(8.dp)) { CommentCard(c) { graph.store.removeComment(sessionId, c.id) } }
            }
        }
        if (h.truncated) Text("Hunk truncated — the rest of it is too large to show", Modifier.padding(8.dp), style = Type.micro, color = DiffPalette.overlay2)
        Row(Modifier.fillMaxWidth().background(DiffPalette.mantle).padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            HunkButton("Revert", "diff.hunk.${h.id}.revert", DiffPalette.red, onRevert)
            // Stage and Unstage only make sense against the index: the Uncommitted view.
            if (diff.base == DiffBase.UNCOMMITTED) {
                val verb = if (h.staged) "unstage" else "stage"
                HunkButton(verb.replaceFirstChar { it.uppercase() }, "diff.hunk.${h.id}.$verb", DiffPalette.text) { graph.client.stageHunk(sessionId, h.id, unstage = h.staged) }
            }
        }
    }
}

@Composable
private fun HunkButton(label: String, tag: String, color: Color, onClick: () -> Unit) {
    val shape = RoundedCornerShape(8.dp)
    Box(Modifier.testTag(tag).clickable(role = Role.Button, onClick = onClick).heightIn(min = Flow.touch).padding(vertical = 6.dp).clip(shape).background(DiffPalette.base).border(1.dp, color.copy(alpha = 0.35f), shape).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
        Text(label, style = Type.label, color = color)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun LineRow(h: DiffHunk, li: Int, l: DiffLine, legend: List<String>, isShell: Boolean, onComment: () -> Unit) {
    val sign = when (l.kind) {
        DiffLineKind.ADD -> "+"
        DiffLineKind.DEL -> "−"
        DiffLineKind.CTX -> " "
    }
    val said = when (l.kind) {
        DiffLineKind.ADD -> "added"
        DiffLineKind.DEL -> "removed"
        DiffLineKind.CTX -> "context"
    }
    Row(
        Modifier
            .fillMaxWidth()
            .testTag("diff.line.${h.id}.$li")
            .background(DiffPalette.line(l.kind))
            .then(if (isShell) Modifier else Modifier.combinedClickable(onLongClickLabel = "Comment", onLongClick = onComment, onClick = {}))
            .semantics(mergeDescendants = true) { contentDescription = "$said ${l.new ?: l.old ?: 0}: ${l.text}" }
            .padding(vertical = 2.dp)
            .padding(end = 6.dp),
    ) {
        Text(l.old?.toString().orEmpty(), Modifier.width(30.dp), style = code, color = DiffPalette.overlay0, textAlign = TextAlign.End)
        Text(l.new?.toString().orEmpty(), Modifier.width(30.dp), style = code, color = DiffPalette.overlay0, textAlign = TextAlign.End)
        Text(sign, Modifier.width(14.dp), style = code, color = DiffPalette.overlay0, textAlign = TextAlign.Center)
        Text(styledLine(l, legend), Modifier.weight(1f), style = code)
    }
}
