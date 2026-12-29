package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowConnection
import ai.smoo.smoothflow.app.flow.FlowState
import ai.smoo.smoothflow.app.flow.str
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.*
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Sessions, their chat, terminal and diff, against the mock Mac. Twin of iOS SmoothFlowUITests. */
@RunWith(AndroidJUnit4::class)
class MockFlowUiTest : MockTest() {

    /**
     * The fixture fleet renders with each row's state in its tag, needs-you pinned first, plus the
     * subtitles. Rows below the fold are lazy (not composed), so the working row is scrolled to and the
     * done row reached through its filter chip.
     */
    @Test
    fun sessionsListRendersFixtureWithStates() {
        waitForTag("sessions.row.fs-d3e842aa.needs_you")
        waitForTag("sessions.row.fs-3041bbbb.limited", 5_000)
        waitForText("allow: git push", 5_000)
        scrollToTag("sessions.row.fs-3041bbbb.limited")
        waitForText("usage limit · resumes at", 5_000)
        scrollToTag("sessions.row.fs-1b8e05cc.working", "fs-1b8e05cc")
        until("connection label", 5_000) { compose.onAllNodes(hasTestTag("sessions.connection") and hasText("· connected", substring = true), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
        // The needs-you chip carries its count (the permission row, plus the limited one on this fixture).
        compose.waitUntil(5_000) { compose.onAllNodes(hasTestTag("sessions.filter.needs_you") and hasText("Needs you · ", substring = true) and !hasText("Needs you · 0")).fetchSemanticsNodes().isNotEmpty() }
        node("sessions.filter.done").performClick()
        waitForTag("sessions.row.fs-3033eeee.done", 5_000)
        waitForText("PR #2901 green", 5_000)
        node("sessions.filter.done").performClick() // clear the filter
        // The keyed list keeps its scroll anchor near the working row, so the pinned row can sit above the viewport.
        scrollToTag("sessions.row.fs-d3e842aa.needs_you")
    }

    /**
     * The list is grouped (Client Spec §4): every needs-you session sits in the pinned
     * "Needs you" section, each other session sits under its project's header, and the plain shell
     * sits last under "shells" although it is fresher than the smooth rows. Empty groups hide under a
     * filter. The whole list need not fit on the emulator's screen, so each header is scrolled to (it
     * lands at the top) and compared with the rows just below it and with whichever other headers are
     * still composed.
     */
    @Test
    fun sessionsGroupedByProjectShellsLast() {
        waitForTag("sessions.group.needs-you")
        waitForTag("sessions.row.fs-d3e842aa.needs_you", 5_000)
        assertTrue("the permission row sits under the pinned header", top("sessions.row.fs-d3e842aa.needs_you") > top("sessions.group.needs-you"))
        assertEquals("a pinned row is not repeated under its project", 1, compose.onAllNodesWithTag("sessions.row.fs-d3e842aa.needs_you", useUnmergedTree = true).fetchSemanticsNodes().size)

        // Rows no other test mutates (the mock is stateful for the run, and steering leaves fs-3040dddd idle):
        // the done smooai row, the working smooth supervisor, the shell.
        scrollToTag("sessions.group.smooai")
        scrollToTag("sessions.row.fs-3033eeee.done") // smooai's non-pinned rows are just this and fs-3040dddd
        assertTrue("the smooai row sits under its header", top("sessions.row.fs-3033eeee.done") > top("sessions.group.smooai"))

        scrollToTag("sessions.group.smooth")
        scrollToTag("sessions.row.fs-1b8e05cc.working") // working rows lead the group, done ones follow
        assertTrue("the smooth row sits under its header", top("sessions.row.fs-1b8e05cc.working") > top("sessions.group.smooth"))

        scrollToTag("sessions.group.shells")
        scrollToTag("sessions.row.fs-devshell.working")
        val shells = top("sessions.group.shells")
        assertTrue("the shell sits under shells", top("sessions.row.fs-devshell.working") > shells)
        for (other in listOf("sessions.group.needs-you", "sessions.group.smooai", "sessions.group.smooth")) {
            topOrNull(other)?.let { assertTrue("shells last: $other is below it", it < shells) }
        }

        // A filter narrows the rows and an empty group hides: nothing done needs you.
        node("sessions.filter.done").performClick()
        scrollToTag("sessions.row.fs-3033eeee.done")
        assertTrue("an empty group hides under a filter", compose.onAllNodesWithTag("sessions.group.needs-you", useUnmergedTree = true).fetchSemanticsNodes().isEmpty())
        node("sessions.filter.done").performClick() // clear the filter
        scrollToTag("sessions.group.needs-you")
    }

    /**
     * A session another client started reaches needs-you (the mock asks for permission 5 s in);
     * Allow on ITS card sends `flow.approve`: the row flips to working and the mock's tool event lands
     * in the stream. A fresh session keeps the seeded fixture untouched for the other tests.
     */
    @Test
    fun approveAllowSendsFlowApprove() {
        waitForTag("sessions.row.fs-d3e842aa.needs_you")
        val title = "ui-approve ${(1000..9999).random()}"
        MockObserver(mockUrl).use { it.send("""{"channel":"flow","type":"flow.new","kind":"claude","prompt":"$title"}"""); it.waitFor { f -> f.str("type") == "flow.session" } }
        val needsYouRow = tagged("sessions.row.", ".needs_you") and hasAnyDescendant(hasText(title, substring = true))
        // The mock asks for permission ~5 s after flow.new. The new row lands in the pinned "Needs you"
        // section, and a keyed LazyColumn keeps the previously-first row anchored, so the new one can sit
        // ABOVE the viewport until we scroll to it.
        compose.waitUntil(20_000) { graph.store.state.value.sessions.values.any { it.title.contains(title) && it.state == FlowState.NEEDS_YOU } }
        node("sessions.list").performScrollToNode(needsYouRow)
        until("new session $title to reach needs_you", 5_000) { compose.onAllNodes(needsYouRow, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
        val allow = compose.onAllNodes(hasTestTag("approval.allow") and hasAnyAncestor(needsYouRow), useUnmergedTree = true)
        assert(allow.fetchSemanticsNodes().size == 1) { "expected exactly one Allow inside the new row, got ${allow.fetchSemanticsNodes().size}" }
        allow[0].performClick()
        // Server-side, not just a local flip: only the mock's approve handler sets detail "pushing" then "done · PR #2902 pending".
        until("approve effect for $title", 10_000) {
                graph.store.state.value.sessions.values.any { s -> s.title.contains(title) && (s.detail == "pushing" || s.detail?.contains("PR #2902") == true) }
            }
        // 3 s after an allow the mock finishes the session; the done filter brings its row on screen.
        node("sessions.filter.done").performClick()
        val doneRow = tagged("sessions.row.", ".done") and hasAnyDescendant(hasText(title, substring = true))
        compose.waitUntil(15_000) { graph.store.state.value.sessions.values.any { it.title.contains(title) && it.state == FlowState.DONE } }
        node("sessions.list").performScrollToNode(doneRow)
        compose.waitUntil(5_000) { compose.onAllNodes(doneRow, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
        node("sessions.filter.done").performClick() // clear the filter
        // The seeded permission row is still pending — this test did not consume it.
        assert(graph.store.state.value.sessions["fs-d3e842aa"]?.state == FlowState.NEEDS_YOU) { "the seeded permission row was consumed" }
    }

    /**
     * The Terminal tab is a live libghostty-vt grid (Client Spec §10 "phones must
     * render live flow.output in a real terminal"): opening it sends `flow.attach`, the mock
     * answers with a full redraw as `flow.output`, and the grid flips to `live` with that text in
     * its viewport (read back from libghostty-vt's screen, not the snapshot). An accessory-bar key
     * leaves as `flow.input` — the mock echoes input to every socket as output, which a second
     * socket observes — and typed keys come back through the mock's echo into the grid.
     *
     * The hardware key goes in through Compose's key dispatch on the focused canvas (the path a
     * window's key event takes once it reaches the app), not `Instrumentation.sendStringSync`:
     * that injects into whichever WINDOW holds focus, and on the CI emulator a systemui ANR dialog
     * held it, so the key never reached the app though the canvas was focused.
     */
    @OptIn(ExperimentalTestApi::class)
    @Test
    fun terminalIsLiveGhosttyGridAndSendsKeys() {
        scrollToTag("sessions.row.fs-1b8e05cc.working")
        MockObserver(mockUrl).use { observer ->
            node("sessions.row.fs-1b8e05cc.working").performClick()
            waitForTag("session.tab.terminal", 5_000)
            node("session.tab.terminal").performClick()
            waitForTag("session.terminal.screen")
            val screen = hasTestTag("session.terminal.screen")
            until("the terminal to go live (flow.attach → flow.output)", 20_000) {
                    compose.onAllNodes(screen and SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "live"), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
                }
            until("libghostty-vt's viewport to show the redraw", 10_000) { compose.onAllNodes(screen and hasText("claude · th-1b8e05-supervisor", substring = true), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
            // The key bar scrolls horizontally: bring the key on screen, or the injected tap lands off-window.
            node("session.terminal.key.ctrlC").performScrollTo().performClick()
            val ctrlC = java.util.Base64.getEncoder().encodeToString(byteArrayOf(0x03))
            assertTrue(
                "^C from the accessory bar never reached the mock as flow.input; observer saw ${observer.summary()}",
                observer.waitFor(10_000) { it.str("type") == "flow.output" && it.str("id") == "fs-1b8e05cc" && it.str("data_b64") == ctrlC },
            )
            // An agent is written to on the line below; its switch puts the keys into the terminal itself.
            node("session.terminal.writes").performScrollTo().performClick()
            // Keyboard up = the terminal canvas takes focus (and opens its text-input session).
            node("session.terminal.key.keyboard").performScrollTo().performClick()
            compose.waitUntil(5_000) { compose.onAllNodes(screen and isFocused(), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
            // Text input: the same sink the soft keyboard's commitText feeds.
            compose.onNode(screen, useUnmergedTree = true).performTextInput("zq")
            val zq = java.util.Base64.getEncoder().encodeToString("zq".toByteArray())
            assertTrue("typed text never reached the mock; observer saw ${observer.summary()}", observer.waitFor(10_000) { it.str("type") == "flow.output" && it.str("id") == "fs-1b8e05cc" && it.str("data_b64") == zq })
            // Hardware keys: a key event dispatched to the focused canvas → KeyInputModifierNode → encoder.
            compose.onNode(screen, useUnmergedTree = true).performKeyInput { pressKey(Key.X) }
            val x = java.util.Base64.getEncoder().encodeToString("x".toByteArray())
            assertTrue(
                "a hardware key never reached the mock; observer saw ${observer.summary()}; focused window: ${focusedWindow()}",
                observer.waitFor(10_000) { it.str("type") == "flow.output" && it.str("id") == "fs-1b8e05cc" && it.str("data_b64") == x },
            )
            until("the echoed keys in the grid", 10_000) { compose.onAllNodes(screen and hasText("zqx", substring = true), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
        }
    }

    /** A session's agent is written to in sentences: the whole line goes at once, then Return. */
    @Test
    fun theWritingLineSendsWholeLines() {
        scrollToTag("sessions.row.fs-1b8e05cc.working", "fs-1b8e05cc")
        tap("sessions.row.fs-1b8e05cc.working")
        MockObserver(mockUrl).use { mac ->
            fun arrived(text: String) = mac.waitFor { it.str("type") == "flow.output" && it.str("id") == "fs-1b8e05cc" && it.str("data_b64") == java.util.Base64.getEncoder().encodeToString(text.toByteArray()) }
            tap("session.tab.terminal")
            until("a live terminal", 20_000) { has(hasTestTag("session.terminal.screen") and SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "live")) }
            type("session.terminal.writer", "run the tests")
            assertTrue("nothing goes before Send", mac.find(500) { it.str("type") == "flow.output" && it.str("id") == "fs-1b8e05cc" && it.str("data_b64") == java.util.Base64.getEncoder().encodeToString("r".toByteArray()) } == null)
            tap("session.terminal.writer.send")
            assertTrue("the line never arrived: ${mac.summary()}", arrived("run the tests"))
            assertTrue("nor did Return: ${mac.summary()}", arrived("\r"))
            node("session.terminal.writer").assert(SemanticsMatcher.expectValue(SemanticsProperties.EditableText, androidx.compose.ui.text.AnnotatedString("")))
            // Ctrl is for the terminal, also while the line has the keyboard.
            node("session.terminal.key.ctrl").performScrollTo().performClick()
            type("session.terminal.writer", "r")
            assertTrue("^R never arrived: ${mac.summary()}", arrived("\u0012"))
            node("session.terminal.writes").performScrollTo().performClick()
            gone("session.terminal.writer")
            node("session.terminal.writes").performClick()
            waitForTag("session.terminal.writer")
        }
    }

    /** The window holding input focus, for failure messages: a system dialog here means keys went to it. */
    private fun focusedWindow(): String = shell("dumpsys window").lines().firstOrNull { "mCurrentFocus" in it }?.trim().orEmpty()

    /**
     * An engine `flow.error` — here the one `flow.new` gets for a harness the Mac can't
     * launch — shows as a banner until dismissed, never silently dropped; and a sparse `flow.session`
     * (no kind, title or unread) still renders its row. Both arrive through the mock's `flow.mock.emit`
     * hook; iOS asserts the same.
     */
    @Test
    fun engineErrorBannerAndSparseSession() {
        waitForTag("sessions.row.fs-d3e842aa.needs_you")
        MockObserver(mockUrl).use { observer ->
            observer.send("""{"channel":"flow","type":"flow.mock.emit","frame":{"type":"flow.error","code":"harness_unavailable","message":"opencode is not on PATH"}}""")
            assertTrue("the mock never emitted: ${observer.summary()}", observer.waitFor(10_000) { it.str("type") == "flow.mock.emit.ok" })
            compose.waitUntil(10_000) { compose.onAllNodes(hasTestTag("flow.error") and hasText("opencode is not on PATH", substring = true), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
            node("flow.error.dismiss").performClick()
            compose.waitUntil(5_000) { compose.onAllNodesWithTag("flow.error", useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }

            observer.send("""{"channel":"flow","type":"flow.mock.emit","frame":{"type":"flow.session","session":{"id":"fs-sparse01","state":"working"}}}""")
            node("sessions.filter.working").performClick()
            waitForTag("sessions.row.fs-sparse01.working", 10_000)
            node("sessions.filter.working").performClick() // clear the filter
        }
    }

    /** Opening a session shows the four tabs; Terminal renders the mock pane, Pearl the pearl id. */
    @Test
    fun sessionViewTabsRender() {
        scrollToTag("sessions.row.fs-1b8e05cc.working", "fs-1b8e05cc")
        node("sessions.row.fs-1b8e05cc.working").performClick()
        waitForTag("session.state.working")
        for (tab in listOf("chat", "terminal", "diff", "pearl")) waitForTag("session.tab.$tab", 5_000)
        node("session.tab.terminal").performClick()
        waitForText("claude · th-1b8e05-supervisor", 10_000)
        node("session.tab.pearl").performClick()
        waitForText("th-1b8e05", 5_000)
        node("session.tab.diff").performClick()
        waitForTag("diff.summary", 10_000)
    }

    /**
     * The Diff tab (Client Spec §14) against the mock's fixture: the file list for the
     * last turn, the Uncommitted base with noise collapsed, a budget stub paged in by
     * `flow.diff{path}`, Stage → `staged` → Unstage, a confirmed Revert (Cancel first, and nothing
     * leaves), a long-press comment sent as ONE `flow.diff.review` steer, and a review to an agent
     * waiting on an approval refused with the engine's `blocked` reason shown verbatim.
     */
    @Test
    fun diffReviewStageRevertAndBlocked() {
        waitForTag("sessions.row.fs-d3e842aa.needs_you")
        MockObserver(mockUrl).use { observer ->
            scrollToTag("sessions.row.fs-3040dddd.working", "fs-3040dddd")
            node("sessions.row.fs-3040dddd.working").performClick()
            waitForTag("session.tab.diff")
            node("session.tab.diff").performClick()

            // Last turn (an agent's default): just the two files the turn touched.
            waitForTag("diff.summary")
            node("diff.base.turn").assertIsSelected()
            waitForTag("diff.file.crates/smooth-pearls/src/store.rs", 5_000)
            waitForTag("diff.file.crates/smooth-pearls/src/migrate.rs", 5_000)
            assertTrue("the lockfile is not part of the turn", compose.onAllNodesWithTag("diff.file.Cargo.lock", useUnmergedTree = true).fetchSemanticsNodes().isEmpty())

            // Uncommitted: the lockfile collapsed as noise; the budget stub opens by paging.
            node("diff.base.uncommitted").performClick()
            waitForTag("diff.file.Cargo.lock")
            node("diff.file.Cargo.lock").assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "collapsed"))
            val adr = "diff.file.docs/Decisions/ADR-012-pearls-sqlite.md"
            node("diff.files").performScrollToNode(hasTestTag(adr))
            node(adr).performClick()
            waitForTag("diff.hunk.h-adr-1", 10_000) // fetched with flow.diff{path}
            node("diff.files.back").performClick()

            // Stage → the hunk reads staged (after flow.diff.changed → refresh) → Unstage.
            waitForTag("diff.file.crates/smooth-pearls/src/store.rs", 5_000)
            node("diff.file.crates/smooth-pearls/src/store.rs").performClick()
            waitForTag("diff.hunk.h-store-open.stage", 5_000)
            node("diff.hunk.h-store-open.stage").performClick()
            waitForTag("diff.hunk.h-store-open.staged", 10_000)
            node("diff.hunk.h-store-open.unstage").performClick()
            waitForTag("diff.hunk.h-store-open.stage", 10_000)

            // Revert confirms: Cancel keeps the hunk; confirming reverts it.
            node("diff.file.view").performScrollToNode(hasTestTag("diff.hunk.h-store-close"))
            node("diff.hunk.h-store-close.revert").performClick()
            waitForTag("diff.revert.cancel", 5_000)
            node("diff.revert.cancel").performClick()
            waitForTag("diff.hunk.h-store-close", 2_000)
            node("diff.hunk.h-store-close.revert").performClick()
            waitForTag("diff.revert.confirm", 5_000)
            node("diff.revert.confirm").performClick()
            compose.waitUntil(10_000) { compose.onAllNodesWithTag("diff.hunk.h-store-close", useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }
            waitForText("Reverted a hunk", 5_000)

            // Long-press a line → comment → Send review: one steer, and the pending list clears.
            node("diff.file.view").performScrollToNode(hasTestTag("diff.hunk.h-store-open"))
            node("diff.line.h-store-open.2").performTouchInput { longClick() }
            waitForTag("diff.comment.field", 5_000)
            node("diff.comment.field").performTextInput("why WAL here?")
            node("diff.comment.add").performClick()
            waitForTag("diff.comment", 5_000)
            node("diff.review.send").performClick()
            assertTrue(
                "the review never reached the agent as a steer: ${observer.summary()}",
                observer.waitFor(10_000) { it.str("type") == "flow.event" && it.str("id") == "fs-3040dddd" && it.str("text")?.contains("why WAL here?") == true },
            )
            waitForText("Review sent", 10_000)
            assertTrue("a sent review clears the pending comments", compose.onAllNodesWithTag("diff.review.send", useUnmergedTree = true).fetchSemanticsNodes().isEmpty())
        }

        // An agent waiting on an approval refuses a review — said verbatim, comments kept.
        node("nav.back").performClick()
        scrollToTag("sessions.row.fs-d3e842aa.needs_you")
        node("sessions.row.fs-d3e842aa.needs_you").performClick()
        waitForTag("session.tab.diff")
        node("session.tab.diff").performClick()
        waitForTag("diff.file.crates/smooth-pearls/src/store.rs", 10_000)
        node("diff.file.crates/smooth-pearls/src/store.rs").performClick()
        waitForTag("diff.file.comment", 5_000)
        node("diff.file.comment").performClick()
        waitForTag("diff.comment.field", 5_000)
        node("diff.comment.field").performTextInput("split this file")
        node("diff.comment.add").performClick()
        waitForTag("diff.review.send", 5_000)
        node("diff.review.send").performClick()
        waitForText("answer its approval first", 10_000)
        compose.onAllNodesWithText("blocked:", substring = true, useUnmergedTree = true)[0].assertIsDisplayed()
        assertTrue("a refused review keeps its comments", compose.onAllNodesWithTag("diff.review.send", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty())
    }

    /** Steering sends `flow.send`: the mock echoes the user event, then the agent replies. */
    @Test
    fun steerSendsFlowSend() {
        waitForTag("sessions.row.fs-d3e842aa.needs_you")
        node("sessions.filter.working").performClick() // the row can sit below the fold unfiltered
        waitForTag("sessions.row.fs-3040dddd.working")
        node("sessions.row.fs-3040dddd.working").performClick()
        waitForTag("session.steer.field")
        node("session.steer.field").performTextInput("run the tests")
        node("session.steer.send").performClick()
        waitForText("run the tests", 10_000)
        compose.onAllNodesWithText("run the tests", substring = true, useUnmergedTree = true)[0].assertIsDisplayed()
        waitForText("On it — \"run the tests\"", 10_000)
        assert(compose.onAllNodesWithText("agent", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()) { "no agent card after the steer" }
    }

    /** In and out of sessions quickly, the one that waits for an approval included. */
    @Test
    fun inAndOutOfSessionsStaysResponsive() {
        val rows = listOf("sessions.row.fs-d3e842aa.needs_you", "sessions.row.fs-3041bbbb.limited")
        repeat(6) { round ->
            for (tab in listOf("diff", "chat", "terminal")) {
                tap(rows[round % 2])
                tap("session.tab.$tab")
                tap("nav.back")
            }
        }
        waitForTag("sessions.row.fs-d3e842aa.needs_you")
    }

    /** What was just drawn is still being read when the terminal goes: that must not reach a freed one. */
    @Test
    fun leavingATerminalRightAfterOutputIsSafe() {
        scrollToTag("sessions.row.fs-1b8e05cc.working", "fs-1b8e05cc")
        MockObserver(mockUrl).use { mac ->
            repeat(12) { round ->
                tap("sessions.row.fs-1b8e05cc.working")
                tap("session.tab.terminal")
                until("a live terminal, round $round", 20_000) { has(hasTestTag("session.terminal.screen") and SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "live")) }
                repeat(20) { mac.send("""{"channel":"flow","type":"flow.input","id":"fs-1b8e05cc","data_b64":"eA=="}""") }
                tap("nav.back")
                waitForTag("sessions.list")
            }
        }
        waitForTag("sessions.row.fs-1b8e05cc.working")
    }

    /** Back closes the file, then the session, and never the app before that. */
    @Test
    fun backGoesOnePageAtATime() {
        scrollToTag("sessions.row.fs-3040dddd.working", "fs-3040dddd")
        tap("sessions.row.fs-3040dddd.working")
        tap("session.tab.diff")
        tap("diff.file.crates/smooth-pearls/src/store.rs")
        waitForTag("diff.files.back")
        back()
        waitForTag("diff.files")
        back()
        waitForTag("sessions.list")
    }

    /**
     * Pairing with the mock: pass the link it printed as
     * `-Pandroid.testInstrumentationRunnerArguments.pairLink=smoothflow://pair?…`; skipped without.
     * The whole way on a device: pasted link, pairing, encrypted session, sealed frames. The mock's
     * link works once per start of the mock.
     */
    @Test
    fun pairsWithTheMockOverThePastedLink() {
        val link = argument("pairLink")
        assumeTrue("no pairLink argument", link != null)
        // A link without an address is for the mock the app is connected to.
        until("a connection") { graph.store.value.connection == FlowConnection.Connected }
        tap("sessions.connection")
        tap("connect.pair")
        type("pair.link", link!!)
        tap("pair.submit")
        waitForText("Paired with", 20_000)
        until("an encrypted session") { graph.client.pairing.value.encrypted }
        graph.client.snapshot("fs-d3e842aa")
        until("a sealed answer") { graph.store.value.screens["fs-d3e842aa"] != null }
    }
}
