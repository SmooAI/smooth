package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowDecision
import ai.smoo.smoothflow.app.flow.FlowFrames
import ai.smoo.smoothflow.app.flow.FlowInbound
import ai.smoo.smoothflow.app.flow.FlowOutbound
import ai.smoo.smoothflow.app.flow.FlowState
import ai.smoo.smoothflow.app.flow.FlowStoreState
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The approval round-trip as the mock server implements it (mock/server.test.mjs
 * proves the other end): answer `flow.approve`, drop the card at once, the
 * engine's `flow.session` confirms — or restores it if the answer was refused.
 */
class ApprovalFlowTest {
    private val pending = """{"channel":"flow","type":"flow.session","session":{"id":"fs-1","kind":"claude","title":"pearls → sqlite","state":"needs_you",
        "attention":{"reason":"permission","detail":"allow: git push -u origin th-d3e842","request_id":"rq-1"},"unread":true}}"""
    private val confirmed = """{"channel":"flow","type":"flow.session","session":{"id":"fs-1","kind":"claude","title":"pearls → sqlite","state":"working","attention":null,"unread":false}}"""

    @Test
    fun `approve clears the card, then the engine confirms`() {
        var st = FlowStoreState().apply(FlowFrames.decode(pending)!!)
        val session = st.sessions.getValue("fs-1")
        assertTrue(session.attention!!.isPermission)
        assertEquals(1, st.needsYouCount)

        val frame = FlowOutbound.Approve(session.id, session.attention!!.requestId!!, FlowDecision.ALLOW).toJson()
        assertEquals("rq-1", frame["request_id"]!!.jsonPrimitive.content)
        st = st.clearAttention(session.id)
        assertNull(st.sessions["fs-1"]!!.attention)
        assertEquals(FlowState.WORKING, st.sessions["fs-1"]!!.state)
        assertEquals(0, st.needsYouCount)

        st = st.apply(FlowFrames.decode(confirmed)!!)
        assertEquals(FlowState.WORKING, st.sessions["fs-1"]!!.state)
        assertNull(st.sessions["fs-1"]!!.attention)
    }

    @Test
    fun `engine can restore the card`() {
        var st = FlowStoreState().apply(FlowFrames.decode(pending)!!).clearAttention("fs-1")
        assertEquals(0, st.needsYouCount)
        st = st.apply(FlowFrames.decode(pending)!!)
        assertEquals(1, st.needsYouCount)
        assertEquals("rq-1", st.sessions["fs-1"]!!.attention!!.requestId)
    }

    @Test
    fun `a question is not answered with allow`() {
        val q = FlowFrames.decode("""{"channel":"flow","type":"flow.session","session":{"id":"q","title":"q","state":"needs_you","attention":{"reason":"question","detail":"which db?"}}}""") as FlowInbound.Session
        assertTrue(!q.session.attention!!.isPermission)
    }
}
