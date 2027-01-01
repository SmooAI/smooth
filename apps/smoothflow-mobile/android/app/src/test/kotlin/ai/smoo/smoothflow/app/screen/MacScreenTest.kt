package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.flow.NotConnected
import ai.smoo.smoothflow.app.flow.Refusal
import ai.smoo.smoothflow.app.guard.FaceProblem
import ai.smoo.smoothflow.app.guard.P256
import ai.smoo.smoothflow.app.guard.PretendKey
import ai.smoo.smoothflow.app.guard.lengthed
import ai.smoo.smoothflow.app.guard.sign
import ai.smoo.smoothflow.app.guard.x963
import ai.smoo.smoothflow.app.store.MemoryText
import java.nio.ByteBuffer
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import okhttp3.Request
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The Mac's half, on its own: what it does with a phone is up to the test. */
private class PretendMac : WebSocket.Factory {
    var signer = P256.generate()
    val allowed = CopyOnWriteArrayList<String>()
    var asks = true

    /** Somebody in between would like to skip the question. */
    var skipsAsking = false
    var refuses: String? = null
    var displays = """{"displays":{"_0":[{"id":1,"name":"One","size":[100,100],"scale":2}]}}"""
    val lines = CopyOnWriteArrayList<Line>()

    override fun newWebSocket(request: Request, listener: WebSocketListener): WebSocket = Line(listener).also(lines::add)

    inner class Line(private val listener: WebSocketListener) : WebSocket {
        private val once = P256.generate()
        private var commit: ScreenLink.Commit? = null
        private lateinit var offer: ScreenLink.Offer
        private var keys: Pair<ByteArray, ByteArray>? = null
        private var sent = 0L
        private var received = 0L
        var isClosed = false
        var digits: String? = null
        lateinit var key: String
        val heard = CopyOnWriteArrayList<String>()

        private fun nonce(n: Long) = ByteBuffer.allocate(12).putInt(0).putLong(n).array()
        private fun aead(k: ByteArray) = com.google.crypto.tink.aead.internal.InsecureNonceChaCha20Poly1305(k)

        fun say(json: String) = raw(aead(keys!!.second).encrypt(nonce(sent++), byteArrayOf(0) + json.toByteArray(), ByteArray(0)))
        fun raw(b: ByteArray) = listener.onMessage(this, b.toByteString())
        fun displays() = say(displays)

        override fun send(bytes: ByteString): Boolean {
            if (isClosed) return false
            val b = bytes.toByteArray()
            refuses?.let {
                listener.onMessage(this, """{"error":"$it"}""")
                return true
            }
            val c = commit
            if (c == null) {
                commit = Json.decodeFromString<ScreenLink.Commit>(String(b)).also { mine ->
                    val name = "Mac"
                    val said = lengthed(listOf("smoothflow-screen/1/offer".toByteArray(), name.toByteArray(), signer.x963, once.x963, ScreenLink.bytes(mine.hash)))
                    offer = ScreenLink.Offer(name, FlowE2E.b64(signer.x963), FlowE2E.b64(once.x963), FlowE2E.b64(signer.sign(said)))
                }
                raw(Json.encodeToString(offer).toByteArray())
                return true
            }
            if (keys == null) {
                val r = Json.decodeFromString<ScreenLink.Reveal>(String(b))
                assertEquals(c, r.commit)
                key = r.key
                val transcript = ScreenLink.transcript(c, offer)
                val both = P256.agree(once.private, ScreenLink.bytes(r.key)) + P256.agree(once.private, ScreenLink.bytes(r.once))
                keys = FlowE2E.hkdf(transcript, both, "smoothflow-screen/1/phone".toByteArray()) to FlowE2E.hkdf(transcript, both, "smoothflow-screen/1/mac".toByteArray())
                digits = ScreenLink.digits(transcript)
                return true
            }
            heard += String(aead(keys!!.first).decrypt(nonce(received++), b, ByteArray(0)))
            if (heard.size == 1) if (r() in allowed || skipsAsking) displays() else if (asks) say("""{"asking":{}}""")
            return true
        }

        private fun r() = key
        fun allow() {
            allowed += key
            displays()
        }

        override fun send(text: String) = false
        override fun close(code: Int, reason: String?): Boolean = true.also { isClosed = true }
        override fun cancel() { isClosed = true }
        override fun queueSize() = 0L
        override fun request() = Request.Builder().url("http://mac").build()
    }
}

class MacScreenTest {
    private val main = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val scope = CoroutineScope(SupervisorJob() + main)
    private val face = PretendKey()
    private val saved = MemoryText()
    private val mac = PretendMac()

    @After
    fun end() = main.close()

    private object NoPictures : PictureTaker {
        override fun take(p: ScreenTalk.Picture) = Unit
        override fun release() = Unit
    }

