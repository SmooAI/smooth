package ai.smoo.smoothflow.app.flow

import java.io.IOException
import java.net.InetAddress
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** Twin of iOS MacFinderTests. */
@OptIn(ExperimentalCoroutinesApi::class)
class MacFinderTest {
    private val link = PairingLink(pairingId = "p", daemonDevice = "daemon-a", daemonPublicKey = FlowE2E.publicKey(ByteArray(32) { 7 }), code = ByteArray(16), label = "studio", direct = "https://studio.tail1.ts.net")
    private val heard = MutableSharedFlow<String>(extraBufferCapacity = 8)
    private val links = mutableListOf<PairingLink>()

    private fun TestScope.finder(knock: suspend (String, String, (String) -> Unit) -> PairingLink) = MacFinder(backgroundScope, { heard }, knock, { links += it })

    private suspend fun TestScope.found(finder: MacFinder) {
        finder.start()
        runCurrent()
        heard.emit("https://studio.tail1.ts.net")
        heard.emit("https://evil.example.com")
        runCurrent()
        assertEquals(NearbyMacsState.Searching(listOf(NearbyMac("studio"))), finder.state.value)
    }

    @Test
    fun `only tailnet names become Macs`() {
        assertEquals("studio", MacFinder.nameOf("https://studio.tail1234.ts.net:8447"))
        for (bad in listOf("http://studio.tail1234.ts.net", "https://studio.example.com", "https://ts.net.example.com", "https://192.168.1.4", "not a url")) assertNull(bad, MacFinder.nameOf(bad))
        assertEquals("https://m.t.ts.net", MacFinder.addressIn("""{"smoothflow":1,"name":"m","url":"https://m.t.ts.net"}"""))
        assertNull(MacFinder.addressIn("hello"))
        assertNull(MacFinder.addressIn("""{"url":"https://m.t.ts.net"}"""))
    }

    @Test
    fun `only addresses inside the tailnet count`() {
        fun inside(a: String) = MacFinder.isTailnetAddress(InetAddress.getByName(a).address)
        for (good in listOf("100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::1")) assertTrue(good, inside(good))
        for (bad in listOf("100.63.0.1", "100.128.0.1", "192.168.1.4", "127.0.0.1", "8.8.8.8", "fd7a:115c:a1e1::1", "::1")) assertFalse(bad, inside(bad))
        assertFalse(MacFinder.isTailnetAddress(ByteArray(0)))
        assertFalse(runBlocking { MacFinder.isOnTailnet("localhost") })
    }

    @Test
    fun `what the Mac says is a number, a link or a no`() {
        var number: String? = null
        assertNull(MacFinder.answer("""{"number":"42"}""") { number = it })
        assertEquals("42", number)
        assertEquals(Refusal("The Mac said no."), assertThrows(Refusal::class.java) { MacFinder.answer("{}") {} })
        assertEquals(Refusal("busy"), assertThrows(Refusal::class.java) { MacFinder.answer("""{"message":"busy"}""") {} })
        assertThrows(Refusal::class.java) { MacFinder.answer("garbage") {} }
        assertThrows(FlowE2EException::class.java) { MacFinder.answer("""{"url":"https://evil.example.com"}""") {} }
    }

    @Test
    fun `asks, shows the number, and hands over the link`() = runTest {
        val finder = finder { url, ticket, show ->
            assertEquals("https://studio.tail1.ts.net", url)
            assertTrue(ticket.isNotEmpty())
            show("73")
            kotlinx.coroutines.delay(2000)
            link
        }
        found(finder)
        finder.ask(NearbyMac("studio"))
        runCurrent()
        assertEquals(NearbyMacsState.Confirming(NearbyMac("studio"), "73"), finder.state.value)
        advanceTimeBy(2100)
        assertEquals(listOf(link), links)
        assertEquals(NearbyMacsState.Idle, finder.state.value)
    }

    @Test
    fun `a lost connection is asked again with the same ticket once the number was shown`() = runTest {
        val tickets = mutableListOf<String>()
        val finder = finder { _, ticket, show ->
            tickets += ticket
            show("73")
            if (tickets.size < 3) throw IOException("lost") else link
        }
        found(finder)
        finder.ask(NearbyMac("studio"))
        advanceTimeBy(5000)
        assertEquals(3, tickets.size)
        assertEquals(1, tickets.toSet().size)
        assertEquals(1, links.size)
    }

    @Test
    fun `never reaching it, and a no, end the question`() = runTest {
        val finder = finder { _, _, _ -> throw IOException("x") }
        found(finder)
        finder.ask(NearbyMac("studio"))
        runCurrent()
        assertEquals(NearbyMacsState.Failed("studio didn't answer. Is Tailscale on, there and on this phone?"), finder.state.value)
        assertTrue(MacFinder.isWorthAskingAgain(IOException(), shown = true))
        assertFalse(MacFinder.isWorthAskingAgain(IOException(), shown = false))
        assertFalse(MacFinder.isWorthAskingAgain(Refusal("The Mac said no."), shown = true))
    }

    @Test
    fun `stopping forgets everything`() = runTest {
        val finder = finder { _, _, show -> show("1"); awaitCancellation() }
        found(finder)
        finder.ask(NearbyMac("studio"))
        runCurrent()
        assertNotNull(finder.state.value as? NearbyMacsState.Confirming)
        finder.stop()
        runCurrent()
        assertEquals(NearbyMacsState.Idle, finder.state.value)
        assertTrue(links.isEmpty())
    }
}
