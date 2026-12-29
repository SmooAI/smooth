package ai.smoo.smoothflow.app.board

import ai.smoo.smoothflow.app.flow.NotConnected
import ai.smoo.smoothflow.app.flow.Refusal
import ai.smoo.smoothflow.app.flow.str
import android.graphics.Bitmap
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.RandomAccessFile
import java.util.Base64
import java.util.UUID
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeSource
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/**
 * Photos and files of this phone on their way into a message (SMOODEV-4336). An agent runs on the
 * Mac and can only open a path there, so the Mac keeps a copy and says where. Used from the main
 * thread; twin of the iPhone's `PhoneFiles`.
 *
 * What is added is first copied to [folder]: another app lends a file only for a while, and 100 MB
 * would not fit an Android app's memory. [patience] is how long a lost connection may take to come
 * back before the person is told.
 */
class PhoneFiles(
    private val scope: CoroutineScope,
    private val folder: File,
    private val piece: Int = PIECE,
    private val photo: (File) -> Photo.Ready? = Photo::forAgents,
    private val patience: Duration = 30.seconds,
    private val ask: suspend (what: String, with: JsonElement) -> JsonElement,
) {
    sealed interface State {
        data class Sending(val part: Float) : State
        data class Sent(val path: String) : State
        data class Failed(val why: String) : State
    }

    data class Item(val id: String, val name: String, val state: State = State.Sending(0f), val picture: Bitmap? = null, val canRetry: Boolean = false)

    var items by mutableStateOf<List<Item>>(emptyList())
        private set

    val isSending get() = items.any { it.state is State.Sending }
    val paths get() = items.mapNotNull { (it.state as? State.Sent)?.path }

    /** Something is there to send, and nothing is missing from it. */
    val isReady get() = items.isNotEmpty() && paths.size == items.size

    /** There is something to send, and all of it is on the Mac. */
    fun canGo(text: String) = if (items.isEmpty()) text.isNotBlank() else isReady

    /** What the agent reads: the words, then where the files are. */
    fun message(text: String, separator: String = "\n") = (listOf(text.trim()).filter { it.isNotEmpty() } + paths).joinToString(separator)

    fun clear() = items.map { it.id }.forEach(::remove)

    fun remove(id: String) {
        items = items.filter { it.id != id }
        copyOf(id).delete()
    }

    // Adding

    enum class Kind {
        /** Taken or picked as a picture: nothing else will do. */
        PHOTO,

        /** A file that says it is a picture. When it isn't one, it goes as it is. */
        PICTURE,
        FILE,
    }

    /** [open] gives what is in it, or null when it can't. */
    fun add(name: String, kind: Kind, open: () -> InputStream?) {
        // Short: it is part of the path in the message.
        val id = UUID.randomUUID().toString().take(8)
        items = items + Item(id, name)
        scope.launch {
            val why = withContext(Dispatchers.IO) { keep(id, open) }
            if (why != null) return@launch fail(id, why)
            if (kind != Kind.FILE) {
                val ready = withContext(Dispatchers.Default) { photo(copyOf(id)) }
                if (ready != null) change(id) { it.copy(name = "${Photo.stem(name)}.${ready.type}", picture = ready.small) }
                else if (kind == Kind.PHOTO) return@launch fail(id, "This phone can't read that picture.")
            }
            send(id)
        }
    }

    private fun copyOf(id: String) = File(folder, id)

    /** Null when it is there, or else why not. */
    private fun keep(id: String, open: () -> InputStream?): String? = try {
        folder.mkdirs()
        var size = 0L
        (open() ?: throw IOException("nothing to read")).use { from ->
            copyOf(id).outputStream().use { to ->
                val some = ByteArray(64 * 1024)
                while (size <= MOST) {
                    val n = from.read(some)
                    if (n < 0) break
                    to.write(some, 0, n)
                    size += n
                }
            }
        }
        if (size == 0L) "It is empty." else if (size > MOST) "Up to 100 MB works." else null
    } catch (_: Exception) {
        // Another app reads it to us, and may fail in any way it likes.
        "It can't be opened."
    }

    // Sending

    fun retry(id: String) {
        val item = items.firstOrNull { it.id == id } ?: return
        if (!item.canRetry || item.state !is State.Failed) return
        change(id) { it.copy(state = State.Sending(0f), canRetry = false) }
        scope.launch { send(id) }
    }

    private suspend fun send(id: String) {
        val item = items.firstOrNull { it.id == id } ?: return copyOf(id).delete().let { }
        try {
            val all = withContext(Dispatchers.IO) { copyOf(id).length() }
            var at = 0L
            do {
                val part = withContext(Dispatchers.IO) {
                    RandomAccessFile(copyOf(id), "r").use { file ->
                        file.seek(at)
                        ByteArray(minOf(piece.toLong(), all - at).toInt()).also(file::readFully)
                    }
                }
                val end = at + part.size
                val said = deliver(
                    id,
                    JsonObject(
                        mapOf(
                            "id" to JsonPrimitive(id), "name" to JsonPrimitive(item.name), "at" to JsonPrimitive(at),
                            "data" to JsonPrimitive(Base64.getEncoder().encodeToString(part)), "done" to JsonPrimitive(end == all),
                        ),
                    ),
                )
                // Taken out of the message meanwhile.
                if (items.none { it.id == id }) return
                at = end
                change(id) {
                    it.copy(state = if (at < all) State.Sending(at.toFloat() / all) else State.Sent((said as? JsonObject)?.str("path") ?: throw Refusal("Your Mac didn't say where it put it.")))
                }
            } while (at < all)
            copyOf(id).delete()
        } catch (e: Refusal) {
            fail(id, e.text, canRetry = true)
        } catch (_: Exception) {
            // Also a cancelled one: when the connection ends, so does whoever waits for an answer.
            currentCoroutineContext().ensureActive()
            val isThere = copyOf(id).exists()
            fail(id, if (isThere) LOST else "It can't be opened.", canRetry = isThere)
        }
    }

    /** One piece, again when the connection was lost on the way: the Mac puts a piece it has already in the same place. */
    private suspend fun deliver(id: String, with: JsonObject): JsonElement {
        val since = TimeSource.Monotonic.markNow()
        while (true) {
            try {
                return ask("attach", with)
            } catch (lost: NotConnected) {
                if (since.elapsedNow() >= patience) throw lost
                delay(minOf(patience, 500.milliseconds))
                // Taken out of the message meanwhile.
                if (items.none { it.id == id }) throw lost
            }
        }
    }

    private fun fail(id: String, why: String, canRetry: Boolean = false) {
        if (!canRetry) copyOf(id).delete()
        change(id) { it.copy(state = State.Failed(why), canRetry = canRetry) }
    }

    private fun change(id: String, to: (Item) -> Item) {
        items = items.map { if (it.id == id) to(it) else it }
    }

    companion object {
        /** A piece stays below the 1 MB a Mac takes at once: it grows by a third twice on the way, as text and when it is sealed. */
        const val PIECE = 384 * 1024

        /** The Mac takes no more. */
        const val MOST = 100L * 1024 * 1024
        private const val LOST = "The connection to your Mac was lost."

        /** What was left behind when Android ended the app. A photo that is being taken right now stays. */
        fun forgetOld(folder: File) {
            val before = System.currentTimeMillis() - 24 * 60 * 60 * 1000L
            folder.listFiles()?.filter { it.lastModified() < before }?.forEach(File::delete)
        }
    }
}