    private fun screen(address: suspend () -> String = { "ws://mac/ws" }) = MacScreen(scope, "p", "m", "Pixel", face, saved, { _, _, _ -> NoPictures }, mac, address)

    private val one = ScreenTalk.Display(1, "One", Extent(2560.0, 1440.0), 2.0)
    private val two = ScreenTalk.Display(2, "Two", Extent(1920.0, 1080.0), 1.0)

    private fun seen() = screen().apply {
        resized(Extent(400.0, 800.0))
        began(listOf(one, two))
    }

    private fun usable(): Pair<MacScreen, MutableList<ScreenTalk.FromPhone>> {
        val said = ArrayList<ScreenTalk.FromPhone>()
        val s = screen()
        s.onSay = { if (it !is ScreenTalk.FromPhone.See) said += it }
        s.resized(Extent(400.0, 800.0))
        s.began(
            listOf(
                ScreenTalk.Display(ScreenTalk.EVERYTHING, "All displays", Extent(4480.0, 1440.0), 2.0, Spot(0.0, 0.0), true),
                one.copy(id = 5, origin = Spot(0.0, 0.0), takesInput = true),
                two.copy(id = 6, origin = Spot(2560.0, 0.0), takesInput = true),
            ),
        )
        return s to said
    }

    private fun MacScreen.frame(now: Double) = tick(1.0 / 60, now, 3.0, false)
    private fun assertSpot(want: Spot, got: Spot?) {
        assertEquals(want.x, got!!.x, 1e-6)
        assertEquals(want.y, got.y, 1e-6)
    }

    // The connection

    private suspend fun MacScreen.reaches(what: String, done: (MacScreen.State) -> Boolean) {
        withTimeoutOrNull(5000) { while (!withContext(main) { done(state) }) delay(5) } ?: error("$what, but it is $state")
    }

    private suspend fun go(s: MacScreen) = withContext(main) { s.open() }
    private suspend fun kept(): Map<String, KnownMac> = saved.read()?.let { Json.decodeFromString(it) } ?: emptyMap()

    @Test
    fun `the first time both show the same digits, then never again`() = runBlocking {
        val s = screen()
        go(s)
        s.reaches("it compares") { it is MacScreen.State.Compare }
        assertEquals(MacScreen.State.Compare(mac.lines[0].digits!!), s.state)
        assertTrue("kept as asked before the digits show", kept().getValue("m").isAsked)
        mac.lines[0].allow()
        s.reaches("it is live") { it == MacScreen.State.Live }
        assertFalse(kept().getValue("m").isAsked)
        assertEquals(listOf("See Mac's screen"), face.reasons)
        withContext(main) { s.close() }
        val again = screen()
        go(again)
        again.reaches("it is live at once") { it == MacScreen.State.Live }
        assertEquals("the same key", mac.lines[0].key, mac.lines[1].key)
        assertEquals(1, face.keys.size)
    }

    @Test
    fun `leaving to answer on the Mac doesn't end it`() = runBlocking {
        val s = screen()
        go(s)
        s.reaches("it compares") { it is MacScreen.State.Compare }
        withContext(main) { s.left() }
        assertTrue("the digits stay", s.state is MacScreen.State.Compare)
        assertTrue(mac.lines[0].isClosed)
        mac.allowed += mac.lines[0].key
        withContext(main) { s.back() }
        s.reaches("it is live") { it == MacScreen.State.Live }
        assertEquals(mac.lines[0].key, mac.lines[1].key)
        withContext(main) { s.left() }
        assertEquals(MacScreen.State.Over("Closed while you were in another app."), s.state)
    }

    @Test
    fun `a Mac that doesn't ask a new phone isn't believed`() = runBlocking {
        mac.skipsAsking = true
        val s = screen()
        go(s)
        s.reaches("it ends") { it is MacScreen.State.Over }
        assertEquals(MacScreen.State.Over("Your Mac didn't ask about this phone. Connect again and compare the numbers."), s.state)
        assertTrue(kept().isEmpty())
    }

    @Test
    fun `another Mac than the known one is refused before a finger is asked for`() = runBlocking {
        val s = screen()
        go(s)
        s.reaches("it compares") { it is MacScreen.State.Compare }
        mac.lines[0].allow()
        s.reaches("it is live") { it == MacScreen.State.Live }
        withContext(main) { s.close() }
        mac.signer = P256.generate()
        go(s)
        s.reaches("it ends") { it is MacScreen.State.Over }
        assertEquals(MacScreen.State.Over("This isn't the Mac you allowed before. If you set it up again, tap \"Forget the Mac from before\", then compare the numbers.", isOtherMac = true), s.state)
        assertEquals(1, face.reasons.size)
        assertEquals("the right one is still known", 1, kept().size)
        withContext(main) { s.forget() }
        assertTrue(face.keys.isEmpty())
        go(s)
        s.reaches("the new one is compared") { it is MacScreen.State.Compare }
    }

