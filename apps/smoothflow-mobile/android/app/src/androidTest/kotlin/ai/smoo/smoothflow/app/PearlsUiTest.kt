package ai.smoo.smoothflow.app

import android.graphics.Bitmap
import android.graphics.Color
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pinch
import androidx.compose.ui.test.swipeLeft
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The pearls in 3D, drawn by the phone's own graphics. */
class PearlsUiTest : MockTest() {
    private val space get() = checkNotNull(graph.space) { "no pearls" }.controller

    private fun named(start: String) = SemanticsMatcher("named $start") { n -> n.config.getOrNull(SemanticsProperties.ContentDescription)?.any { it.startsWith(start) } == true }
    private fun still() = until("the camera to stand") { !space.isMoving }

    private fun open() {
        scrollToTag("home.pearls")
        tap("home.pearls")
        until("the names of the projects") { has(named("smooth, ")) }
        still()
        gone("pearls.cover")
    }

    /** Shown a moment later than asked for: by the graphics thread, then by the screen. */
    private fun picture(name: String): Bitmap {
        still()
        Thread.sleep(700)
        // The test holds the app's own clock.
        compose.waitForIdle()
        snap(name)
        return checkNotNull(InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()).copy(Bitmap.Config.ARGB_8888, false)
    }

    @Test
    fun aPearlIsFoundInTheSpaceAndStarted() {
        open()
        val far = picture("pearls-far")
        // Only a pearl in progress is green there, no name and no button.
        val green = (0 until far.width step 2).sumOf { x -> (far.height / 4 until far.height * 3 / 4 step 2).count { y -> far.getPixel(x, y).let { Color.green(it) > Color.red(it) + 25 } } }
        assertTrue("$green green points: no pearls are drawn", green > 60)

        tap("pearls.search")
        waitForText("Type a pearl title")
        type("pearls.search", "Quieter")
        waitForText("Quieter alerts")
        picture("pearls-search")
        node("pearls.search").performImeAction()
        until("the way to open it") { has(hasContentDescription("Open Quieter alerts")) }
        still()
        until("its name in the picture") { has(named("Quieter alerts, ")) }
        assertFalse("the keyboard is over the card", isKeyboardUp())
        picture("pearls-card")
        val there = space.pose
        tap("pearls.open")
        type("project.composer.field", "go")
        tap("project.composer.send")
        waitForText("Anything it should know? Or just: go")
        tap("nav.back")
        waitForTag("pearls.card")
        assertEquals("the pearls are where they were", there, space.pose)
        picture("pearls-again")
        tap("pearls.done")
        waitForTag("sessions.list")
        until("nothing kept") { graph.space == null }
    }

    @Test
    fun handsMoveThroughTheSpace() {
        open()
        val home = space.pose
        node("pearls.space").performTouchInput { swipeLeft() }
        assertNotEquals(home.yaw, space.pose.yaw)
        assertEquals("one finger only looks", home.position, space.pose.position)
        val before = space.pose
        node("pearls.space").performTouchInput { pinch(center - Offset(60f, 0f), center - Offset(300f, 0f), center + Offset(60f, 0f), center + Offset(300f, 0f)) }
        assertTrue("spread flies on", (space.pose.position - before.position).dot(before.forward) > 5)
        assertNull("no finger was a tap", space.pearl ?: space.project)

        tap("pearls.home")
        still()
        assertEquals(space.home, space.pose)
        compose.onAllNodes(named("smooth, "), useUnmergedTree = true).onFirst().performClick()
        waitForTag("pearls.project")
        picture("pearls-project")
        back()
        gone("pearls.project")

        tap("pearls.list")
        waitForTag("pearls.inview")
        picture("pearls-list")
        back()
        gone("pearls.inview")
        tap("pearls.filter.Live")
        assertFalse(space.showsClosed)
        tap("pearls.home")
        picture("pearls-live")
        back()
        waitForTag("sessions.list")
    }

    /** Light or dark, larger text, another size: the place stays. */
    @Test
    fun thePlaceStaysWhenThePhoneChanges() {
        val isDark = argument("dark") != null
        open()
        space.goToPearl(space.layout.pearls.first { it.isInProgress }.index)
        still()
        val there = space.pose
        try {
            shell("cmd uimode night ${if (isDark) "no" else "yes"}")
            shell("settings put system font_scale 1.3")
            Thread.sleep(1500)
            waitForTag("pearls.card")
            assertEquals(there, space.pose)
            picture("pearls-changed")
            // To the very edges, as before.
            val all = node("pearls.space").fetchSemanticsNode().boundsInWindow
            assertEquals(0f, all.top)
            shell("settings put system font_scale 1.0")
            shell("cmd uimode night ${if (isDark) "yes" else "no"}")
            shell("settings put system accelerometer_rotation 0")
            shell("settings put system user_rotation 1")
            until("a wide window") { space.width > space.height }
            picture("pearls-wide")
        } finally {
            shell("settings put system font_scale 1.0")
            shell("settings put system user_rotation 0")
        }
    }
}
