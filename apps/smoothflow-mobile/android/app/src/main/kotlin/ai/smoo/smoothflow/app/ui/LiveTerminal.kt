package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.flow.FlowClient
import ai.smoo.smoothflow.app.terminal.CellMetrics
import ai.smoo.smoothflow.app.terminal.CursorStyle
import ai.smoo.smoothflow.app.terminal.GhosttyTerminalModel
import ai.smoo.smoothflow.app.terminal.TerminalAccessoryKey
import ai.smoo.smoothflow.app.terminal.TerminalController
import ai.smoo.smoothflow.app.terminal.TerminalFont
import ai.smoo.smoothflow.app.terminal.TerminalInputSink
import ai.smoo.smoothflow.app.terminal.TerminalKeyEncoder
import ai.smoo.smoothflow.app.terminal.TerminalScreen
import ai.smoo.smoothflow.app.terminal.TerminalTheme
import ai.smoo.smoothflow.app.terminal.terminalInput
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Paint
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardReturn
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.KeyboardHide
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.insertTextAtCursor
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setText
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay

private const val PAD_DP = 8
private val frame = RoundedCornerShape(12.dp)

/** Said when nothing is drawn for a while. */
private const val SILENT = "Your Mac doesn't show this terminal.\nUpdate Smooth on it, then come back."

/**
 * A terminal (Client Spec §10): a live libghostty-vt grid fed by `flow.output`, drawn on a
 * hardware-accelerated canvas. The `flow.screen` text covers it until the first output lands, and
 * replaces it entirely when libghostty-vt can't start. [id] is a session's, or `agent:<name>`.
 */
@Composable
fun TerminalTab(graph: FlowGraph, id: String) {
    val controller = remember(id) { GhosttyTerminalModel.create(80, 24)?.let { TerminalController(it, ClientLink(graph.client, id)) } }
    if (controller == null) {
        SnapshotTerminalTab(graph, id)
    } else {
        DisposableEffect(controller) { onDispose { controller.close() } }
        LiveTerminalTab(graph, id, controller)
    }
}