    @Test
    fun `forgetting one Mac's screen leaves the others`() = runBlocking {
        fun known(blob: String) = KnownMac("AQ==", FlowE2E.b64(blob.toByteArray()), "Aw==")
        val a = face.make()
        val b = face.make()
        val all = mapOf("a" to known(String(a.blob)), "b" to known(String(b.blob)))
        saved.write(Json.encodeToString(all))
        MacScreen.forget("c", saved, face)
        assertEquals(all, kept())
        MacScreen.forget("a", saved, face)
        assertEquals(all - "a", kept())
        assertEquals("only its own key", setOf(String(b.blob)), face.keys.keys.toSet())
    }

    @Test
    fun `another Mac than the one that was asking is forgotten`() = runBlocking {
        val s = screen()
        go(s)
        s.reaches("it compares") { it is MacScreen.State.Compare }
        withContext(main) { s.left() }
        mac.signer = P256.generate()
        withContext(main) { s.back() }
        s.reaches("it ends") { it is MacScreen.State.Over }
        assertEquals(MacScreen.State.Over("Your Mac didn't answer as before. Connect again and compare the numbers."), s.state)
        assertTrue(kept().isEmpty())
    }

    @Test
    fun `a no from the Mac forgets the key`() = runBlocking {
        val s = screen()
        go(s)
        s.reaches("it compares") { it is MacScreen.State.Compare }
        mac.lines[0].say("""{"ended":{"_0":"The person at the Mac said no."}}""")
        s.reaches("it ends") { it == MacScreen.State.Over("The person at the Mac said no.") }
        assertTrue(kept().isEmpty())
        withTimeoutOrNull(2000) { while (face.keys.isNotEmpty()) delay(5) }
        assertTrue("no key stays that nobody asks for", face.keys.isEmpty())
    }

    @Test
    fun `new fingers make it a new phone`() = runBlocking {
        val s = screen()
        go(s)
        s.reaches("it compares") { it is MacScreen.State.Compare }
        mac.lines[0].allow()
        s.reaches("it is live") { it == MacScreen.State.Live }
        withContext(main) { s.close() }
        face.problem = FaceProblem.Changed()
        go(s)
        s.reaches("it ends") { it is MacScreen.State.Over }
        assertEquals(MacScreen.State.Over("The fingerprints or faces on this phone were changed. Connect again; your Mac will ask once more."), s.state)
        assertTrue(kept().isEmpty())
        face.problem = null
        go(s)
        s.reaches("it compares again") { it is MacScreen.State.Compare }
        assertNotEquals(mac.lines[0].key, mac.lines.last().key)
    }

    @Test
    fun `without a finger nothing is shown`() = runBlocking {
        face.problem = FaceProblem.Cancelled()
        val s = screen()
        go(s)
        s.reaches("it ends") { it == MacScreen.State.Over("Your fingerprint is needed to see your Mac's screen.") }
        assertNull(mac.lines[0].digits)
    }

    @Test
    fun `a changed message ends it`() = runBlocking {
        val s = screen()
        go(s)
        s.reaches("it compares") { it is MacScreen.State.Compare }
        mac.lines[0].raw(ByteArray(40))
        s.reaches("it ends") { it == MacScreen.State.Over("The connection was tampered with.") }
        assertTrue(mac.lines[0].isClosed)
    }

    @Test
    fun `without the Mac it says so`() = runBlocking {
        val why = listOf<Pair<Exception, String>>(Refusal("Not now.") to "Not now.", NotConnected() to "This phone isn't connected to your Mac right now.", java.io.IOException("x") to "The connection to your Mac was lost.")
        for ((e, text) in why) {
            val s = screen { throw e }
            go(s)
            s.reaches(text) { it == MacScreen.State.Over(text) }
        }
        mac.refuses = "This took too long. Try again."
        val s = screen()
        go(s)
        s.reaches("the daemon's words") { it == MacScreen.State.Over("This took too long. Try again.") }
    }

    // Looking

    @Test
    fun `it goes after the pointer until it is moved by hand`() {
        val s = seen()
        s.moved(1, Spot(2500.0, 1400.0))
        repeat(120) { s.frame(it.toDouble()) }
        // Live comes from began().
        assertTrue(Spot(2500.0, 1400.0) in s.window!!.rect)
        s.follows = false
        val there = s.window
        s.moved(1, Spot(10.0, 10.0))
        repeat(120) { s.frame(200.0 + it) }
        assertEquals(there, s.window)
    }

