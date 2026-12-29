package ai.smoo.smoothflow.app.board

import ai.smoo.smoothflow.app.flow.NotConnected
import ai.smoo.smoothflow.app.flow.Refusal
import ai.smoo.smoothflow.app.flow.str
import java.io.File
import java.io.InputStream
import java.util.Base64
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** Twin of the iPhone's `PhoneFilesTests`; pictures themselves need a phone, see `PhotoTest`. */
class PhoneFilesTest {
    @get:Rule val tmp = TemporaryFolder()

    /** What the Mac was given, and how it answers. */
    private class Mac {
        val pieces = mutableListOf<JsonObject>()
        var answer: suspend (Int) -> Unit = {}
        var path: (String) -> String? = { "/m/$it" }

        suspend fun take(what: String, with: JsonElement): JsonElement {
            assertEquals("attach", what)
            answer(pieces.size)
            pieces += with as JsonObject
            if (!with.getValue("done").jsonPrimitive.boolean) return JsonObject(mapOf("at" to JsonPrimitive(1)))
            return JsonObject(path(with.str("name")!!)?.let { mapOf("path" to JsonPrimitive(it)) }.orEmpty())
        }

        val bytes get() = pieces.fold(ByteArray(0)) { all, p -> all + Base64.getDecoder().decode(p.str("data")) }
    }

    private fun CoroutineScope.files(mac: Mac, piece: Int = 4, patience: Duration = 20.milliseconds) = PhoneFiles(this, tmp.root, piece, { null }, patience, mac::take)
    private fun PhoneFiles.add(name: String, text: String, kind: PhoneFiles.Kind = PhoneFiles.Kind.FILE) = add(name, kind) { text.byteInputStream() }
    private suspend fun PhoneFiles.settle() {
        repeat(500) { if (isSending) delay(5) }
        assertFalse("still sending", isSending)
    }

    private fun failed(why: String) = PhoneFiles.State.Failed(why)

    @Test
    fun aFileGoesInPiecesAndItsPathIntoTheMessage() = runBlocking {
        val mac = Mac()
        val files = files(mac)
        assertTrue(files.canGo("words"))
        assertFalse(files.canGo(" "))
        files.add("a.txt", "0123456789")
        assertFalse("it is not there yet", files.canGo("words"))
        files.settle()
        assertEquals(listOf(0L, 4L, 8L), mac.pieces.map { it.getValue("at").jsonPrimitive.long })
        assertEquals(listOf(false, false, true), mac.pieces.map { it.getValue("done").jsonPrimitive.boolean })
        assertTrue("one id, as the Mac takes it", mac.pieces.map { it.str("id")!! }.distinct().single().matches(Regex("[A-Za-z0-9-]{8,64}")))
        assertEquals("0123456789", String(mac.bytes))
        assertTrue("a file alone will do", files.canGo(""))
        assertEquals("Look at this\n/m/a.txt", files.message(" Look at this "))
        assertEquals("/m/a.txt", files.message("", " "))
        assertEquals("no copy is left here", 0, tmp.root.list()!!.size)
        files.clear()
        assertEquals("x", files.message("x"))
    }

    @Test
    fun aFileOfExactlyOnePieceIsDoneWithIt() = runBlocking {
        val mac = Mac()
        val files = files(mac)
        files.add("a.txt", "0123")
        files.settle()
        assertEquals(1, mac.pieces.size)
        assertTrue(files.isReady)
    }

    @Test
    fun whatWentWrongIsSaidAndItCanBeTriedAgain() = runBlocking {
        val mac = Mac()
        val files = files(mac)
        mac.answer = { if (it == 1) throw NotConnected() }
        files.add("a.txt", "01234567")
        files.settle()
        val id = files.items[0].id
        assertEquals(failed("The connection to your Mac was lost."), files.items[0].state)
        assertTrue(files.items[0].canRetry)
        assertFalse("the message would miss it", files.canGo("words"))
        mac.answer = { throw Refusal("Is its disk full?") }
        files.retry(id)
        files.settle()
        assertEquals(failed("Is its disk full?"), files.items[0].state)
        mac.answer = {}
        mac.pieces.clear()
        files.retry(id)
        files.settle()
        assertEquals("from the start again", "01234567", String(mac.bytes))
        assertEquals(PhoneFiles.State.Sent("/m/a.txt"), files.items[0].state)
        files.retry(id)
        assertEquals("what is there isn't sent twice", 2, mac.pieces.size)
    }

    @Test
    fun aLostConnectionGoesOnAtThePieceItWasAt() = runBlocking {
        val mac = Mac()
        val files = files(mac, patience = 5.seconds)
        var lost = 0
        mac.answer = { if (it == 1 && lost < 2) throw NotConnected().also { lost += 1 } }
        files.add("a.txt", "0123456789")
        files.settle()
        assertEquals(2, lost)
        assertEquals(PhoneFiles.State.Sent("/m/a.txt"), files.items[0].state)
        assertEquals("nothing twice, nothing missing", listOf(0L, 4L, 8L), mac.pieces.map { it.getValue("at").jsonPrimitive.long })
        assertEquals("0123456789", String(mac.bytes))
    }

