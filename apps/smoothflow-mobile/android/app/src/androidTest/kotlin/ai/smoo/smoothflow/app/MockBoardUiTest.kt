package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowConnection
import ai.smoo.smoothflow.app.flow.obj
import ai.smoo.smoothflow.app.flow.str
import android.content.ContentValues
import android.graphics.Bitmap
import android.graphics.Rect
import android.provider.MediaStore
import android.view.accessibility.AccessibilityNodeInfo
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.launch
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Projects and agents, twin of the iPhone's `SmoothFlowUITests`. */
@RunWith(AndroidJUnit4::class)
class MockBoardUiTest : MockTest() {
    /** Its own words, or those inside it. */
    private fun says(tag: String, text: String) = has(hasTestTag(tag) and hasText(text, substring = true)) ||
        compose.onAllNodes(hasTestTag(tag) and hasText(text, substring = true)).fetchSemanticsNodes().isNotEmpty()

    /** It waits for the Mac. */
    private fun openStart() {
        until("the Mac") { graph.store.value.connection == FlowConnection.Connected }
        tap("home.start")
    }

    @Test
    fun aQuestionIsAnsweredOnHome() {
        waitForTag("board.ask.bob")
        waitForText("Redis or memory?")
        waitForTag("board.ask.send.bob").assertIsNotEnabled()
        type("board.ask.field.bob", "memory")
        tap("board.ask.send.bob")
        gone("board.ask.bob")
    }

    @Test
    fun aProjectShowsWhatWasSaidAndTakesAMessage() {
        scrollToTag("home.project.th-login1")
        tap("home.project.th-login1")
        waitForText("SMOODEV-1 · th-login1")
        waitForText("I split it in")
        tap("project.tab.tasks")
        waitForText("Cache the keys")
        tap("project.tab.changes")
        waitForText("src/login.rs")
        tap("project.tab.docs")
        waitForText("Keys first.")
        tap("project.composer.to.ada")
        type("project.composer.field", "how far are you?")
        tap("project.composer.send")
        until("the line to be empty") { !says("project.composer.field", "how far") }
        tap("project.tab.chat")
        waitForText("how far are you?")
        // An agent's page is a page further, and its project one back from there.
        scrollToTag("project.crew.ada", list = "project.page")
        tap("project.crew.ada")
        tap("agent.tab.task")
        waitForTag("agent.project")
        back()
        waitForTag("project.composer.field")
        back()
        waitForTag("sessions.list")
    }

    @Test
    fun aProjectGetsAnotherName() {
        scrollToTag("home.project.th-login1")
        tap("home.project.th-login1")
        tap("project.options")
        tap("project.rename")
        type("project.rename.field", "!")
        tap("project.rename.save")
        gone("project.rename.field")
    }

    @Test
    fun helpersStandUnderWhoStartedThem() {
        scrollToTag("home.agent.ivy")
        until("uma") { has("home.agent.uma") }
        assertTrue("uma is a line below ivy", top("home.agent.uma") > top("home.agent.ivy"))
        assertTrue(says("home.runsOn.ivy", "Claude Code, Opus 5.6"))
    }

    @Test
    fun aClosedAgentIsResumedAndItsTerminalIsOneTapAway() {
        scrollToTag("home.agent.max")
        assertTrue(says("home.agent.max", "Closed 3h ago"))
        assertTrue(says("home.agent.max", "Codex, GPT-6.3 Astra"))
        tap("home.agent.max")
        waitForTag("resume.max")
        assertFalse("nobody would read a message", has("agent.composer.field"))
        back()
        scrollToTag("resume.max")
        tap("resume.max")
        until("max to run") { has("home.terminal.max") || runCatching { scrollToTag("home.terminal.max") }.isSuccess }
        tap("home.terminal.max")
        waitForTag("session.terminal.screen")
        until("the terminal to say something", 20_000) { says("session.terminal.screen", "Watching max") }
    }