    @Test
    fun `the pointer on another display takes it along`() {
        val s = seen()
        s.moved(2, Spot(5.0, 5.0))
        assertEquals(2L, s.display?.id)
        s.follows = false
        s.moved(1, Spot(5.0, 5.0))
        assertEquals(2L, s.display?.id)
        assertNull("it isn't on what is shown", s.pointer)
    }

    @Test
    fun `the same look isn't asked for twice, nor too often`() {
        val s = seen()
        val looks = ArrayList<ScreenTalk.FromPhone>()
        s.onSay = looks::add
        s.follows = false
        s.frame(1.0)
        s.frame(2.0)
        assertEquals(1, looks.size)
        s.window = s.window!!.pinch(3.0, Spot(0.0, 0.0))
        s.tick(0.01, 2.1, 3.0, isPinching = true)
        s.window = s.window!!.pinch(3.5, Spot(0.0, 0.0))
        s.tick(0.01, 2.2, 3.0, isPinching = true)
        assertEquals("not at every step of a pinch", 2, looks.size)
        s.tick(0.01, 2.3, 3.0, isPinching = false)
        assertEquals(3, looks.size)
    }

    @Test
    fun `a rotated phone keeps its place, or all of it`() {
        val s = seen()
        s.window = s.window!!.drag(-300.0, 0.0)
        val before = s.window!!
        s.resized(Extent(800.0, 400.0))
        assertEquals(before.zoom, s.window!!.zoom, 1e-9)
        assertEquals(before.center.x, s.window!!.center.x, 1.0)
        s.zoomOut(true)
        assertTrue(s.seesAll)
        for (v in listOf(Extent(400.0, 800.0), Extent(800.0, 400.0))) {
            s.resized(v)
            assertEquals(s.window!!.whole, s.window!!.zoom, 1e-9)
        }
        s.zoomOut(false)
        assertFalse(s.seesAll)
    }

    @Test
    fun `the keyboard doesn't make it smaller`() {
        val (s, _) = usable()
        s.zoomOut(true)
        val zoom = s.window!!.zoom
        s.resized(Extent(400.0, 90.0))
        s.resized(Extent(400.0, 800.0))
        assertEquals(zoom, s.window!!.zoom, 1e-9)
    }

    @Test
    fun `every picture is counted for the Mac`() {
        val (s, said) = usable()
        s.show(MacScreen.Shown(7, 99, Area(0.0, 0.0, 1.0, 1.0)))
        assertEquals(listOf(ScreenTalk.FromPhone.Drew(7)), said)
    }

    // Using

    @Test
    fun `all displays show first and the pointer stays in the middle`() {
        val (s, said) = usable()
        assertEquals(ScreenTalk.EVERYTHING, s.display?.id)
        s.moved(5, Spot(1.0, 1.0))
        assertEquals("a word from before the Mac knew what is shown", ScreenTalk.EVERYTHING, s.display?.id)
        s.moved(0, Spot(1000.0, 700.0))
        repeat(200) { s.frame(it / 60.0) }
        assertSpot(Spot(200.0, 400.0), s.window!!.inView(Spot(1000.0, 700.0)))
        // The finger's way, at once.
        s.move(50.0, -20.0, 0.0)
        s.frame(10.0)
        assertSpot(Spot(1050.0, 680.0), s.pointer)
        assertSpot(Spot(200.0, 400.0), s.window!!.inView(Spot(1050.0, 680.0)))
        assertEquals(listOf<ScreenTalk.FromPhone>(ScreenTalk.FromPhone.Point(0, Spot(1050.0, 680.0))), said)
    }

    @Test
    fun `an old word from the Mac doesn't pull the pointer back`() {
        val (s, _) = usable()
        s.moved(0, Spot(1000.0, 700.0))
        s.move(100.0, 0.0, 0.0)
        s.frame(10.0)
        s.moved(0, Spot(1020.0, 700.0))
        s.frame(10.1)
        assertSpot(Spot(1100.0, 700.0), s.pointer)
        // In the end it is where the Mac has it.
        s.frame(12.0)
        assertSpot(Spot(1020.0, 700.0), s.pointer)
        s.moved(0, Spot(30.0, 40.0))
        assertSpot(Spot(30.0, 40.0), s.pointer)
    }

    @Test
    fun `a click is where the pointer is shown`() {
        val (s, said) = usable()
        s.moved(0, Spot(1000.0, 700.0))
        s.move(10.0, 0.0, 0.0)
        s.click(ScreenTalk.Button.RIGHT)
        assertEquals(listOf(ScreenTalk.FromPhone.Point(0, Spot(1010.0, 700.0)), ScreenTalk.FromPhone.Press(ScreenTalk.Button.RIGHT, true), ScreenTalk.FromPhone.Press(ScreenTalk.Button.RIGHT, false)), said)
    }

