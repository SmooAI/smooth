package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowBucket
import ai.smoo.smoothflow.app.flow.FlowConnection
import ai.smoo.smoothflow.app.ui.EmptyBoard
import org.junit.Assert.assertEquals
import org.junit.Test

/** What the empty board says (SMOODEV-4136). Twin of iOS FlowStoreTests.testEmptyBoard. */
class EmptyBoardTest {
    @Test
    fun `a filter hiding every row offers show all`() {
        assertEquals(
            EmptyBoard("Nothing in Done", "Other sessions are hidden by the filter.", showAll = true),
            EmptyBoard.of(FlowConnection.Connected, FlowBucket.DONE, hasSessions = true, useMock = false),
        )
        assertEquals("No sessions", EmptyBoard.of(FlowConnection.Connected, FlowBucket.DONE, hasSessions = false, useMock = false).title)
    }

    @Test
    fun `each connection state says what is going on`() {
        assertEquals("Start one below.", EmptyBoard.of(FlowConnection.Connected, null, hasSessions = false, useMock = false).hint)
        assertEquals("Your Mac doesn't answer", EmptyBoard.of(FlowConnection.Offline("x"), null, hasSessions = false, useMock = false, tailnet = true).title)
        assertEquals("Connecting…", EmptyBoard.of(FlowConnection.Connecting, null, hasSessions = false, useMock = true).title)
        assertEquals("Is the mock server running?", EmptyBoard.of(FlowConnection.Offline("x"), null, hasSessions = false, useMock = true).hint)
        assertEquals("Pair this phone with your Mac to begin.", EmptyBoard.of(FlowConnection.Offline("x"), null, hasSessions = false, useMock = false).hint)
    }
}
