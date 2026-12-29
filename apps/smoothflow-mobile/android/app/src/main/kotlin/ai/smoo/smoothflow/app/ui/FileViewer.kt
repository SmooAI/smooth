package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.BuildConfig
import ai.smoo.smoothflow.app.board.FolderBrief
import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import android.webkit.MimeTypeMap
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.FileProvider
import java.io.File
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** A copy of one of the Mac's files, for as long as it is looked at. */
class ShownFile(val title: String, val kind: String, val at: File) {
    /** It stays when another app was given it, until this app is opened the next time. */
    var isShared = false

    fun forget() {
        if (!isShared) at.parentFile?.deleteRecursively()
    }

    companion object {
        private fun folder(context: Context) = File(context.cacheDir, "shown")

        suspend fun keep(context: Context, file: FolderBrief.File, data: ByteArray): Result<ShownFile> = withContext(Dispatchers.IO) {
            runCatching {
                val dir = File(folder(context), UUID.randomUUID().toString()).apply { mkdirs() }
                val name = file.title.takeIf { it.isNotEmpty() && it != "." && it != ".." } ?: "file"
                ShownFile(name, file.kind, File(dir, name).apply { writeBytes(data) })
            }
        }

        fun forgetAll(context: Context) {
            folder(context).deleteRecursively()
        }
    }
}

/** One file from the Mac over the whole screen, and a way to hand it to another app. */
@Composable
fun FileViewer(file: ShownFile, onClose: () -> Unit) {
    val context = LocalContext.current
    var problem by remember(file) { mutableStateOf<String?>(null) }
    DisposableEffect(file) { onDispose { file.forget() } }
    Column(Modifier.fillMaxSize().background(Flow.ground).safeDrawingPadding()) {
        TopBar(file.title, onClose, Modifier.testTag("file.bar")) {
            IconButton({ share(context, file) }, Modifier.testTag("file.share")) { Icon(Icons.Default.Share, "Share", tint = Flow.ink) }
        }
        Hairline()
        val said = problem
        if (said != null) {
            InlineError(said, Modifier.padding(16.dp), "file.problem")
            return@Column
        }
        val onProblem = { why: String -> problem = "Couldn't open ${file.title}: $why" }
        Box(Modifier.weight(1f).fillMaxWidth().testTag("file.content")) {
            when (file.kind) {
                "md" -> Read(file, { it.readText() }, onProblem) { text ->
                    Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) { MarkdownText(text) }
                }
                "csv" -> Read(file, { Csv.parse(it.readText()) }, onProblem) { Table(it) }
                "txt", "log", "json" -> Read(file, { it.readText() }, onProblem) { text ->
                    SelectionContainer(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) { Text(text, style = Type.mono, color = Flow.ink) }
                }
                "pdf" -> Pdf(file, onProblem)
                "html", "htm", "svg" -> Page(file)
                else -> Read(file, ::picture, onProblem) { Zoomed { width -> Image(it, file.title, Modifier.width(width), contentScale = ContentScale.FillWidth) } }
            }
        }
    }
}

@Composable
private fun <T : Any> Read(file: ShownFile, read: (File) -> T, onProblem: (String) -> Unit, show: @Composable (T) -> Unit) {
    val got by produceState<T?>(null, file) {
        withContext(Dispatchers.IO) { runCatching { read(file.at) } }.fold({ value = it }, { onProblem(it.localizedMessage ?: "it can't be read") })
    }
    got?.let { show(it) } ?: Busy("Reading…", Modifier.padding(16.dp))
}

/** No larger than a phone can show, or a photo would take all its memory. */
private fun picture(file: File): ImageBitmap {
    val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.path, size)
    var part = 1
    while (maxOf(size.outWidth, size.outHeight) / part > 4096) part *= 2
    return BitmapFactory.decodeFile(file.path, BitmapFactory.Options().apply { inSampleSize = part })?.asImageBitmap() ?: error("this phone can't show it. Share opens it in another app.")
}

/** Two fingers make it larger; then it scrolls both ways. */
@Composable
private fun Zoomed(content: @Composable (width: androidx.compose.ui.unit.Dp) -> Unit) {
    var zoom by remember { mutableFloatStateOf(1f) }
    val pinch = rememberTransformableState { change, _, _ -> zoom = (zoom * change).coerceIn(1f, 5f) }
    BoxWithConstraints(Modifier.fillMaxSize().transformable(pinch, canPan = { false })) {
        val screen = maxWidth
        Box(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).horizontalScroll(rememberScrollState())) { content(screen * zoom) }
    }
}