/** [TerminalController.Link] over the flow client: attach/resize/detach/input for one session. */
private class ClientLink(private val client: FlowClient, private val sessionId: String) : TerminalController.Link {
    override fun attach(cols: Int, rows: Int, sink: (ByteArray) -> Unit) = client.attachTerminal(sessionId, cols, rows, sink)
    override fun resize(cols: Int, rows: Int) = client.resizeTerminal(sessionId, cols, rows)
    override fun detach() = client.detachTerminal(sessionId)
    override fun input(bytes: ByteArray) = client.input(sessionId, bytes)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LiveTerminalTab(graph: FlowGraph, id: String, controller: TerminalController) {
    val state by graph.store.state.collectAsStateWithLifecycle()
    val isAgent = id.startsWith("agent:")
    val isShell = state.sessions[id]?.kind == "shell"
    var silence by remember(id) { mutableStateOf<String?>(null) }
    val snapshot = state.screens[id]?.text ?: silence.orEmpty()
    val live by controller.live
    val context = LocalContext.current
    val grid = remember { FocusRequester() }
    val writer = remember { FocusRequester() }
    var writerFocused by remember { mutableStateOf(false) }
    val focus = LocalFocusManager.current
    // Agents are written to in sentences. In a shell a corrected command is a wrong one.
    val prefs = remember { context.getSharedPreferences("terminal", Context.MODE_PRIVATE) }
    val remembered = if (isShell) "writes.shell" else "writes.agent"
    var writes by remember(remembered) { mutableStateOf(prefs.getBoolean(remembered, !isShell)) }
    var written by rememberSaveable(id) { mutableStateOf("") }

    val toggleKeyboard: () -> Unit = {
        if (controller.focused.value || writerFocused) focus.clearFocus() else if (writes) writer.requestFocus() else grid.requestFocus()
    }
    val dark = Flow.colors.dark
    LaunchedEffect(controller, dark) { controller.setTheme(if (dark) TerminalTheme.DARK else TerminalTheme.LIGHT) }

    LaunchedEffect(id, live) {
        if (isAgent) {
            // The Mac has no plain-text screen of these.
            if (!live) {
                delay(10_000)
                silence = SILENT
            }
            return@LaunchedEffect
        }
        while (!live) {
            graph.client.snapshot(id)
            delay(2000)
        }
    }

    // The same as in its chat, so a photo added there can go from here.
    val files = graph.board.files(if (isAgent) id else "session:$id")
    val canSend = live && (files.items.isEmpty() || files.isReady)

    fun send() {
        // Until the terminal is connected nothing would arrive.
        if (!canSend) return
        // On one line: in a shell a second one would be a command.
        controller.write(files.message(written.lines().joinToString(" "), " "))
        written = ""
        files.clear()
    }

    fun typePaths() {
        if (!live || writes || !files.isReady) return
        controller.paste(files.message("", " ") + " ")
        files.clear()
    }
    // Without a writing line they go in as soon as they are there.
    LaunchedEffect(live, writes, files.isReady) { typePaths() }

    Column(Modifier.fillMaxSize().padding(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.weight(1f).padding(horizontal = 16.dp).clip(frame).background(Flow.ground).border(1.dp, Flow.border, frame)) {
            TerminalCanvas(controller, snapshot, grid, onTap = toggleKeyboard)
            if (!live) {
                Box(Modifier.fillMaxSize().background(Flow.ground).clearAndSetSemantics {}.verticalScroll(rememberScrollState()).horizontalScroll(rememberScrollState())) {
                    Text(snapshot.ifEmpty { "…" }, Modifier.padding(10.dp), style = Type.mono.copy(fontSize = 11.sp), color = Flow.ink)
                }
            }
        }
        Row(Modifier.padding(end = 16.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()).padding(start = 16.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                TerminalKey("session.terminal.writes", "Write with autocorrect", active = writes, state = if (writes) "on" else "off", onClick = {
                    writes = !writes
                    prefs.edit().putBoolean(remembered, writes).apply()
                }) { Text("Aa", style = Type.label, color = it) }
                if (!writes) AttachButton(files, "session.terminal.attach")
                val latched by controller.ctrlLatched
                TerminalAccessoryKey.entries.forEach { key ->
                    val ctrl = key == TerminalAccessoryKey.CTRL
                    TerminalKey("session.terminal.key.${key.id}", key.description, active = ctrl && latched, state = if (!ctrl) null else if (latched) "on" else "off", onClick = { controller.press(key) }) {
                        Text(key.label, style = if (key.label.length == 1 && !key.label[0].isLetterOrDigit()) Type.body else Type.mono, color = it)
                    }
                }
                TerminalKey("session.terminal.key.paste", "Paste", onClick = {
                    val clip = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                    clip?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()?.let(controller::paste)
                }) { Icon(Icons.Default.ContentPaste, null, Modifier.size(18.dp), tint = it) }
            }
            // Beside the keys that scroll, so that the way to put the keyboard away is always there.
            val isUp = WindowInsets.isImeVisible
            TerminalKey("session.terminal.key.keyboard", if (isUp) "Hide keyboard" else "Show keyboard", onClick = toggleKeyboard) { Icon(if (isUp) Icons.Default.KeyboardHide else Icons.Default.Keyboard, null, Modifier.size(18.dp), tint = it) }
        }
        AttachedRow(files)
        if (writes) {
            Row(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Bottom) {
                AttachButton(files, "session.terminal.attach")
                FlowField(
                    written,
                    { new ->
                        val typed = typedInto(written, new)
                        // Ctrl is for the terminal: ^R, not an r in the text.
                        if (typed != null && controller.ctrlLatched.value) controller.typed(typed) else written = new
                    },
                    "Write, then send",
                    Modifier.weight(1f),
                    keyboard = KeyboardOptions(KeyboardCapitalization.Sentences, autoCorrectEnabled = true, imeAction = ImeAction.Send),
                    actions = KeyboardActions(onSend = { send() }),
                    field = Modifier
                        .testTag("session.terminal.writer")
                        .semantics { contentDescription = "Write to the terminal" }
                        .focusRequester(writer)
                        .onFocusChanged { writerFocused = it.isFocused }
                        .onPreviewKeyEvent {
                            when {
                                it.key == Key.Enter || it.key == Key.NumPadEnter -> { if (it.type == KeyEventType.KeyDown) send(); true }
                                // With nothing written it removes what is in the terminal's own prompt.
                                it.key == Key.Backspace && written.isEmpty() -> { if (it.type == KeyEventType.KeyDown) controller.special(TerminalKeyEncoder.Special.BACKSPACE); true }
                                else -> false
                            }
                        },
                )
                val nothing = written.isEmpty() && files.items.isEmpty()
                SquareButton(
                    if (nothing) Icons.AutoMirrored.Filled.KeyboardReturn else Icons.Default.ArrowUpward,
                    if (nothing) "Return" else "Send",
                    ::send,
                    Modifier.testTag("session.terminal.writer.send"),
                    enabled = canSend,
                    main = !nothing,
                )
            }
        }
    }
}

/** The one character that was just typed into [old], or null when something else changed. */
internal fun typedInto(old: String, new: String): String? {
    if (new.length != old.length + 1) return null
    val at = old.commonPrefixWith(new).length
    return new.substring(at, at + 1).takeIf { old.substring(at) == new.substring(at + 1) }
}

/** One key of the bar over the keyboard. An active one is filled. */
@Composable
internal fun TerminalKey(tag: String, label: String, onClick: () -> Unit, active: Boolean = false, state: String? = null, content: @Composable (Color) -> Unit) {
    val shape = RoundedCornerShape(8.dp)
    Box(
        Modifier
            .defaultMinSize(Flow.touch, Flow.touch)
            .testTag(tag)
            .clip(shape)
            .background(if (active) Flow.ink else Flow.surfaceElevated)
            .border(1.dp, if (active) Flow.ink else Flow.border, shape)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics {
                contentDescription = label
                state?.let { stateDescription = it }
            }
            .padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) { content(if (active) Flow.ground else Flow.ink) }
}

/**
 * The grid itself. Draws the latest [TerminalScreen] with batched text runs (one `drawText` per
 * same-styled run, one rect per background run) on HWUI; recomposes only when the controller
 * publishes a new screen (at most once per frame) or the font size changes.
 */
@Composable
private fun TerminalCanvas(controller: TerminalController, snapshot: String, focusRequester: FocusRequester, onTap: () -> Unit) {
    val context = LocalContext.current
    val density = LocalDensity.current
    val faces = remember { TerminalFont.faces(context) }
    var fontSize by remember { mutableFloatStateOf(TerminalFont.savedSize(context)) }
    val textPx = with(density) { fontSize.sp.toPx() }
    val padPx = with(density) { PAD_DP.dp.toPx() }
    val metrics = remember(textPx, faces) { CellMetrics.measure(faces.regular, textPx) }
    var box by remember { mutableStateOf(IntSize.Zero) }
    val screen by controller.screen
    val cursorColor = (if (Flow.colors.dark) TerminalTheme.DARK else TerminalTheme.LIGHT).cursor
    val live by controller.live
    val focused by controller.focused

    // Grid = whole cells that fit. First measure attaches, later ones resize (the controller dedupes).
    LaunchedEffect(box, metrics) {
        if (box.width <= 0 || box.height <= 0) return@LaunchedEffect
        val (cols, rows) = metrics.grid(box.width - 2 * padPx, box.height - 2 * padPx)
        controller.setGrid(cols, rows, metrics.width.toInt(), metrics.height.toInt())
    }
    // Persist a pinch-zoom once it settles.
    LaunchedEffect(fontSize) {
        delay(600)
        TerminalFont.saveSize(context, fontSize)
    }
    // What TalkBack reads (and the UI tests match): the snapshot until live, then the viewport
    // text, refreshed at most ~3×/s rather than per frame.
    var spoken by remember { mutableStateOf("") }
    LaunchedEffect(live, snapshot) {
        if (!live) {
            spoken = snapshot
            return@LaunchedEffect
        }
        while (true) {
            spoken = controller.screen.value?.text.orEmpty()
            delay(300)
        }
    }

    val paints = remember { TerminalPaints() }
    val sink = remember(controller) {
        object : TerminalInputSink {
            override fun text(text: String) = controller.typed(text)
            override fun keyBytes(bytes: ByteArray) = controller.keyBytes(bytes)
            override fun focusChanged(focused: Boolean) {
                controller.focused.value = focused
            }
        }
    }
    var scrollAcc by remember { mutableFloatStateOf(0f) }
    Canvas(
        Modifier
            .fillMaxSize()
            .onSizeChanged { box = it }
            .testTag("session.terminal.screen")
            .semantics {
                text = AnnotatedString(spoken)
                contentDescription = "Terminal"
                stateDescription = if (live) "live" else "snapshot"
                // Accessibility/test text input lands where the soft keyboard's commits do.
                // (A terminal has no field to replace, so setText types too.)
                insertTextAtCursor { sink.text(it.text); true }
                setText { sink.text(it.text); true }
            }
            .terminalInput(sink)
            .focusRequester(focusRequester)
            .focusable()
            .pointerInput(Unit) { detectTapGestures(onTap = { onTap() }) }
            .pointerInput(metrics) {
                // Pinch = font size (→ a new grid → flow.resize); one-finger drag = scrollback.
                detectTransformGestures { _, pan, zoom, _ ->
                    if (zoom != 1f) {
                        val next = TerminalFont.clamp(fontSize * zoom)
                        if (next != fontSize) fontSize = next
                    } else if (pan.y != 0f) {
                        scrollAcc += pan.y
                        val rows = (scrollAcc / metrics.height).toInt()
                        if (rows != 0) {
                            scrollAcc -= rows * metrics.height
                            controller.scrollBy(-rows) // drag down = back in history
                        }
                    }
                }
            },
    ) {
        val s = screen ?: return@Canvas
        drawIntoCanvas { c -> drawScreen(c.nativeCanvas, s, metrics, padPx, faces, paints, focused, cursorColor) }
    }
}

private class TerminalPaints {
    val bg = Paint().apply { style = Paint.Style.FILL }
    val text = Paint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG)
    val cursor = Paint(Paint.ANTI_ALIAS_FLAG)
}