    @Test
    fun `a quick finger goes further`() {
        val (s, _) = usable()
        s.moved(0, Spot(1000.0, 700.0))
        s.move(10.0, 0.0, 2000.0)
        assertSpot(Spot(1025.0, 700.0), s.pointer)
    }

    @Test
    fun `a fling scrolls on and ends`() {
        val (s, said) = usable()
        s.scroll(0.0, 10.5)
        s.frame(1.0)
        assertEquals(listOf<ScreenTalk.FromPhone>(ScreenTalk.FromPhone.Scroll(Extent(0.0, 10.0))), said)
        s.fling(0.0, 1000.0)
        repeat(300) { s.frame(2 + it / 60.0) }
        assertEquals(290.0, said.filterIsInstance<ScreenTalk.FromPhone.Scroll>().sumOf { it.by.height }, 25.0)
        val count = said.size
        s.frame(20.0)
        assertEquals(count, said.size)
        s.fling(0.0, 100.0)
        s.frame(21.0)
        assertEquals("too slow to go on", count, said.size)
    }

    @Test
    fun `a Mac that only shows is not used`() {
        val s = seen()
        val said = ArrayList<ScreenTalk.FromPhone>()
        s.onSay = said::add
        s.click()
        s.type("secret")
        s.key("return")
        assertTrue(said.isEmpty())
    }

    // The keyboard

    // Agents

    private val window = ScreenTalk.Display(ScreenTalk.AGENT_WINDOW, "Notes", Extent(800.0, 600.0), 2.0, Spot(2700.0, 100.0), false)
    private val ivy = ScreenTalk.Agents.Work("ivy", "Notes")
    private fun work(isHeld: Boolean = false, at: ScreenTalk.Display? = window) = ScreenTalk.Agents(ivy, isHeld = isHeld, window = at)

    /** A Mac with two displays that tells about agents, and what this phone said to it. */
    private fun telling(takesInput: Boolean = true): Pair<MacScreen, MutableList<ScreenTalk.FromPhone>> {
        val said = ArrayList<ScreenTalk.FromPhone>()
        val s = screen()
        s.onSay = { if (it !is ScreenTalk.FromPhone.See) said += it }
        s.resized(Extent(400.0, 800.0))
        s.began(
            listOf(ScreenTalk.Display(ScreenTalk.EVERYTHING, "All displays", Extent(4480.0, 1440.0), 2.0, Spot(0.0, 0.0)), one.copy(id = 5, origin = Spot(0.0, 0.0)), two.copy(id = 6, origin = Spot(2560.0, 0.0)))
                .map { it.copy(takesInput = takesInput, tellsAgents = true) },
        )
        return s to said
    }

    private fun assertSeesAllOfTheWindow(s: MacScreen) {
        val r = s.window!!.rect
        assertTrue("$r", r.x <= 140 && r.right >= 940 && r.y <= 100 && r.bottom >= 700)
    }

    @Test
    fun `only a Mac that tells is asked about agents`() {
        val (old, before) = usable()
        for (i in 0 until 100) old.frame(i.toDouble())
        assertFalse("an older Mac gives up on it", ScreenTalk.FromPhone.Agents in before)
        assertNull(old.agents)
        val (s, said) = telling()
        assertEquals(listOf(ScreenTalk.FromPhone.Agents), said)
        // Now and then, so that the Mac knows this phone is still there.
        for (i in 0 until 60) s.frame(100.0 + i)
        assertEquals(3, said.count { it == ScreenTalk.FromPhone.Agents })
    }

    @Test
    fun `watching shows all of the window and clicks nothing`() {
        val (s, said) = telling()
        s.moved(0, Spot(100.0, 100.0))
        s.heard(work())
        assertFalse("not by itself", s.isWatching)
        s.watch(true)
        assertTrue(s.isWatching)
        assertEquals(0.5, s.window!!.zoom, 0.0)
        assertNull(s.pointer)
        s.moved(5, Spot(1.0, 1.0))
        assertTrue("the Mac's pointer has no part in it", s.isWatching)
        s.click()
        s.type("a")
        s.key("return")
        assertEquals(listOf(ScreenTalk.FromPhone.Agents), said)
        // It grows on the Mac: still all of it. Closer up it stays as close.
        s.heard(work(at = window.copy(size = Extent(1600.0, 1200.0))))
        assertEquals(0.25, s.window!!.zoom, 0.0)
        s.window = s.window!!.pinch(1.0, Spot(0.0, 0.0))
        s.heard(work())
        assertEquals(1.0, s.window!!.zoom, 0.0)
        s.watch(false)
        assertEquals(ScreenTalk.EVERYTHING, s.display!!.id)
    }