@Composable
private fun Pdf(file: ShownFile, onProblem: (String) -> Unit) {
    // One page at a time may be open.
    val turn = remember(file) { Mutex() }
    val pages by produceState<PdfRenderer?>(null, file) {
        withContext(Dispatchers.IO) { runCatching { PdfRenderer(ParcelFileDescriptor.open(file.at, ParcelFileDescriptor.MODE_READ_ONLY)) } }
            .fold({ value = it }, { onProblem(if (it is SecurityException) "it has a password. Share opens it in another app." else "it isn't a PDF this phone can read.") })
        awaitDispose { value?.let { r -> Thread { kotlinx.coroutines.runBlocking { turn.withLock { r.close() } } }.start() } }
    }
    val pdf = pages ?: return Busy("Reading…", Modifier.padding(16.dp))
    var zoom by remember { mutableFloatStateOf(1f) }
    val pinch = rememberTransformableState { change, _, _ -> zoom = (zoom * change).coerceIn(1f, 5f) }
    BoxWithConstraints(Modifier.fillMaxSize().transformable(pinch, canPan = { false })) {
        val page = maxWidth - 24.dp
        // Sharp also when it is made larger, within reason.
        val pixels = with(androidx.compose.ui.platform.LocalDensity.current) { (page * 2).roundToPx() }.coerceAtMost(2400)
        LazyColumn(Modifier.fillMaxHeight().horizontalScroll(rememberScrollState()).width(page * zoom + 24.dp), contentPadding = PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            items(pdf.pageCount) { n ->
                val drawn by produceState<ImageBitmap?>(null, pdf, n) {
                    value = withContext(Dispatchers.Default) {
                        turn.withLock {
                            runCatching {
                                pdf.openPage(n).use { p ->
                                    val height = (pixels.toLong() * p.height / p.width.coerceAtLeast(1)).toInt().coerceIn(1, 6000)
                                    Bitmap.createBitmap(pixels, height, Bitmap.Config.ARGB_8888).also {
                                        it.eraseColor(android.graphics.Color.WHITE)
                                        p.render(it, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                                    }.asImageBitmap()
                                }
                            }.getOrNull()
                        }
                    }
                }
                val image = drawn
                val frame = Modifier.fillMaxWidth().border(1.dp, Flow.border)
                if (image == null) Box(frame.aspectRatio(0.75f).background(Color.White)) else Image(image, "Page ${n + 1} of ${pdf.pageCount}", frame.testTag("file.page.$n"), contentScale = ContentScale.FillWidth)
            }
        }
    }
}

/** A page an agent made. It may not run code here, nor fetch anything: its words are all there is to see. */
@SuppressLint("SetJavaScriptEnabled")
@Composable
private fun Page(file: ShownFile) {
    AndroidView(
        { context ->
            WebView(context).apply {
                settings.javaScriptEnabled = false
                settings.blockNetworkLoads = true
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                settings.builtInZoomControls = true
                settings.displayZoomControls = false
                // As wide as the phone, so words are large enough to read; what is wider is shown smaller.
                settings.useWideViewPort = false
                settings.loadWithOverviewMode = true
                webViewClient = object : WebViewClient() {
                    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true
                }
                val type = if (file.kind == "svg") "image/svg+xml" else "text/html"
                loadDataWithBaseURL(null, runCatching { file.at.readText() }.getOrDefault(""), type, "utf-8", null)
            }
        },
        // Or it paints over the bar with Back and Share.
        Modifier.fillMaxSize().clipToBounds(),
        onRelease = { it.destroy() },
    )
}

@Composable
private fun Table(rows: List<List<String>>) {
    val widths = remember(rows) { List(rows.maxOfOrNull { it.size } ?: 0) { i -> (rows.take(200).maxOf { (it.getOrNull(i)?.length ?: 0) } * 7 + 20).coerceIn(56, 260).dp } }
    LazyColumn(Modifier.fillMaxSize().horizontalScroll(rememberScrollState()).width(widths.fold(24.dp) { a, b -> a + b }), contentPadding = PaddingValues(12.dp)) {
        itemsIndexed(rows) { i, row ->
            Row(Modifier.padding(vertical = 8.dp)) {
                row.forEachIndexed { c, cell ->
                    Text(cell, Modifier.width(widths[c]).padding(end = 12.dp), style = Type.label.copy(fontWeight = if (i == 0) FontWeight.SemiBold else FontWeight.Normal), color = Flow.ink, maxLines = 3, overflow = TextOverflow.Ellipsis)
                }
            }
            Hairline()
        }
    }
}

/** Rows of a file with commas, as RFC 4180 has them: a quoted cell may hold commas, quotes and lines. */
object Csv {
    fun parse(text: String): List<List<String>> {
        val rows = mutableListOf<List<String>>()
        var row = mutableListOf<String>()
        val cell = StringBuilder()
        var quoted = false
        var i = if (text.startsWith('\uFEFF')) 1 else 0
        fun endRow() {
            row += cell.toString()
            cell.clear()
            if (row.size > 1 || row[0].isNotEmpty()) rows += row
            row = mutableListOf()
        }
        while (i < text.length) {
            val c = text[i]
            when {
                quoted && c == '"' && text.getOrNull(i + 1) == '"' -> { cell.append('"'); i++ }
                c == '"' && (quoted || cell.isEmpty()) -> quoted = !quoted
                quoted -> cell.append(c)
                c == ',' -> { row += cell.toString(); cell.clear() }
                c == '\n' -> endRow()
                c != '\r' -> cell.append(c)
            }
            i++
        }
        endRow()
        return rows
    }
}

private fun share(context: Context, file: ShownFile) {
    val uri = FileProvider.getUriForFile(context, "${BuildConfig.APPLICATION_ID}.files", file.at)
    val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.kind) ?: if (file.kind == "md") "text/markdown" else "application/octet-stream"
    val send = Intent(Intent.ACTION_SEND).setType(type).putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    send.clipData = ClipData.newUri(context.contentResolver, file.title, uri)
    file.isShared = true
    try {
        context.startActivity(Intent.createChooser(send, file.title))
    } catch (_: ActivityNotFoundException) {
        // Android's own chooser says when no app takes it.
    }
}
