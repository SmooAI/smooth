package ai.smoo.smoothflow.app.flow

import ai.smoo.smoothflow.app.store.TailnetMac
import java.net.ConnectException
import java.net.UnknownHostException
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Twin of iOS MacSocketTests. */
class MacSocketTest {
    @Test
    fun `waits longer each time up to half a minute`() {
        assertEquals(listOf(1L, 2, 4, 8, 16, 30, 30, 30).map { it * 1000 }, (0 until 8).map { n -> MacSocket.backoffMillis(n) { it } })
        assertEquals(0L, MacSocket.backoffMillis(3) { 0.0 })
        assertEquals(1000L, MacSocket.backoffMillis(-1) { it })
        repeat(50) { assertTrue(MacSocket.backoffMillis(2) in 0..4000) }
    }

    @Test
    fun `dials again as long as somebody listens`() = runBlocking {
        val socket = MacSocket("ws://127.0.0.1:9/ws")
        assertFalse("nothing to send on", socket.send("x"))
        val drops = withTimeout(20_000) { socket.events.take(2).toList() }
        assertEquals(2, drops.filterIsInstance<SocketEvent.Disconnected>().size)
        assertEquals("Couldn't connect to your Mac.", (drops[0] as SocketEvent.Disconnected).reason)
    }

    @Test
    fun `the phone says who it is and nothing else in the address`() {
        assertEquals("ws://10.0.2.2:8787/ws?device=phone-1", MacSocket.phoneUrl(" ws://10.0.2.2:8787/ws?x=1#y ", "phone-1"))
        assertEquals("wss://m.t.ts.net/api?device=a%26b%3Dc", MacSocket.phoneUrl("wss://m.t.ts.net/api", "a&b=c"))
        for (bad in listOf("", "http://m/ws", "ws://", "ws:// m/ws", "m.t.ts.net")) assertNull(bad, MacSocket.phoneUrl(bad, "p"))
    }

    @Test
    fun `a Mac is dialled at its phone socket and only over TLS`() {
        assertEquals("wss://studio.example.ts.net:8443/api/flow/phone", TailnetMac("d", "https://studio.example.ts.net:8443").socket)
        assertEquals("wss://studio.example.ts.net/api/flow/phone", TailnetMac("d", "https://studio.example.ts.net").socket)
        for (bad in listOf("http://studio.example.ts.net", "studio", "", "https://", "file:///etc")) assertNull(bad, TailnetMac("d", bad).socket)
    }

    @Test
    fun `an error is said in words`() {
        assertEquals("Can't find your Mac's address.", MacSocket.reason(UnknownHostException()))
        assertEquals("Couldn't connect to your Mac.", MacSocket.reason(ConnectException()))
        assertEquals("The connection to your Mac was lost.", MacSocket.reason(IllegalStateException("x")))
    }
}
