package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.str
import android.graphics.Bitmap
import android.os.ParcelFileDescriptor
import android.util.Log
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeTimeoutException
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.printToString
import androidx.compose.ui.test.requestFocus
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule

/**
 * The app against the mock Mac. Start it on this computer first (`node mock/server.mjs 8787` in
 * apps/smoothflow-mobile); the emulator reaches it as `ws://10.0.2.2:8787/ws`. Another port goes in
 * with `-Pandroid.testInstrumentationRunnerArguments.mockUrl=ws://10.0.2.2:<port>/ws`.
 *
 * The app has no code of its own for tests: dev mode is set in its settings, then it is opened.
 */
abstract class MockTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    protected lateinit var scenario: ActivityScenario<MainActivity>
    protected val graph get() = ApplicationProvider.getApplicationContext<SmoothFlowApplication>().graph
    protected val mockUrl: String = argument("mockUrl") ?: BuildConfig.MOCK_URL

    protected fun argument(name: String): String? = InstrumentationRegistry.getArguments().getString(name)?.takeIf { it.isNotBlank() }

    /** False skips the class: no mock is needed then. */
    protected open fun isWanted() = true

    @Before
    fun openOnTheMock() {
        org.junit.Assume.assumeTrue(isWanted())
        // An emulator's system UI stops responding now and then; its dialog would take the focus.
        shell("settings put global hide_error_dialogs 1")
        shell("pm grant ${BuildConfig.APPLICATION_ID} android.permission.POST_NOTIFICATIONS")
        // And its lesson about leaving a full screen, once for every phone.
        shell("settings put secure immersive_mode_confirmations confirmed")
        // Every picture of a test in the dark: `-e dark true`.
        shell("cmd uimode night ${if (argument("dark") != null) "yes" else "no"}")
        // The mock remembers what happened: back to its seed, the order of tests is no contract.
        MockObserver(mockUrl).use { mac ->
            assertTrue("the mock at $mockUrl never accepted a connection: ${mac.lastError}", mac.isOpen)
            mac.send("""{"channel":"flow","type":"flow.mock.reset"}""")
            assertTrue("the mock never acknowledged the reset: ${mac.summary()}", mac.waitFor { it.str("type") == "flow.mock.reset.ok" })
        }
        runBlocking {
            graph.pairings.load().forEach { graph.pairings.remove(it.daemonDevice) }
            graph.settings.update { it.copy(useMock = true, mockUrl = mockUrl, mockDaemonDevice = null, tailnetMac = null, setupDone = true) }
        }
        ApplicationProvider.getApplicationContext<SmoothFlowApplication>().getSharedPreferences("terminal", 0).edit().clear().commit()
        graph.store.setFilter(null)
        graph.outsidePairing.drop()
        graph.client.say(null)
        graph.client.reconnect()
        scenario = ActivityScenario.launch(MainActivity::class.java)
    }

    @After
    fun close() {
        if (::scenario.isInitialized) scenario.close()
    }

    protected fun node(tag: String): SemanticsNodeInteraction = compose.onNodeWithTag(tag, useUnmergedTree = true)

    protected fun has(matcher: SemanticsMatcher) = compose.onAllNodes(matcher, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
    protected fun has(tag: String) = has(hasTestTag(tag))

    /** Waits, and on a timeout leaves the sessions and the whole screen in the log. */
    protected fun until(what: String, timeoutMs: Long = 15_000, done: () -> Boolean) {
        try {
            compose.waitUntil(what, timeoutMs, done)
        } catch (e: ComposeTimeoutException) {
            val st = graph.store.value
            Log.e(TAG, "timeout waiting for $what; ${st.connection} " + st.sessions.values.joinToString { "${it.id}/${it.title}/${it.state}/${it.detail}/${it.attention?.reason}" } + "; ${st.diffNotices} ${st.lastError}")
            runCatching { compose.onAllNodes(androidx.compose.ui.test.isRoot(), useUnmergedTree = true).printToString(40).chunked(3500).forEach { Log.e(TAG, it) } }
            runCatching { snap("failure-${what.filter(Char::isLetterOrDigit).take(40)}") }
            throw e
        }
    }

    protected fun waitForTag(tag: String, timeoutMs: Long = 15_000): SemanticsNodeInteraction {
        until(tag, timeoutMs) { has(tag) }
        return node(tag)
    }

    protected fun waitForText(text: String, timeoutMs: Long = 15_000) = until("text $text", timeoutMs) { has(hasText(text, substring = true)) }
    protected fun gone(tag: String, timeoutMs: Long = 10_000) = until("$tag to go", timeoutMs) { !has(tag) }
    protected fun tap(tag: String, timeoutMs: Long = 15_000) { waitForTag(tag, timeoutMs).performClick() }

    /**
     * Writes as a person does: into the field first, and the words once the keyboard is there. Words put in before the keyboard has
     * connected can be taken back by it, and what stands beside the field moves up with it, so that a tap aimed earlier hits nothing.
     */
    protected fun type(tag: String, text: String) {
        waitForTag(tag).requestFocus()
        // No failure when it stays away: a device may have real keys.
        val end = System.currentTimeMillis() + 5_000
        while (!isKeyboardThere() && System.currentTimeMillis() < end) Thread.sleep(50)
        var before = topOrNull(tag)
        var same = 0
        until("$tag to stand still") {
            Thread.sleep(150)
            val now = topOrNull(tag)
            same = if (now == before) same + 1 else 0
            before = now
            same >= 2
        }
        node(tag).performTextInput(text)
    }

    /** Rows below the fold aren't composed, so a list is scrolled to them by tag. */
    protected fun scrollToTag(tag: String, session: String? = null, list: String = "sessions.list") {
        session?.let { until("session $it") { graph.store.value.sessions.containsKey(it) } }
        waitForTag(list)
        // Again until it is there: what the Mac answers meanwhile comes in above it and moves it away.
        until("$tag in $list") { runCatching { node(list).performScrollToNode(hasTestTag(tag)) }.isSuccess && has(tag) }
    }

    /** What the app knows is in the list a moment later, and only then can it be scrolled to. */
    protected fun scrollTo(row: SemanticsMatcher, what: String, list: String = "sessions.list") =
        until("$what in $list") { runCatching { node(list).performScrollToNode(row) }.isSuccess }

    /** The code on the mock's screen right now, good once. */
    protected fun pairingLink(): String = MockObserver(mockUrl).use { mac ->
        mac.send("""{"channel":"flow","type":"flow.mock.pair"}""")
        checkNotNull(mac.find { it.str("type") == "flow.mock.pair.ok" }?.str("link")) { "the mock gives no link" }
    }

    /** Top of the node, or null when it isn't composed. */
    protected fun topOrNull(tag: String): Float? = compose.onAllNodes(hasTestTag(tag), useUnmergedTree = true).fetchSemanticsNodes().firstOrNull { it.layoutInfo.isPlaced }?.positionInRoot?.y
    protected fun top(tag: String): Float = checkNotNull(topOrNull(tag)) { "$tag isn't on screen" }

    protected fun tagged(start: String, end: String = "") = SemanticsMatcher("$start*$end") { node ->
        node.config.getOrNull(SemanticsProperties.TestTag)?.let { it.startsWith(start) && it.endsWith(end) } == true
    }

    protected fun back() = InstrumentationRegistry.getInstrumentation().uiAutomation.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)

    /** Back puts the keyboard away, but without one it would close the sheet. */
    protected fun hideKeyboard() {
        if (isKeyboardUp()) back()
        until("no keyboard") { !isKeyboardUp() }
    }

    /** Not only asked for, but on the screen. */
    private fun isKeyboardThere() = shell("dumpsys input_method").let { "mInputShown=true" in it && "mWindowVisible=true" in it }

    protected fun isKeyboardUp() = shell("dumpsys input_method").contains("mInputShown=true")

    protected fun shell(cmd: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(cmd)).bufferedReader().use { it.readText() }

    /** A picture of the screen, in the app's own external folder. */
    protected fun snap(name: String) {
        val folder = File(InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null), "screenshots").apply { mkdirs() }
        val picture = checkNotNull(InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()) { "no picture of $name" }
        File(folder, "$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private companion object {
        const val TAG = "SmoothFlowTest"
    }
}