    @Test
    fun aRefusalIsNotAskedAgain() = runBlocking {
        val mac = Mac()
        val files = files(mac, patience = 5.seconds)
        var asked = 0
        mac.answer = { asked += 1; throw Refusal("Is its disk full?") }
        files.add("a.txt", "0123")
        files.settle()
        assertEquals(1, asked)
        assertEquals(failed("Is its disk full?"), files.items[0].state)
    }

    @Test
    fun whatIsRemovedWhileTheConnectionIsLostIsNotSentAgain() = runBlocking {
        val mac = Mac()
        val files = files(mac, patience = 5.seconds)
        var asked = 0
        mac.answer = { asked += 1; files.clear(); throw NotConnected() }
        files.add("a.txt", "0123")
        delay(1_200)
        assertEquals(1, asked)
        assertTrue(files.items.isEmpty())
        assertEquals(0, tmp.root.list()!!.size)
    }

    @Test
    fun aPhotosNameKeepsItsSeconds() {
        assertEquals("Photo-07.59.12", Photo.stem("Photo-07.59.12.jpg"))
        assertEquals("Photo-07.59.12", Photo.stem("Photo-07.59.12"))
        assertEquals("IMG_1", Photo.stem("IMG_1.HEIC"))
        assertEquals("a.b", Photo.stem("a.b.png"))
        assertEquals("plain", Photo.stem("plain"))
        assertEquals(".jpg", Photo.stem(".jpg"))
        assertEquals("end.", Photo.stem("end."))
    }

    @Test
    fun aMacThatDoesNotSayWhereIsNoSuccess() = runBlocking {
        val mac = Mac().apply { path = { null } }
        val files = files(mac)
        files.add("a.txt", "0123")
        files.settle()
        assertEquals(failed("Your Mac didn't say where it put it."), files.items[0].state)
    }

    @Test
    fun whatCannotBeReadSaysSoAndLeavesNothing() = runBlocking {
        val files = files(Mac())
        files.add("empty", "")
        files.add("gone", PhoneFiles.Kind.FILE) { null }
        files.add("forbidden", PhoneFiles.Kind.FILE) { throw SecurityException() }
        files.add("odd", PhoneFiles.Kind.FILE) { error("some provider's own trouble") }
        files.add("broken", "x", PhoneFiles.Kind.PHOTO)
        files.settle()
        assertEquals(
            listOf("It is empty.", "It can't be opened.", "It can't be opened.", "It can't be opened.", "This phone can't read that picture.").map(::failed),
            files.items.map { it.state },
        )
        assertTrue(files.items.none { it.canRetry })
        assertEquals(0, tmp.root.list()!!.size)
    }

    @Test
    fun aHugeFileIsRefusedAndNotKept() = runBlocking {
        val mac = Mac()
        val files = files(mac)
        var read = 0L
        files.add("movie", PhoneFiles.Kind.FILE) {
            object : InputStream() {
                override fun read() = 1
                override fun read(b: ByteArray, off: Int, len: Int): Int = len.also { read += it }
            }
        }
        files.settle()
        assertEquals(failed("Up to 100 MB works."), files.items[0].state)
        assertTrue("it stops right after the limit", read < PhoneFiles.MOST + 1024 * 1024)
        assertEquals(0, mac.pieces.size)
        assertEquals(0, tmp.root.list()!!.size)
    }

    @Test
    fun aPictureThatIsNoneGoesAsAFile() = runBlocking {
        val mac = Mac()
        val files = files(mac)
        files.add("odd.heic", "abc", PhoneFiles.Kind.PICTURE)
        files.settle()
        assertEquals(listOf("/m/odd.heic"), files.paths)
        assertEquals("abc", String(mac.bytes))
    }

    @Test
    fun aPhotoIsNamedByTheSecond() {
        val now = java.time.LocalTime.of(9, 5, 7)
        assertEquals("Photo-09.05.07.jpg", ai.smoo.smoothflow.app.ui.stamped("Photo", now = now))
        assertEquals("Photo-09.05.07-2.jpg", ai.smoo.smoothflow.app.ui.stamped("Photo", 2, now))
    }

    @Test
    fun whatIsRemovedOnTheWayStopsAndIsNotInTheMessage() = runBlocking {
        val mac = Mac()
        val files = files(mac)
        mac.answer = { if (it == 1) files.clear() }
        files.add("a.txt", "0123456789")
        repeat(100) { if (files.items.isNotEmpty()) delay(5) }
        delay(50)
        assertEquals("the third piece isn't sent", 2, mac.pieces.size)
        assertEquals("x", files.message("x"))
        assertEquals(0, tmp.root.list()!!.size)
    }

    @Test
    fun onlyOldLeftoversGo() {
        val old = tmp.newFile("old").apply { setLastModified(System.currentTimeMillis() - 2 * 24 * 60 * 60 * 1000L) }
        val fresh = tmp.newFile("fresh")
        PhoneFiles.forgetOld(tmp.root)
        assertFalse(old.exists())
        assertTrue(fresh.exists())
        PhoneFiles.forgetOld(File(tmp.root, "none"))
    }
}