    @Test
    fun `the window gone it is the screen again`() {
        val (s, _) = telling()
        s.heard(work())
        s.watch(true)
        s.heard(ScreenTalk.Agents())
        assertEquals(ScreenTalk.EVERYTHING, s.display!!.id)
        assertTrue(s.window != null)
    }

    @Test
    fun `taking over goes to the window on its display and back`() {
        val (s, said) = telling()
        s.heard(work())
        s.watch(true)
        s.takeOver()
        assertTrue("until the Mac says that agents wait", s.isWatching)
        s.heard(work(isHeld = true))
        assertEquals(6L, s.display!!.id)
        assertTrue(s.isUsable)
        s.frame(10.0)
        assertSpot(Spot(540.0, 400.0), s.pointer)
        assertSeesAllOfTheWindow(s)
        assertEquals(listOf(ScreenTalk.FromPhone.TakeOver, ScreenTalk.FromPhone.Point(6, Spot(540.0, 400.0))), said.takeLast(2))
        // It stays where the person goes from there.
        s.choose(s.displays[1])
        s.heard(work(isHeld = true))
        assertEquals(5L, s.display!!.id)
        s.handBack()
        s.heard(work(isHeld = true))
        assertEquals("the Mac hasn't heard it yet", 5L, s.display!!.id)
        s.heard(work())
        assertTrue(s.isWatching)
        assertEquals(ScreenTalk.FromPhone.HandBack, said.last())
        s.stopAgents()
        assertEquals(ScreenTalk.FromPhone.StopAgents, said.last())
    }

    /** The Mac drops what is clicked while it thinks the phone looks at the window. */
    @Test
    fun `the Mac hears where it looks before the pointer`() {
        val (s, _) = telling()
        val said = ArrayList<ScreenTalk.FromPhone>()
        s.onSay = said::add
        s.heard(work())
        s.watch(true)
        s.frame(10.0)
        s.takeOver()
        s.heard(work(isHeld = true))
        said.clear()
        s.frame(10.01)
        assertEquals("$said", 6L, (said.first() as ScreenTalk.FromPhone.See).look.display)
        assertTrue("$said", ScreenTalk.FromPhone.Point(6, Spot(540.0, 400.0)) in said)
    }

    @Test
    fun `taken over at the Mac, a phone elsewhere stays there`() {
        val (s, _) = telling()
        s.choose(s.displays[1])
        s.heard(work())
        s.heard(work(isHeld = true))
        assertEquals(5L, s.display!!.id)
    }

    @Test
    fun `from Home it goes to the agent`() {
        val (s, _) = telling()
        s.goesToAgent = true
        s.heard(ScreenTalk.Agents(question = ScreenTalk.Agents.Question("q", "ivy", "Notes", false)))
        assertFalse(s.isWatching)
        s.heard(work())
        assertTrue(s.isWatching)
        s.watch(false)
        s.heard(work())
        assertFalse("once", s.isWatching)
    }

    @Test
    fun `a Mac that is only seen shows what was taken over`() {
        val (s, said) = telling(takesInput = false)
        s.heard(work())
        s.takeOver()
        s.heard(work(isHeld = true))
        assertEquals(6L, s.display!!.id)
        s.frame(10.0)
        assertSeesAllOfTheWindow(s)
        assertEquals(listOf(ScreenTalk.FromPhone.Agents, ScreenTalk.FromPhone.TakeOver), said)
    }

    @Test
    fun `an answer names its question`() {
        val (s, said) = telling()
        val q = ScreenTalk.Agents.Question("q-1", "ivy", "Mail", true)
        s.answer(q, ScreenTalk.Answer.ALWAYS)
        assertEquals("not offered for such an app", listOf(ScreenTalk.FromPhone.Agents), said)
        s.answer(q, ScreenTalk.Answer.ONCE)
        assertEquals(ScreenTalk.FromPhone.Answer("q-1", ScreenTalk.Answer.ONCE), said.last())
        s.answer(q.copy(isSensitive = false), ScreenTalk.Answer.ALWAYS)
        assertEquals(ScreenTalk.FromPhone.Answer("q-1", ScreenTalk.Answer.ALWAYS), said.last())
    }

