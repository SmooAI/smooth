package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.terminal.GhosttyTerminalModel
import ai.smoo.smoothflow.app.terminal.TerminalController
import ai.smoo.smoothflow.app.terminal.TerminalModel
import ai.smoo.smoothflow.app.terminal.TerminalScreen
import ai.smoo.smoothflow.app.terminal.TerminalTheme
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** A terminal is freed on the one thread that uses it, after everything else, however it is left. */
@RunWith(AndroidJUnit4::class)
class TerminalLeaveTest {
    /** The real one, and who called it for what. */
    private class Watched(private val real: TerminalModel) : TerminalModel {
        val calls = CopyOnWriteArrayList<Pair<String, String>>()
        val drawn = CountDownLatch(1)
        val closed = CountDownLatch(1)

        private fun <T> call(what: String, of: () -> T): T {
            calls += what to Thread.currentThread().let { "${it.name} ${it.id}" }
            return of()
        }

        override val size get() = real.size
        override fun feed(bytes: ByteArray) = call("feed") { real.feed(bytes) }
        override fun resize(cols: Int, rows: Int, cellWidthPx: Int, cellHeightPx: Int) = call("resize") { real.resize(cols, rows, cellWidthPx, cellHeightPx) }
        override fun scroll(delta: Int) = call("scroll") { real.scroll(delta) }
        override fun encodePaste(text: String) = call("paste") { real.encodePaste(text) }
        override fun setTheme(theme: TerminalTheme) = call("theme") { real.setTheme(theme) }
        override fun screen(): TerminalScreen? = call("screen") { real.screen() }.also { drawn.countDown() }
        override fun close() = call("close") { real.close() }.also { closed.countDown() }
    }

    private object Nowhere : TerminalController.Link {
        override fun attach(cols: Int, rows: Int, sink: (ByteArray) -> Unit) = Unit
        override fun resize(cols: Int, rows: Int) = Unit
        override fun detach() = Unit
        override fun input(bytes: ByteArray) = Unit
    }

    private fun onMain(what: () -> Unit) = InstrumentationRegistry.getInstrumentation().runOnMainSync(what)

    @Test
    fun leavingRightAfterOutputFreesItLastAndOnItsOwnThread() = repeat(12) { round ->
        val model = Watched(checkNotNull(GhosttyTerminalModel.create(80, 24)) { "no libghostty-vt" })
        val it = TerminalController(model, Nowhere)
        onMain {
            it.setTheme(TerminalTheme.DARK)
            it.setGrid(100, 30, 10, 20)
            it.typed("x")
            it.paste("words")
            it.scrollBy(-3)
        }
        it.onOutput("ready".toByteArray())
        assertTrue("round $round: nothing was drawn", model.drawn.await(10, TimeUnit.SECONDS))
        // The Mac goes on talking while the page is left, and after.
        val talking = thread { repeat(400) { n -> it.onOutput("line $n\r\n".toByteArray()) } }
        onMain {
            it.onOutput("last\r\n".toByteArray())
            it.write("late")
            it.close()
            it.close()
            it.scrollBy(1)
            it.paste("too late")
        }
        assertTrue("round $round: never freed", model.closed.await(10, TimeUnit.SECONDS))
        talking.join()
        // A frame that was asked for, and the Return after what was written, come only now.
        Thread.sleep(250)
        val calls = model.calls.toList()
        assertEquals("round $round: one thread", 1, calls.map { c -> c.second }.distinct().size)
        assertTrue(calls[0].second, calls[0].second.startsWith("smoothflow-vt"))
        assertEquals("round $round: freed once", 1, calls.count { c -> c.first == "close" })
        assertEquals("round $round: and nothing after", "close", calls.last().first)
    }

    /** Output comes on the socket's thread: some of it is on its way in at the very moment of leaving. */
    @Test
    fun outputThatCrossesTheLeavingIsDropped() = repeat(300) { round ->
        val model = Watched(checkNotNull(GhosttyTerminalModel.create(80, 24)) { "no libghostty-vt" })
        val it = TerminalController(model, Nowhere)
        val go = CountDownLatch(1)
        val some = "x".toByteArray()
        val talking = List(3) { _ -> thread { go.await(); repeat(300) { _ -> it.onOutput(some) } } }
        go.countDown()
        Thread.sleep(0, 1 + round * 3_000)
        onMain { it.close() }
        assertTrue("round $round: never freed", model.closed.await(10, TimeUnit.SECONDS))
        talking.forEach(Thread::join)
        Thread.sleep(5)
        assertEquals("round $round: and nothing after", "close", model.calls.last().first)
    }

    @Test
    fun aFreedTerminalDoesNothing() {
        val model = checkNotNull(GhosttyTerminalModel.create(80, 24)) { "no libghostty-vt" }
        model.feed("hello".toByteArray())
        assertNotNull(model.screen())
        model.close()
        model.close()
        assertEquals(0, model.feed("x".toByteArray()).size)
        assertEquals(0, model.resize(10, 10, 1, 1).size)
        assertEquals(0, model.encodePaste("x").size)
        model.scroll(1)
        model.setTheme(TerminalTheme.LIGHT)
        assertNull(model.screen())
    }
}