    /** An agent's terminal goes by the same frames, also for one that runs in a window of its own. */
    @Test
    fun anAgentsTerminalOpensAndTakesKeysAndWords() {
        scrollToTag("home.agent.ivy")
        tap("home.agent.ivy")
        MockObserver(mockUrl).use { mac ->
            assertTrue(mac.isOpen)
            fun arrived(text: String) = mac.waitFor(10_000) { it.str("id") == "agent:ivy" && it.str("data_b64") == java.util.Base64.getEncoder().encodeToString(text.toByteArray()) }
            tap("agent.tab.terminal")
            waitForTag("session.terminal.screen")
            until("the terminal to say something", 20_000) { says("session.terminal.screen", "Watching ivy") }
            until("its text to be drawn") { isDrawn("session.terminal.screen") }
            node("session.terminal.key.ctrlC").performScrollTo()
            tap("session.terminal.key.ctrlC")
            assertTrue("the key never arrived: ${mac.summary()}", arrived("\u0003"))

            type("session.terminal.writer", "the plan")
            tap("session.terminal.writer.send")
            assertTrue("what was written never arrived: ${mac.summary()}", arrived("the plan"))
            assertTrue("nor did Return", arrived("\r"))
            until("the line to be empty") { !says("session.terminal.writer", "the plan") }

            // Ctrl is for the terminal: ^R, not an r in the text.
            node("session.terminal.key.ctrl").performScrollTo()
            tap("session.terminal.key.ctrl")
            type("session.terminal.writer", "r")
            assertTrue("Ctrl and a letter never arrived: ${mac.summary()}", arrived("\u0012"))
            assertFalse(says("session.terminal.writer", "r") && node("session.terminal.writer").fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)?.text == "r")

            node("session.terminal.writes").performScrollTo()
            tap("session.terminal.writes")
            gone("session.terminal.writer")
            tap("session.terminal.writes")
            waitForTag("session.terminal.writer")
            tap("agent.tab.chat")
            waitForTag("agent.composer.field")
        }
    }

    /** From the phone's own photo picker into an agent's chat, and from there into its terminal. */
    @Test
    fun aPhotoGoesToAnAgentAndIntoItsTerminal() {
        val resolver = ApplicationProvider.getApplicationContext<SmoothFlowApplication>().contentResolver
        val photo = checkNotNull(resolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, ContentValues().apply {
            put(MediaStore.Images.Media.DISPLAY_NAME, "smoothflow-test.jpg")
            put(MediaStore.Images.Media.MIME_TYPE, "image/jpeg")
        }))
        try {
            resolver.openOutputStream(photo)!!.use { grainy().compress(Bitmap.CompressFormat.JPEG, 90, it) }
            scrollToTag("home.agent.ivy")
            tap("home.agent.ivy")
            pickAPhoto("agent.composer.attach")
            type("agent.composer.field", "Look at this")
            until("the words") { says("agent.composer.field", "Look at this") }
            snap("attach-chat")
            tap("agent.composer.send")
            gone("attached.item")
            waitForText("Look at this")
            waitForText("Photo-")
            tap("agent.tab.terminal")
            // The connection is lost halfway, and the photo gets there all the same.
            MockObserver(mockUrl).use { mac ->
                mac.send("""{"channel":"flow","type":"flow.mock.lose"}""")
                assertTrue(mac.summary(), mac.waitFor { it.str("type") == "flow.mock.lose.ok" })
            }
            val seen = CopyOnWriteArrayList<FlowConnection>()
            val watching = graph.scope.launch { graph.store.state.collect { seen += it.connection } }
            pickAPhoto("session.terminal.attach")
            watching.cancel()
            assertTrue("the connection was never lost: ${seen.distinct()}", seen.any { it != FlowConnection.Connected })
            until("the terminal") { says("session.terminal.screen", "Watching ivy") }
            Thread.sleep(700)
            snap("attach-terminal")
            tap("session.terminal.writer.send")
            gone("attached.item")
            until("the path in the terminal") { says("session.terminal.screen", "phone-files") }
        } finally {
            resolver.delete(photo, null, null)
        }
    }

    /** Grain doesn't get smaller as a JPEG, so this goes in several pieces. */
    private fun grainy(): Bitmap {
        val random = java.util.Random(1)
        val dots = IntArray(1600 * 1200) { 0xFF000000.toInt() or (random.nextInt() and 0xFFFFFF) }
        return Bitmap.createBitmap(dots, 1600, 1200, Bitmap.Config.ARGB_8888)
    }

    private fun pickAPhoto(button: String) {
        tap(button)
        tap("attach.photos")
        // Another app draws it, so it is found the way TalkBack does.
        val ui = InstrumentationRegistry.getInstrumentation().uiAutomation
        fun find(node: AccessibilityNodeInfo?, wanted: (String) -> Boolean): Rect? {
            if (node == null) return null
            if (listOfNotNull(node.text, node.contentDescription).any { wanted(it.toString()) }) return Rect().apply(node::getBoundsInScreen)
            for (i in 0 until node.childCount) find(node.getChild(i), wanted)?.let { return it }
            return null
        }
        fun touch(at: Rect) = shell("input tap ${at.centerX()} ${at.centerY()}")
        until("the photo picker", 30_000) {
            Thread.sleep(1_000)
            val done = find(ui.rootInActiveWindow) { Regex("(Add|Done)\\b.*").matches(it) }
            // Its sheet is still coming up at first, and takes no tap then.
            if (done != null) touch(done) else find(ui.rootInActiveWindow) { it.startsWith("Photo taken") }?.let(::touch)
            done != null
        }
        until("the photo on the Mac", 20_000) { has(hasText("On your Mac")) }
    }

    /** Text in the terminal's memory is not yet text on the screen. */
    private fun isDrawn(tag: String): Boolean {
        val p = node(tag).captureToImage().toPixelMap()
        val ground = p[p.width - 1, p.height - 1]
        var inked = 0
        for (y in 0 until p.height step 2) for (x in 0 until p.width step 2) if (kotlin.math.abs(p[x, y].luminance() - ground.luminance()) > 0.3f) inked++
        return inked > 50
    }

    private fun count(tag: String) = compose.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes().size

    @Test
    fun anAgentIsTalkedToWithoutItsTerminal() {
        scrollToTag("home.project.th-login1")
        tap("home.project.th-login1")
        scrollToTag("project.crew.ada", list = "project.page")
        tap("project.crew.ada")
        waitForTag("talk.working").assertIsDisplayed()
        assertFalse("it opens at the end", has("talk.end"))
        snap("talk")
        val question = hasText("Earlier question 11")
        scrollTo(question, "an earlier question", "talk.page")
        snap("talk-table")
        scrollToTag("talk.earlier", list = "talk.page")
        val first = compose.onNode(hasText("Earlier question 11"), useUnmergedTree = true)
        first.assertIsDisplayed()
        tap("talk.earlier")
        until("what came before") { has(hasText("Earlier answer 10.")) }
        first.assertIsDisplayed()
        snap("talk-earlier")
        // It is still working, and that doesn't take the page away from somebody who reads.
        tap("talk.end")
        waitForTag("talk.working").assertIsDisplayed()
        compose.onAllNodesWithTag("talk.work", useUnmergedTree = true).onFirst().performClick()
        until("the steps") { count("talk.step") == 2 }
        snap("talk-steps")
        compose.onAllNodesWithTag("talk.step", useUnmergedTree = true)[1].performClick()
        waitForText("The file changed since it was read")
        snap("talk-step")
        tap("talk.step.done")
        gone("talk.step.done")

        tap("agent.composer.stop")
        waitForText("Stopped")
        type("agent.composer.field", "Please run the tests")
        tap("agent.composer.send")
        waitForTag("talk.option.0")
        waitForTag("agent.composer.send").assertIsNotEnabled()
        node("talk.option.2").assertIsDisplayed()
        snap("talk-question")
        tap("talk.option.0")
        waitForText("Done.")
        waitForTag("talk.copy")
        snap("talk-answered")
        assertFalse(has("talk.option.0"))
    }

    @Test
    fun aQuestionTakesTheWordsOfThePersonOrOpensTheTerminal() {
        scrollToTag("board.ask.open.bob")
        tap("board.ask.open.bob")
        waitForTag("talk.option.0")
        waitForText("Shared by every server")
        assertFalse("that one is the composer", has("talk.option.2"))
        snap("talk-own-words")
        type("agent.composer.field", "In the keychain")
        tap("agent.composer.send")
        waitForText("Answered: In the keychain")
        tap("nav.back")
        scrollToTag("home.project.th-login1")
        tap("home.project.th-login1")
        scrollToTag("project.crew.eve", list = "project.page")
        tap("project.crew.eve")
        tap("talk.terminal")
        waitForTag("session.terminal.screen")
    }

    /** An agent on no pearl still has the steps and the files it wrote. */
    @Test
    fun anAgentWithoutAPearlShowsItsStepsAndDocs() {
        scrollToTag("home.agent.ivy")
        tap("home.agent.ivy")
        tap("agent.tab.task")
        waitForText("Measure it")
        tap("agent.tab.docs")
        waitForText("findings.md")
        tap("agent.tab.chat")
        type("agent.composer.field", "hello ivy")
        tap("agent.composer.send")
        until("the line to be empty") { !says("agent.composer.field", "hello ivy") }
    }

    /** A folder has a page, and an agent starts in it. */
    @Test
    fun aFolderOpensAndAnAgentStartsThere() {
        scrollToTag("home.folders")
        tap("home.folders")
        scrollToTag("home.folder.smooth")
        tap("home.folder.smooth")
        waitForTag("folder.title")
        waitForTag("folder.stands")
        scrollToTag("folder.file.login-plan.md", list = "folder.page")
        tap("folder.file.login-plan.md")
        waitForText("The profile can wait.")
        back()
        scrollToTag("folder.file.before.html", list = "folder.page")
        tap("folder.file.before.html")
        waitForText("This file is 17 MB, too big to send to a phone. Open it on the Mac.")
        scrollToTag("folder.file.login-audit.pdf", list = "folder.page")
        tap("folder.file.login-audit.pdf")
        waitForTag("file.page.0")
        back()
        scrollToTag("folder.start", list = "folder.page")
        tap("folder.start")
        waitForTag("start.folder.smooth").assertIsSelected()
        type("start.said", "tidy folder")
        tap("start.go")
        // The agent's own page, which says where it is.
        waitForTag("agent.composer.field")
        waitForText("tidy-folder")
    }

    /** One sentence, a folder that isn't there yet, and a team. */
    @Test
    fun aTeamStartsInANewFolder() {
        openStart()
        type("start.said", "Build a recipe scaler")
        tap("start.new")
        waitForText("/dev/recipe-scaler")
        assertTrue(says("start.go", "Start in recipe-scaler"))
        // Nothing is in it to distrust.
        node("start.trust").assertIsOn()
        node("start.change").performScrollTo()
        tap("start.change")
        waitForTag("start.who.build").performScrollTo()
        tap("start.who.build")
        until("the team") { says("start.who", "1 helper") }
        tap("start.go")
        waitForTag("project.composer.field")
        back()

        // What the Mac refuses is said on the sheet, and nothing that was typed is lost.
        openStart()
        type("start.said", "look")
        tap("start.clone")
        node("start.trust").assertIsOff()
        type("start.clone.from", "nonsense")
        tap("start.go")
        waitForText("is not a repository")
        node("start.said").assertTextContains("look")
    }

    /** A plain terminal needs no words, and opens on the Mac. */
    @Test
    fun aTerminalStartsInAFolder() {
        MockObserver(mockUrl).use { mac ->
            assertTrue(mac.isOpen)
            openStart()
            tap("start.shell")
            gone("start.said")
            tap("start.folder.smooth")
            waitForTag("start.go").assertIsEnabled()
            tap("start.go")
            assertTrue(
                "no terminal was opened in the folder: ${mac.summary()}",
                mac.waitFor(10_000) { it.obj("session")?.let { s -> s.str("kind") == "shell" && s.str("worktree") == "/Users/you/dev/smooai/smooth" } == true },
            )
        }
    }

    /** One field finds an agent, a project and a pearl, and opens each. */
    @Test
    fun searchFindsEverything() {
        tap("home.search")
        waitForTag("search.project.th-login1")
        type("search.field", "quieter")
        until("the pearl") { has(tagged("search.pearl.")) }
        assertFalse(has("search.project.th-login1"))
        compose.onNode(tagged("search.pearl."), useUnmergedTree = true).performClick()
        waitForTag("project.composer.field")
        type("project.composer.field", "quietly please")
        tap("project.composer.send")
        until("the start") { !says("project.composer.field", "quietly please") }
        tap("nav.back")
        tap("search.clear")
        type("search.field", "ivy")
        tap("search.agent.ivy")
        waitForTag("agent.composer.field")
    }
}