    /** Over the sealed line, from another app and back. */
    @Test
    fun `coming back it goes to the agent again`() = runBlocking {
        val shown = """{"displays":{"_0":[{"id":1,"name":"One","size":[100,100],"scale":2,"origin":[0,0],"takesInput":true,"tellsAgents":true}]}}"""
        val at = """{"agents":{"_0":{"isHeld":false,"work":{"agent":"ivy","app":"Notes"},"window":{"id":4294967295,"name":"Notes","size":[80,60],"scale":2,"origin":[10,10],"takesInput":false}}}}"""
        mac.displays = shown
        val s = screen()
        go(s)
        s.reaches("it compares") { it is MacScreen.State.Compare }
        mac.lines[0].allow()
        s.reaches("it is live") { it == MacScreen.State.Live }
        mac.lines[0].hears("""{"agents":{}}""")
        mac.lines[0].say(at)
        s.reaches("it knows of ivy") { s.agents?.work == ivy }
        withContext(main) {
            s.watch(true)
            s.left()
        }
        assertTrue(s.state is MacScreen.State.Over)
        withContext(main) { s.back() }
        s.reaches("it is live again") { it == MacScreen.State.Live }
        assertNull("nothing is left from before", s.agents)
        mac.lines[1].hears("""{"agents":{}}""")
        mac.lines[1].say(at)
        s.reaches("it watches again") { s.isWatching }
        withContext(main) { s.close() }
    }

    private suspend fun PretendMac.Line.hears(what: String) {
        withTimeoutOrNull(5000) { while (what !in heard) delay(5) } ?: error("it heard $heard")
    }

    @Test
    fun `a shortcut is one, once`() {
        val (s, said) = usable()
        val keys = MacKeys(s)
        fun new() = said.map { (it as? ScreenTalk.FromPhone.Key)?.name ?: "type ${(it as ScreenTalk.FromPhone.Type).text}" }.also { said.clear() }
        keys.type("hi")
        keys.type("\n")
        assertEquals(listOf("type hi", "return"), new())
        keys.hold("cmd")
        keys.type("c")
        keys.type("c")
        assertEquals(listOf("cmd+c", "type c"), new())
        keys.hold("cmd")
        keys.hold("ctrl")
        keys.type("F")
        assertEquals(listOf("ctrl+shift+cmd+f"), new())
        keys.hold("shift")
        keys.type("ä")
        assertEquals(listOf("type Ä"), new())
        keys.hold("cmd")
        keys.type(" ")
        assertEquals(listOf("cmd+space"), new())
        keys.hold("cmd")
        keys.hold("cmd")
        keys.press("left")
        assertEquals("tapped twice is off", listOf("left"), new())
    }

    @Test
    fun `a real keyboard is the Mac's`() {
        val (s, said) = usable()
        val keys = MacKeys(s)
        fun typed(code: Int, c: Char? = null, cmd: Boolean = false, alt: Boolean = false, shift: Boolean = false) = keys.typed(code, c?.code ?: 0, cmd, false, alt, shift)
        assertTrue(typed(android.view.KeyEvent.KEYCODE_A, 'A', shift = true))
        assertTrue(typed(android.view.KeyEvent.KEYCODE_S, 'S', cmd = true, shift = true))
        assertTrue(typed(android.view.KeyEvent.KEYCODE_DPAD_LEFT, alt = true))
        assertTrue(typed(android.view.KeyEvent.KEYCODE_ENTER, '\n'))
        assertFalse("the phone's own", typed(android.view.KeyEvent.KEYCODE_VOLUME_UP))
        assertEquals(
            listOf(ScreenTalk.FromPhone.Type("A"), ScreenTalk.FromPhone.Key("shift+cmd+s"), ScreenTalk.FromPhone.Key("alt+left"), ScreenTalk.FromPhone.Key("return")),
            said,
        )
        assertTrue(keys.held.isEmpty())
    }

    // The fingers

    private inner class Hand(val s: MacScreen, val said: List<ScreenTalk.FromPhone>) {
        var now = 100.0
        var holds = 0
        val fingers = Fingers(s) { holds++ }
        fun at(vararg p: Pair<Double, Double>) = fingers.at(now, p.mapIndexed { i, (x, y) -> Fingers.Finger(i.toLong(), Spot(x, y)) })
        fun wait(seconds: Double) {
            now += seconds
            fingers.tick(now)
            s.frame(now)
        }
        fun tap(vararg p: Pair<Double, Double>) {
            at(*p)
            wait(0.05)
            at()
            wait(0.05)
        }
        val clicks get() = said.filterIsInstance<ScreenTalk.FromPhone.Press>().map { "${it.button} ${it.isDown}" }
    }

    private fun hand() = usable().let { (s, said) ->
        s.moved(0, Spot(1000.0, 700.0))
        Hand(s, said)
    }

    @Test
    fun `a tap clicks, two fingers click right`() {
        val h = hand()
        h.tap(100.0 to 100.0)
        assertEquals(listOf("LEFT true", "LEFT false"), h.clicks)
        h.tap(100.0 to 100.0, 200.0 to 100.0)
        assertEquals(listOf("LEFT true", "LEFT false", "RIGHT true", "RIGHT false"), h.clicks)
        h.tap(100.0 to 100.0, 200.0 to 100.0, 300.0 to 100.0)
        assertEquals("three are nothing", 4, h.clicks.size)
    }

