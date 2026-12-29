package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.BuildConfig
import ai.smoo.smoothflow.app.board.PhoneFiles
import android.content.ActivityNotFoundException
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.InsertDriveFile
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.PhotoCamera
import androidx.compose.material.icons.outlined.PhotoLibrary
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import java.io.File
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.util.UUID

/** The plus beside a writing line: a photo, a new one, or a file for the agent. */
@Composable
fun AttachButton(files: PhoneFiles, tag: String, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    var isOpen by remember { mutableStateOf(false) }
    // The camera is another app; Android may end this one meanwhile.
    var taken by rememberSaveable { mutableStateOf<String?>(null) }

    fun add(uri: Uri, name: String, kind: PhoneFiles.Kind) = files.add(name, kind) { context.contentResolver.openInputStream(uri) }

    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(10)) { picked ->
        picked.forEachIndexed { i, uri -> add(uri, stamped("Photo", if (picked.size > 1) i + 1 else null), PhoneFiles.Kind.PHOTO) }
    }
    val documents = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { picked ->
        picked.forEach { uri ->
            val isPicture = context.contentResolver.getType(uri)?.startsWith("image/") == true
            add(uri, nameOf(context, uri), if (isPicture) PhoneFiles.Kind.PICTURE else PhoneFiles.Kind.FILE)
        }
    }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { isTaken ->
        val file = taken?.let(::File)
        taken = null
        if (isTaken && file != null) {
            files.add(stamped("Photo"), PhoneFiles.Kind.PHOTO) {
                // Once it is open the picture has no need of its name.
                file.inputStream().also { file.delete() }
            }
        } else {
            file?.delete()
        }
    }

    fun launch(what: () -> Unit) {
        isOpen = false
        try {
            what()
        } catch (_: ActivityNotFoundException) {
            // Only a phone without a camera or files app gets here.
        }
    }

    Box(modifier) {
        SquareButton(Icons.Default.Add, "Add a photo or file", { isOpen = true }, Modifier.testTag(tag))
        DropdownMenu(isOpen, { isOpen = false }, containerColor = Flow.surfaceElevated) {
            Entry("Photos", Icons.Outlined.PhotoLibrary) { launch { photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) } }
            if (remember { context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) }) {
                Entry("Take Photo", Icons.Outlined.PhotoCamera) {
                    launch {
                        val file = File(File(context.cacheDir, "camera").apply { mkdirs() }, "${UUID.randomUUID()}.jpg")
                        taken = file.path
                        camera.launch(FileProvider.getUriForFile(context, "${BuildConfig.APPLICATION_ID}.files", file))
                    }
                }
            }
            Entry("Files", Icons.Outlined.FolderOpen) { launch { documents.launch(arrayOf("*/*")) } }
            // Asking what kind of thing is there reads nothing; Android tells the person when it is read.
            val clipboard = remember { context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager }
            if (isOpen && clipboard?.primaryClipDescription?.holdsPicture() == true) {
                Entry("Paste Picture", Icons.Outlined.ContentPaste) {
                    isOpen = false
                    val clip = clipboard.primaryClip
                    (0 until (clip?.itemCount ?: 0)).mapNotNull { clip?.getItemAt(it)?.uri }.forEach { add(it, stamped("Picture"), PhoneFiles.Kind.PHOTO) }
                }
            }
        }
    }
}

private fun ClipDescription.holdsPicture() = hasMimeType("image/*")

/** An agent may list several of them, so the time is in the name. The ending is there to be replaced: without it the seconds would be. */
internal fun stamped(what: String, n: Int? = null, now: LocalTime = LocalTime.now()) = "$what-${now.format(DateTimeFormatter.ofPattern("HH.mm.ss"))}${n?.let { "-$it" }.orEmpty()}.jpg"

private fun nameOf(context: Context, uri: Uri): String = runCatching {
    context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
}.getOrNull() ?: uri.lastPathSegment?.substringAfterLast('/') ?: "file"

@Composable
private fun Entry(text: String, icon: ImageVector, onClick: () -> Unit) {
    DropdownMenuItem(
        { Text(text, style = Type.callout, color = Flow.ink) },
        onClick,
        Modifier.testTag("attach.${text.lowercase().replace(' ', '-')}"),
        leadingIcon = { Icon(icon, null, Modifier.size(20.dp), tint = Flow.ink) },
    )
}

/** What goes along with the message, above the line it is written in. */
@Composable
fun AttachedRow(files: PhoneFiles) {
    if (files.items.isEmpty()) return
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        files.items.forEach { key(it.id) { AttachedItem(files, it) } }
    }
}

@Composable
private fun AttachedItem(files: PhoneFiles, item: PhoneFiles.Item) {
    val shape = RoundedCornerShape(12.dp)
    Row(Modifier.clip(shape).background(Flow.surfaceElevated).border(1.dp, Flow.border, shape).padding(start = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(32.dp).clip(RoundedCornerShape(8.dp)).background(Flow.fieldGround), contentAlignment = Alignment.Center) {
            val picture = item.picture
            if (picture != null) {
                Image(remember(picture) { picture.asImageBitmap() }, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            } else {
                Icon(Icons.AutoMirrored.Outlined.InsertDriveFile, null, Modifier.size(18.dp), tint = Flow.muted)
            }
        }
        Column(Modifier.widthIn(max = 180.dp).padding(vertical = 6.dp).testTag("attached.item").semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(item.name, style = Type.caption.copy(fontWeight = FontWeight.Medium), color = Flow.ink, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            when (val state = item.state) {
                is PhoneFiles.State.Sending -> Box(Modifier.height(16.dp), contentAlignment = Alignment.CenterStart) {
                    LinearProgressIndicator({ state.part }, Modifier.width(90.dp).semantics { contentDescription = "Sending to your Mac" }, color = Flow.ink, trackColor = Flow.border, drawStopIndicator = {})
                }
                is PhoneFiles.State.Sent -> Text("On your Mac", style = Type.caption, color = Flow.muted)
                is PhoneFiles.State.Failed -> Text(state.why, style = Type.caption, color = Flow.danger, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
        if (item.canRetry && item.state is PhoneFiles.State.Failed) {
            Box(Modifier.heightIn(min = Flow.touch).testTag("attached.retry").clickable(role = Role.Button) { files.retry(item.id) }.padding(horizontal = 4.dp), contentAlignment = Alignment.Center) {
                Text("Try again", style = Type.caption.copy(fontWeight = FontWeight.SemiBold, textDecoration = TextDecoration.Underline), color = Flow.danger)
            }
        }
        Box(Modifier.size(36.dp, Flow.touch).testTag("attached.remove").clickable(role = Role.Button) { files.remove(item.id) }, contentAlignment = Alignment.Center) {
            Icon(Icons.Default.Close, "Remove ${item.name}", Modifier.size(16.dp), tint = Flow.muted)
        }
    }
}
