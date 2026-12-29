package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.flow.FlowBucket
import ai.smoo.smoothflow.app.flow.FlowConnection

/**
 * What the sessions list says when it has no rows. A filter that hides every row is not
 * "No sessions" (there are sessions, just not in that bucket), and a Mac that doesn't answer is
 * not a phone without a Mac.
 */
data class EmptyBoard(val title: String, val hint: String, val showAll: Boolean = false) {
    companion object {
        fun of(connection: FlowConnection, filter: FlowBucket?, hasSessions: Boolean, useMock: Boolean, tailnet: Boolean = false): EmptyBoard = when {
            filter != null && hasSessions -> EmptyBoard("Nothing in ${filter.label}", "Other sessions are hidden by the filter.", showAll = true)
            connection == FlowConnection.Connected -> EmptyBoard("No sessions", "Start one below.")
            connection == FlowConnection.Connecting -> EmptyBoard("Connecting…", if (useMock) "Dialing the mock server." else "Reaching your Mac.")
            useMock -> EmptyBoard("Not connected", "Is the mock server running?")
            tailnet -> EmptyBoard("Your Mac doesn't answer", "Is it awake, and is Tailscale on, there and on this phone?")
            else -> EmptyBoard("Not connected", "Pair this phone with your Mac to begin.")
        }
    }
}