    @Test
    fun `fingers that come and go one after another are still one tap of two`() {
        val h = hand()
        h.at(100.0 to 100.0)
        h.wait(0.03)
        h.at(100.0 to 100.0, 200.0 to 100.0)
        h.wait(0.03)
        h.at(100.0 to 100.0)
        h.wait(0.02)
        h.at()
        assertEquals(listOf("RIGHT true", "RIGHT false"), h.clicks)
    }

    @Test
    fun `a drag moves the pointer and clicks nothing`() {
        val h = hand()
        h.at(100.0 to 100.0)
        for (i in 1..20) {
            h.wait(0.05)
            h.at(100.0 + i * 5 to 100.0)
        }
        h.at()
        h.wait(0.1)
        assertEquals(1100.0, h.s.pointer!!.x, 1.0)
        assertTrue(h.clicks.isEmpty())
    }

    @Test
    fun `holding drags, and lets go at the end`() {
        val h = hand()
        h.at(100.0 to 100.0)
        h.wait(0.5)
        assertEquals(1, h.holds)
        assertEquals(listOf("LEFT true"), h.clicks)
        h.at(160.0 to 100.0)
        h.wait(0.1)
        assertEquals(1060.0, h.s.pointer!!.x, 1e-6)
        h.at()
        assertEquals(listOf("LEFT true", "LEFT false"), h.clicks)
    }

    @Test
    fun `holding counts though the phone was busy`() {
        val h = hand()
        h.at(100.0 to 100.0)
        h.now += 0.6
        h.at(130.0 to 100.0)
        assertEquals(listOf("LEFT true"), h.clicks)
        assertEquals(1030.0, h.s.pointer!!.x, 1e-6)
    }

    @Test
    fun `a hold that is interrupted leaves no button down`() {
        for (end in listOf<Hand.() -> Unit>({ fingers.cancel() }, { at(100.0 to 100.0, 200.0 to 200.0) })) {
            val h = hand()
            h.at(100.0 to 100.0)
            h.wait(0.5)
            h.end()
            assertEquals(listOf("LEFT true", "LEFT false"), h.clicks)
            h.at()
            assertEquals(2, h.clicks.size)
        }
    }

    @Test
    fun `two fingers scroll or zoom, not both`() {
        val h = hand()
        val zoom = h.s.window!!.zoom
        h.at(100.0 to 300.0, 200.0 to 300.0)
        for (i in 1..10) {
            h.wait(0.016)
            h.at(100.0 to 300.0 - i * 10, 200.0 + i to 300.0 - i * 10)
        }
        h.at()
        h.wait(0.016)
        assertEquals(zoom, h.s.window!!.zoom, 1e-9)
        assertTrue(h.said.filterIsInstance<ScreenTalk.FromPhone.Scroll>().sumOf { it.by.height } <= -80)
        val before = h.said.filterIsInstance<ScreenTalk.FromPhone.Scroll>().size
        h.wait(0.05)
        assertTrue("it goes on for a moment", h.said.filterIsInstance<ScreenTalk.FromPhone.Scroll>().size > before)

        val z = hand()
        z.at(150.0 to 300.0, 250.0 to 300.0)
        for (i in 1..10) {
            z.wait(0.016)
            z.at(150.0 - i * 5 to 300.0, 250.0 + i * 5 to 300.0)
            assertTrue(i < 3 || z.fingers.isPinching)
        }
        z.at()
        z.wait(0.1)
        assertFalse(z.fingers.isPinching)
        assertEquals(zoom * 2, z.s.window!!.zoom, 1e-6)
        assertTrue(z.said.none { it is ScreenTalk.FromPhone.Scroll })
        assertTrue(h.clicks.isEmpty() && z.clicks.isEmpty())
    }

    @Test
    fun `where one can only look, fingers move the picture`() {
        val s = seen()
        val h = Hand(s, ArrayList())
        val before = s.window!!
        h.at(200.0 to 200.0)
        h.wait(0.05)
        h.at(100.0 to 200.0)
        h.wait(0.05)
        h.at()
        assertFalse(s.follows)
        assertEquals(before.center.x + 100, s.window!!.center.x, 1e-6)
        h.tap(200.0 to 200.0)
        h.tap(202.0 to 200.0)
        assertTrue("twice shows all of it", s.seesAll)
        h.wait(1.0)
        h.tap(200.0 to 200.0)
        h.wait(1.0)
        h.tap(200.0 to 200.0)
        assertTrue("too slow for twice", s.seesAll)
        val all = s.window!!.zoom
        h.at(150.0 to 300.0, 250.0 to 300.0)
        h.wait(0.05)
        h.at(100.0 to 300.0, 300.0 to 300.0)
        h.at()
        assertEquals(all * 2, s.window!!.zoom, 1e-6)
    }
}
