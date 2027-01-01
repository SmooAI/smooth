package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.str
import ai.smoo.smoothflow.app.guard.ChipKey
import ai.smoo.smoothflow.app.guard.FaceProblem
import ai.smoo.smoothflow.app.guard.P256
import ai.smoo.smoothflow.app.screen.MacScreen
import ai.smoo.smoothflow.app.screen.ScreenDecoder
import ai.smoo.smoothflow.app.screen.ScreenTalk
import android.graphics.Bitmap
import android.view.inputmethod.InputMethodManager
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.click
import androidx.compose.ui.test.doubleClick
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pinch
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.swipeDown
import androidx.lifecycle.Lifecycle
import androidx.test.platform.app.InstrumentationRegistry
import java.security.interfaces.ECPublicKey
import java.util.UUID
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.double
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** The mock does the Guard's half on its own (mock/board/screen.mjs), with a real picture. */
class MacScreenUiTest : MockTest() {
    private lateinit var mac: MockObserver
    private var told = JsonObject(emptyMap())
    private var asked = 0

    @Before
    fun pretend() {
        graph.face = PretendKey
        // A Mac that an earlier test knew, with a key that is gone.
        runBlocking { graph.screen().forget() }
        mac = MockObserver(mockUrl)
    }

    @After
    fun letGo() {
        ask(""","looking":false""")
        mac.close()
        InstrumentationRegistry.getInstrumentation().runOnMainSync(graph::unwatch)
        graph.face = ChipKey(InstrumentationRegistry.getInstrumentation().targetContext)
    }

    private fun ask(with: String = "") {
        val ref = System.nanoTime().toInt() and 0xFFFFFF or (asked++ shl 24)
        mac.send("""{"channel":"flow","type":"flow.mock.screen","ref":$ref$with}""")
        told = checkNotNull(mac.find { it.str("type") == "flow.mock.screen.ok" && it["ref"]?.jsonPrimitive?.intOrNull == ref }) { "the mock doesn't answer" }
    }

    private fun looks(): List<JsonObject> {
        ask()
        return (told["looks"] as? JsonArray)?.map { it.jsonObject }.orEmpty()
    }

    /** How much of the Mac was asked for last, across. */
    private fun wide() = looks().lastOrNull()?.get("rect")?.jsonArray?.get(1)?.jsonArray?.get(0)?.jsonPrimitive?.double ?: 0.0

    private fun pointer(): List<Double> {
        ask()
        return (told["pointer"] as? JsonArray)?.map { it.jsonPrimitive.double }.orEmpty()
    }

    /** The buttons and the pointer aren't the picture, so only a part without them. */
    private fun isShown(): Boolean {
        val all = checkNotNull(InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()).copy(Bitmap.Config.ARGB_8888, false)
        val light = (0 until 64).sumOf { x -> (0 until 64).count { y -> (all.getPixel(all.width / 4 + x * all.width / 128, all.height / 2 + y * all.height / 8 / 64) shr 8 and 0xFF) > 12 } }
        return light > 64 * 64 / 2
    }

    private fun isOn(tag: String) = node(tag).fetchSemanticsNode().config.getOrNull(SemanticsProperties.Selected) == true
    private fun digits() = node("screen.digits").fetchSemanticsNode().config[SemanticsProperties.Text].joinToString("") { it.text }