private fun opaque(rgb: Int) = rgb or 0xFF000000.toInt()

@Suppress("LongParameterList", "CyclomaticComplexMethod", "NestedBlockDepth")
private fun drawScreen(canvas: android.graphics.Canvas, s: TerminalScreen, m: CellMetrics, pad: Float, faces: TerminalFont.Faces, p: TerminalPaints, focused: Boolean, cursorColor: Int) {
    canvas.drawColor(opaque(s.background))
    // Backgrounds first, in runs.
    for ((y, runs) in s.lines.withIndex()) {
        val top = pad + y * m.height
        for (r in runs) {
            val bg = r.bg ?: continue
            p.bg.color = opaque(bg)
            val left = pad + r.col * m.width
            canvas.drawRect(left, top, left + r.cells * m.width, top + m.height, p.bg)
        }
    }
    val cursor = s.cursor
    val cursorLeft = cursor?.let { pad + it.col * m.width }
    val cursorTop = cursor?.let { pad + it.row * m.height }
    val cursorW = if (cursor?.wide == true) 2 * m.width else m.width
    val solidBlock = cursor != null && focused && cursor.style == CursorStyle.BLOCK
    if (cursor != null && cursorLeft != null && cursorTop != null) {
        p.cursor.color = opaque(cursorColor)
        when {
            solidBlock -> {
                p.cursor.style = Paint.Style.FILL
                canvas.drawRect(cursorLeft, cursorTop, cursorLeft + cursorW, cursorTop + m.height, p.cursor)
            }
            cursor.style == CursorStyle.BAR && focused -> {
                p.cursor.style = Paint.Style.FILL
                canvas.drawRect(cursorLeft, cursorTop, cursorLeft + m.width * 0.15f, cursorTop + m.height, p.cursor)
            }
            cursor.style == CursorStyle.UNDERLINE && focused -> {
                p.cursor.style = Paint.Style.FILL
                canvas.drawRect(cursorLeft, cursorTop + m.height * 0.88f, cursorLeft + cursorW, cursorTop + m.height, p.cursor)
            }
            else -> {
                // Unfocused (or hollow): an outline, so the grid shows where input would go.
                p.cursor.style = Paint.Style.STROKE
                p.cursor.strokeWidth = (m.width * 0.1f).coerceAtLeast(1f)
                canvas.drawRect(cursorLeft, cursorTop, cursorLeft + cursorW, cursorTop + m.height, p.cursor)
            }
        }
    }
    // Text, one drawText per run.
    for ((y, runs) in s.lines.withIndex()) {
        val baseline = pad + y * m.height + m.baseline
        for (r in runs) {
            if (r.text.isBlank() && !r.underline && !r.strikethrough) continue
            p.text.typeface = faces.of(r.bold, r.italic)
            p.text.textSize = m.textSize
            p.text.color = opaque(r.fg)
            if (r.faint) p.text.alpha = 0x80
            p.text.isUnderlineText = r.underline
            p.text.isStrikeThruText = r.strikethrough
            canvas.drawText(r.text, pad + r.col * m.width, baseline, p.text)
        }
    }
    // The glyph under a solid block cursor, redrawn in the background color so it stays readable.
    if (solidBlock && cursor != null && cursorLeft != null && cursorTop != null) {
        val glyph = glyphAt(s, cursor.row, cursor.col)
        if (glyph.isNotBlank()) {
            p.text.typeface = faces.regular
            p.text.textSize = m.textSize
            p.text.isUnderlineText = false
            p.text.isStrikeThruText = false
            p.text.color = opaque(s.background)
            canvas.drawText(glyph, cursorLeft, cursorTop + m.baseline, p.text)
        }
    }
}

/** The text drawn in cell ([row], [col]), or "" for a blank. */
internal fun glyphAt(s: TerminalScreen, row: Int, col: Int): String {
    val r = s.lines.getOrNull(row)?.firstOrNull { col >= it.col && col < it.col + it.cells } ?: return ""
    val count = r.text.codePointCount(0, r.text.length)
    if (count != r.cells) return r.text // a lone wide/complex glyph
    val start = r.text.offsetByCodePoints(0, col - r.col)
    return r.text.substring(start, r.text.offsetByCodePoints(start, 1))
}
