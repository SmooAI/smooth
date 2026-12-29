package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowOutbound
import ai.smoo.smoothflow.app.flow.TerminalAttachments
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The live-terminal protocol rules (th-ce191b), same as iOS FlowClient's terminal handling. */
class TerminalAttachmentsTest {
    @Test
    fun `first grid attaches, a change resizes, the same grid sends nothing`() {
        val t = TerminalAttachments()
        assertEquals(listOf(FlowOutbound.Attach("fs-1", 80, 24)), t.attach("fs-1", 80, 24) {})
        assertEquals(listOf(FlowOutbound.Resize("fs-1", 60, 30)), t.resize("fs-1", 60, 30))
        assertEquals(emptyList<FlowOutbound>(), t.resize("fs-1", 60, 30))
        assertEquals("no resize for a tab that isn't attached", emptyList<FlowOutbound>(), t.resize("fs-2", 60, 30))
        assertEquals(emptyList<FlowOutbound>(), t.attach("fs-3", 0, 24) {})
    }

    @Test
    fun `detach once, then nothing`() {
        val t = TerminalAttachments()
        t.attach("fs-1", 80, 24) {}
        assertEquals(listOf(FlowOutbound.Detach("fs-1")), t.detach("fs-1"))
        assertEquals(emptyList<FlowOutbound>(), t.detach("fs-1"))
        assertTrue(t.attached.isEmpty())
    }

    @Test
    fun `hello re-sends detach then attach at the current grid`() {
        val t = TerminalAttachments()
        assertEquals(emptyList<FlowOutbound>(), t.reattach())
        t.attach("fs-1", 80, 24) {}
        t.resize("fs-1", 100, 40)
        t.attach("fs-2", 50, 20) {}
        assertEquals(
            listOf(FlowOutbound.Detach("fs-1"), FlowOutbound.Attach("fs-1", 100, 40), FlowOutbound.Detach("fs-2"), FlowOutbound.Attach("fs-2", 50, 20)),
            t.reattach(),
        )
    }

    @Test
    fun `output goes to the attached sink only`() {
        val t = TerminalAttachments()
        val got = mutableListOf<ByteArray>()
        t.attach("fs-1", 80, 24) { got += it }
        assertTrue(t.output("fs-1", byteArrayOf(1, 2)))
        assertFalse(t.output("fs-9", byteArrayOf(3)))
        t.detach("fs-1")
        assertFalse(t.output("fs-1", byteArrayOf(4)))
        assertEquals(1, got.size)
        assertArrayEquals(byteArrayOf(1, 2), got[0])
    }

    @Test
    fun `attach and resize frames carry the grid on the wire`() {
        val attach = FlowOutbound.Attach("fs-1", 80, 24).toJson().toString()
        assertTrue(attach, attach.contains("\"type\":\"flow.attach\"") && attach.contains("\"cols\":80") && attach.contains("\"rows\":24"))
        val resize = FlowOutbound.Resize("fs-1", 60, 30).toJson().toString()
        assertTrue(resize, resize.contains("\"type\":\"flow.resize\"") && resize.contains("\"cols\":60"))
    }
}