    @Test
    fun theMacsScreenIsAllowedOnceThenSeenAndMoved() {
        ask(""","looking":true""")
        tap("home.screen")
        waitForTag("screen.digits")
        val first = digits()
        ask()
        assertEquals("both have to show the same", first, told.str("digits"))
        assertFalse(has("screen.canvas"))
        snap("screen-digits")
        // The Mac may be seen only through another app here: leaving to answer must not end it.
        scenario.moveToState(Lifecycle.State.CREATED)
        scenario.moveToState(Lifecycle.State.RESUMED)
        until("it asks again by itself", 20_000) { has("screen.digits") && digits() != first }
        scenario.moveToState(Lifecycle.State.CREATED)
        ask(""","allow":true""")
        scenario.moveToState(Lifecycle.State.RESUMED)
        waitForTag("screen.canvas")
        until("the Mac's picture on the screen") { isShown() }
        until("the Mac hears that it was drawn") { looks().isNotEmpty() && (told["drew"]?.jsonPrimitive?.intOrNull ?: 0) > 0 }
        snap("screen-live")
        // It goes after the pointer by itself.
        val start = looks().size
        until("it follows the pointer") { looks().size > start + 5 }

        assertTrue(isOn("screen.follow"))
        node("screen.canvas").performTouchInput { swipeLeft() }
        until("moving it by hand stops the following", 5_000) { !isOn("screen.follow") }
        val before = wide()
        node("screen.canvas").performTouchInput { pinch(center - Offset(100f, 0f), center - Offset(300f, 0f), center + Offset(100f, 0f), center + Offset(300f, 0f)) }
        until("a pinch shows less of it, larger", 5_000) { wide() < before * 0.8 }
        snap("screen-close-up")
        node("screen.canvas").performTouchInput { doubleClick() }
        until("a double tap shows all of it", 5_000) { wide() >= 1919 }
        snap("screen-whole")
        val automation = InstrumentationRegistry.getInstrumentation().uiAutomation
        try {
            automation.setRotation(android.app.UiAutomation.ROTATION_FREEZE_90)
            until("it turns") { node("screen.canvas").fetchSemanticsNode().size.run { width > height } }
            Thread.sleep(1000)
            snap("screen-landscape")
            tap("screen.displays")
            tap("screen.display.2")
            until("the other display") { looks().last()["display"]?.jsonPrimitive?.intOrNull == 2 }
            until("its picture") { isShown() }
            tap("screen.close")
        } finally {
            automation.setRotation(android.app.UiAutomation.ROTATION_FREEZE_0)
            automation.setRotation(android.app.UiAutomation.ROTATION_UNFREEZE)
        }
        // Next time nobody at the Mac is asked.
        tap("home.screen")
        waitForTag("screen.canvas")
        until("the picture again") { isShown() }
        tap("screen.close")
        waitForTag("sessions.list")
    }

    /** What came since the last time, in short: "left down", "type a", "scroll". */
    private var seen = 0
    private fun new(): List<String> {
        ask()
        val all = (told["inputs"] as? JsonArray)?.map { it.jsonObject }.orEmpty()
        return all.drop(seen).map { m ->
            val (kind, what) = m.entries.first()
            val inside = what.jsonObject
            val first = (inside["_0"] as? JsonPrimitive)?.content
            when (kind) {
                "button" -> "$first ${if (inside["isDown"]?.jsonPrimitive?.booleanOrNull == true) "down" else "up"}"
                "type", "key" -> "$kind $first"
                else -> kind
            }
        }.also { seen = all.size }
    }

    private fun expect(why: String, vararg what: String) {
        val got = ArrayList<String>()
        runCatching { until(why, 5_000) { got += new(); got.size >= what.size } }
        assertEquals(why, what.toList(), got)
    }

