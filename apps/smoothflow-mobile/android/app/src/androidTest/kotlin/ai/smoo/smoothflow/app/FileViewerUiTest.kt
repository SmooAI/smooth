package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.board.FolderBrief
import ai.smoo.smoothflow.app.ui.FileViewer
import ai.smoo.smoothflow.app.ui.ShownFile
import ai.smoo.smoothflow.app.ui.FlowTheme
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.view.accessibility.AccessibilityNodeInfo
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import java.io.ByteArrayOutputStream
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test

/** Every kind of file the Mac hands over, and the way out to another app. Needs no mock. */
class FileViewerUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val phone = InstrumentationRegistry.getInstrumentation()
    private val isDark = InstrumentationRegistry.getArguments().getString("dark") != null

    @Before
    fun light() {
        shell("cmd uimode night ${if (isDark) "yes" else "no"}")
    }

    @Test
    fun aTableHasItsRowsAndCells() {
        open("costs.csv", "Agent,Task,Minutes\nada,\"Faster login, first part\",42\nbob,\"Says \"\"done\"\"\",7\n".toByteArray())
        waitForText("Faster login, first part")
        compose.onNodeWithText("Says \"done\"").assertIsDisplayed()
        compose.onNodeWithText("Minutes").assertIsDisplayed()
        snap("viewer-csv")
    }

    @Test
    fun aPageShowsItsWordsAndRunsNothing() {
        val page = """<html><body style="font-family:sans-serif"><h1>Login report</h1><p id="p">Two of three checks pass.</p>
            <script>document.getElementById("p").textContent = "A script ran";</script></body></html>"""
        open("report.html", page.toByteArray())
        onScreen("Two of three checks pass.")
        assertFalse("its script ran", words().any { it.contains("A script ran") })
        snap("viewer-html")
        assertTrue("the page lies over the bar", barIsSeen())
        val line = android.graphics.Rect().also(nodes().first { it.text?.contains("Two of three") == true }::getBoundsInScreen)
        assertTrue("its words are tiny: ${line.height()}", line.height() > 14 * phone.targetContext.resources.displayMetrics.density)
    }

    @Test
    fun aDrawingShows() {
        val svg = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100"><rect width="100" height="100" fill="#0000ff"/></svg>"""
        open("shape.svg", svg.toByteArray())
        compose.waitUntil("blue", 10_000) { share { Color.blue(it) > 200 && Color.red(it) < 60 && Color.green(it) < 60 } > 0.005 }
        snap("viewer-svg")
    }

    @Test
    fun aPictureFillsTheWidth() {
        open("chart.png", picture())
        compose.waitUntil("the picture", 10_000) { compose.onAllNodes(androidx.compose.ui.test.hasContentDescription("chart.png")).fetchSemanticsNodes().isNotEmpty() }
        compose.waitForIdle()
        val width = compose.onNodeWithContentDescription("chart.png").fetchSemanticsNode().size.width
        assertEquals(phone.targetContext.resources.displayMetrics.widthPixels, width)
        compose.waitUntil("green", 5_000) { share { Color.green(it) > 150 && Color.red(it) < 60 && Color.blue(it) < 60 } > 0.05 }
        snap("viewer-image")
    }

    @Test
    fun aBrokenPictureSaysSo() {
        open("chart.png", "not a picture".toByteArray())
        waitForText("Couldn't open chart.png")
        compose.onNodeWithTag("file.share").assertIsDisplayed()
        snap("viewer-broken")
    }

    /** Through Android's own list of apps, to one with a user id of its own that reads the file. */
    @Test
    fun anotherAppGetsTheFile() {
        open("notes.md", "# Notes\n\nThe profile can wait.".toByteArray())
        waitForText("The profile can wait.")
        compose.onNodeWithTag("file.share").performClick()
        onScreen("notes.md")
        // The list lies in a window of its own and may need to be pulled up.
        val target = found("Share Target") ?: run {
            val size = phone.targetContext.resources.displayMetrics
            shell("input swipe ${size.widthPixels / 2} ${size.heightPixels * 3 / 4} ${size.widthPixels / 2} ${size.heightPixels / 5} 300")
            checkNotNull(found("Share Target")) { "the list of apps has: ${words()}" }
        }
        snap("viewer-share")
        val at = android.graphics.Rect().also(target::getBoundsInScreen)
        shell("input tap ${at.centerX()} ${at.centerY()}")
        onScreen("Given ")
        val given = words().first { it.startsWith("Given ") }
        assertTrue(given, given.contains("notes.md as text/markdown") && given.contains("The profile can wait."))
        shell("input keyevent 4")
    }

    private fun open(name: String, data: ByteArray) {
        val file = runBlocking { ShownFile.keep(phone.targetContext, FolderBrief.File("/Users/you/$name", name, ago = "2m", size = data.size.toLong()), data) }.getOrThrow()
        compose.setContent { FlowTheme { FileViewer(file) {} } }
    }

    private fun picture(): ByteArray {
        val made = Bitmap.createBitmap(400, 300, Bitmap.Config.ARGB_8888)
        Canvas(made).apply {
            drawColor(Color.WHITE)
            drawRect(40f, 60f, 360f, 240f, Paint().apply { color = Color.rgb(0, 180, 0) })
        }
        return ByteArrayOutputStream().also { made.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
    }

    private fun waitForText(text: String) =
        compose.waitUntil("text $text", 10_000) { compose.onAllNodes(androidx.compose.ui.test.hasText(text, substring = true)).fetchSemanticsNodes().isNotEmpty() }

    /** What a screen reader finds, in web pages and other apps too. */
    private fun nodes(): List<AccessibilityNodeInfo> {
        val all = mutableListOf<AccessibilityNodeInfo>()
        fun walk(node: AccessibilityNodeInfo?) {
            node ?: return
            all += node
            for (i in 0 until node.childCount) walk(node.getChild(i))
        }
        walk(phone.uiAutomation.rootInActiveWindow)
        return all
    }

    private fun words() = nodes().mapNotNull { it.text?.toString() }

    private fun onScreen(text: String) {
        val end = System.currentTimeMillis() + 15_000
        while (words().none { it.contains(text) }) {
            check(System.currentTimeMillis() < end) { "no \"$text\" on the screen: ${words()}" }
            Thread.sleep(200)
        }
    }

    private fun found(text: String): AccessibilityNodeInfo? {
        repeat(15) {
            nodes().firstOrNull { it.text?.toString() == text && it.isVisibleToUser }?.let { return it }
            Thread.sleep(200)
        }
        return null
    }

    /** The bar's own colour where nothing is written on it: a page is white, in the dark as well. */
    private fun barIsSeen(): Boolean {
        val at = compose.onNodeWithTag("file.bar").fetchSemanticsNode().boundsInWindow
        val seen = phone.uiAutomation.takeScreenshot().copy(Bitmap.Config.ARGB_8888, false)
        return seen.getPixel((at.left + at.width * 0.7f).toInt(), at.center.y.toInt()) != Color.WHITE
    }

    /** How much of the screen has such a colour, 0 to 1. */
    private fun share(isIt: (Int) -> Boolean): Double {
        val seen = phone.uiAutomation.takeScreenshot()?.copy(Bitmap.Config.ARGB_8888, false) ?: return 0.0
        var hits = 0
        var all = 0
        for (y in 0 until seen.height step 20) for (x in 0 until seen.width step 20) { all++; if (isIt(seen.getPixel(x, y))) hits++ }
        return hits.toDouble() / all
    }

    private fun shell(cmd: String) = android.os.ParcelFileDescriptor.AutoCloseInputStream(phone.uiAutomation.executeShellCommand(cmd)).use { it.readBytes() }

    private fun snap(name: String) {
        compose.waitForIdle()
        Thread.sleep(500)
        val folder = File(phone.targetContext.getExternalFilesDir(null), "screenshots").apply { mkdirs() }
        File(folder, "$name.png").outputStream().use { phone.uiAutomation.takeScreenshot().compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
}