    /** Fingers are the Mac's mouse, and the keyboard is its keyboard. */
    @Test
    fun theMacIsUsedFromThePhone() {
        ask(""","looking":false""")
        tap("home.screen")
        until("digits or the picture") { has("screen.digits") || has("screen.canvas") }
        if (has("screen.digits")) ask(""","allow":true""")
        val canvas = waitForTag("screen.canvas")
        waitForTag("screen.keyboard")
        new()
        until("the picture") { isShown() }
        snap("control-start")

        // The pointer goes with the finger; the picture goes past below it.
        val start = pointer()
        canvas.performTouchInput {
            down(center)
            repeat(10) { moveBy(Offset(width * 0.03f, 0f)) }
            up()
        }
        until("it moves with the finger", 5_000) { pointer()[0] > start[0] + 60 }
        assertEquals("moving isn't clicking", emptyList<String>(), new())

        canvas.performTouchInput { click() }
        expect("a tap is a click", "left down", "left up")
        canvas.performTouchInput { doubleClick() }
        expect("two taps are two clicks", "left down", "left up", "left down", "left up")
        canvas.performTouchInput {
            down(0, center)
            down(1, center + Offset(200f, 0f))
            advanceEventTime(40)
            up(0)
            up(1)
        }
        expect("two fingers are the right button", "right down", "right up")

        val before = pointer()
        canvas.performTouchInput {
            down(center)
            advanceEventTime(700)
            repeat(10) { moveBy(Offset(-width * 0.03f, 0f)) }
            up()
        }
        expect("holding is dragging", "left down", "left up")
        assertTrue(pointer()[0] < before[0] - 60)

        val close = wide()
        canvas.performTouchInput { pinch(center - Offset(400f, 0f), center - Offset(150f, 0f), center + Offset(400f, 0f), center + Offset(150f, 0f)) }
        until("a pinch shows more", 5_000) { wide() > close * 1.4 }
        tap("screen.fit")
        until("both displays fit", 5_000) { wide() >= 3839 }
        Thread.sleep(1000)
        snap("control-both-displays")
        assertEquals("a pinch clicks nothing", emptyList<String>(), new().filter { it != "scroll" })
        tap("screen.fit")
        until("and back to reading size", 5_000) { wide() < 1000 }

        tap("screen.mouse")
        waitForTag("screen.button.middle").performTouchInput { click() }
        expect("the middle button", "middle down", "middle up")
        waitForTag("screen.button.left").performSemanticsAction(SemanticsActions.OnClick)
        expect("TalkBack's click", "left down", "left up")
        // One finger holds the button while another drags.
        val from = pointer()
        node("screen.button.left").performTouchInput { down(5, center) }
        canvas.performTouchInput {
            down(6, center)
            repeat(10) { moveBy(6, Offset(width * 0.02f, 0f)) }
            up(6)
        }
        until("it drags while the button is held", 5_000) { pointer()[0] > from[0] + 40 }
        assertEquals(listOf("left down"), new())
        node("screen.button.left").performTouchInput { up(5) }
        expect("and lets go", "left up")
        snap("control-buttons")
        tap("screen.mouse")

        tap("screen.keyboard")
        val input = InstrumentationRegistry.getInstrumentation().targetContext.getSystemService(InputMethodManager::class.java)
        until("the keyboard") { has("screen.key.cmd") && input.isAcceptingText }
        Thread.sleep(1500)
        val whole = canvas.fetchSemanticsNode().size.height
        assertTrue("the picture ends above the keyboard", whole < 1500)
        snap("control-keyboard")
        val hands = InstrumentationRegistry.getInstrumentation()
        hands.sendStringSync("hi")
        expect("letters", "type h", "type i")
        tap("screen.key.cmd")
        hands.sendStringSync("c")
        expect("a shortcut", "key cmd+c")
        hands.sendStringSync("c")
        expect("⌘ counts once", "type c")
        tap("screen.key.escape")
        hands.sendKeyDownUpSync(android.view.KeyEvent.KEYCODE_ENTER)
        expect("keys", "key escape", "key return")
        tap("screen.keyboard")
        gone("screen.key.cmd")

        tap("screen.help")
        waitForText("Drags and drops")
        Thread.sleep(600)
        snap("control-help")
        node("screen.helpsheet").performTouchInput { swipeDown() }
        back()
        gone("screen.helpsheet")
        tap("screen.hide")
        waitForTag("screen.show")
        gone("screen.close")
        snap("control-hidden")
        tap("screen.show")
        waitForTag("screen.keyboard")
        back()
        waitForTag("sessions.list")
    }

    /** The display it looks at now. */
    private fun display() = looks().lastOrNull()?.get("display")?.jsonPrimitive?.long

    private fun says(tag: String, words: String) = until("$tag to say $words", 10_000) { has(tag) && has(hasText(words, substring = true)) }

    /** From Home to the agent's window, then over to the person and back (SMOODEV-4339). */
    @Test
    fun anAgentIsWatchedTakenOverHandedBackAndStopped() {
        val agentWindow = ScreenTalk.AGENT_WINDOW
        val window = """{"id":$agentWindow,"name":"Notes","size":[1200,800],"scale":2,"origin":[2100,150],"takesInput":false}"""
        fun asks(agent: String, app: String, isSensitive: Boolean) =
            ask(""","agents":{"question":{"id":"${UUID.randomUUID().toString().uppercase()}","agent":"$agent","app":"$app","isSensitive":$isSensitive}}""")

        waitForTag("sessions.list")
        assertFalse(has("home.agent"))
        asks("ivy", "Notes", false)
        says("home.agent", "ivy wants to use Notes on your Mac")
        Thread.sleep(500)
        snap("agent-home-asks")
        tap("home.agent")
        until("digits or the picture") { has("screen.digits") || has("screen.canvas") }
        if (has("screen.digits")) ask(""","allow":true""")
        says("screen.question", "ivy wants to use Notes")
        assertTrue(has("screen.question.always"))
        Thread.sleep(1500)
        snap("agent-question")
        tap("screen.question.once")
        says("screen.agent", "ivy is using Notes")
        assertFalse(has("screen.question"))

        // It came for the agent, so it goes to its window once there is one.
        ask(""","agents":{"window":$window}""")
        until("the agent's window", 5_000) { display() == agentWindow }
        waitForTag("screen.agent.whole")
        assertFalse("only to look at", has("screen.keyboard"))
        until("its picture") { isShown() }
        snap("agent-watch")
        tap("screen.help")
        waitForText("Reading size there, and back.")
        Thread.sleep(600)
        snap("agent-help")
        back()
        gone("screen.helpsheet")
        tap("screen.agent.whole")
        until("the whole screen", 5_000) { display() == ScreenTalk.EVERYTHING }
        tap("screen.agent.watch")
        until("the window again", 5_000) { display() == agentWindow }

        // Left for another app and back.
        scenario.moveToState(Lifecycle.State.CREATED)
        scenario.moveToState(Lifecycle.State.RESUMED)
        if (!has("screen.agent.whole")) until("it is there again") { has("screen.agent.whole") }
        until("and at the window") { display() == agentWindow }

        tap("screen.agent.takeOver")
        says("screen.agent", "You have taken over. ivy waits.")
        until("the display the window is on", 5_000) { display() == 2L }
        until("the pointer in the middle of the window", 5_000) { pointer() == listOf(780.0, 550.0) }
        waitForTag("screen.keyboard")
        Thread.sleep(1500)
        snap("agent-taken-over")
        tap("screen.hide")
        waitForTag("screen.show")
        assertTrue("whoever holds it can always give it back", has("screen.agent.handBack"))
        tap("screen.show")
        tap("screen.agent.handBack")
        says("screen.agent", "ivy is using Notes")
        until("the window after the hand back", 5_000) { display() == agentWindow }

        asks("bob", "Mail", true)
        says("screen.question", "bob wants to use Mail")
        assertFalse("not for good", has("screen.question.always"))
        snap("agent-question-sensitive")
        val automation = InstrumentationRegistry.getInstrumentation().uiAutomation
        try {
            automation.setRotation(android.app.UiAutomation.ROTATION_FREEZE_90)
            until("it turns") { node("screen.canvas").fetchSemanticsNode().size.run { width > height } }
            Thread.sleep(1500)
            snap("agent-question-landscape")
            tap("screen.question.no")
            gone("screen.question")
            waitForTag("screen.agent")
            Thread.sleep(500)
            snap("agent-watch-landscape")
        } finally {
            automation.setRotation(android.app.UiAutomation.ROTATION_FREEZE_0)
            automation.setRotation(android.app.UiAutomation.ROTATION_UNFREEZE)
        }

        until("it turns back") { node("screen.canvas").fetchSemanticsNode().size.run { width < height } }
        back()
        says("home.agent", "ivy is using Notes on your Mac")
        Thread.sleep(500)
        snap("agent-home-works")
        tap("home.agent")
        until("its window from Home") { display() == agentWindow }
        tap("screen.agent.stop")
        gone("screen.agent")
        until("the whole screen after Stop", 5_000) { display() == ScreenTalk.EVERYTHING }
        ask()
        assertEquals(listOf("answer", "takeOver", "handBack", "answer", "stopAgents"), told["said"]?.jsonArray?.map { it.jsonObject.keys.first() })
        tap("screen.close")
        waitForTag("sessions.list")
        gone("home.agent")
    }

    @Test
    fun aPictureFromTheMacIsDecodedAndADamagedOneAsksForAnother() {
        val whole = ScreenTalk.message(InstrumentationRegistry.getInstrumentation().context.assets.open("screen.bin").readBytes()) as ScreenTalk.Picture
        val shown = LinkedBlockingQueue<MacScreen.Shown>()
        val lost = LinkedBlockingQueue<String>()
        val d = ScreenDecoder(shown::add, { lost += "lost" }, { lost += "broken" })
        try {
            d.take(whole)
            assertEquals(MacScreen.Shown(whole.number, whole.display, whole.rect), shown.poll(10, TimeUnit.SECONDS))
            fun damaged(n: Long) = ScreenTalk.Picture(n, 1, whole.rect, listOf(byteArrayOf(1, 2, 3)), whole.data)
            for (n in 2L..5L) {
                d.take(damaged(n))
                assertEquals("lost", lost.poll(5, TimeUnit.SECONDS))
            }
            d.take(damaged(6))
            assertEquals("it gives up in the end", "broken", lost.poll(5, TimeUnit.SECONDS))
            // And a good one still works.
            d.take(ScreenTalk.Picture(7, 1, whole.rect, whole.parameters, whole.data))
            assertNotNull(shown.poll(10, TimeUnit.SECONDS))
        } finally {
            d.release()
        }
    }

    /**
     * With a finger set up on the emulator, and touching again and again meanwhile:
     * `adb emu finger touch 1`. Asked for with `finger`, for no test can set one up by itself.
     */
    @Test
    fun aRealFingerOpensTheChipsKey() {
        org.junit.Assume.assumeTrue(argument("finger") != null)
        val key = ChipKey(InstrumentationRegistry.getInstrumentation().targetContext)
        val other = P256.generate()
        runBlocking {
            val made = key.make()
            val secret = key.agree(made.blob, P256.x963(other.public as ECPublicKey), "See Mock Mac's screen")
            assertArrayEquals(P256.agree(other.private, made.publicKey), secret)
            // Not without the finger: the chip itself refuses.
            Thread.sleep(6_000)
            val store = java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            val refused = runCatching {
                javax.crypto.KeyAgreement.getInstance("ECDH", "AndroidKeyStore").run {
                    init(store.getKey(String(made.blob), null))
                    doPhase(other.public, true)
                    generateSecret()
                }
            }.exceptionOrNull()
            assertNotNull("it opened without a finger", refused)
            key.forget(made.blob)
            assertTrue(runCatching { key.agree(made.blob, P256.x963(other.public as ECPublicKey), "x") }.exceptionOrNull() is FaceProblem.Changed)
        }
    }

    /** Without a finger set up, which is how a test phone comes: it says what to do. */
    @Test
    fun aPhoneWithoutAFingerIsToldToSetOneUp() {
        org.junit.Assume.assumeTrue(argument("finger") == null)
        val key = ChipKey(InstrumentationRegistry.getInstrumentation().targetContext)
        assertTrue(key.isPossible)
        val problem = runCatching { runBlocking { key.make() } }.exceptionOrNull()
        assertTrue("$problem", (problem as FaceProblem.Said).text.run { contains("Settings first") || contains("safe enough") })
    }
}
