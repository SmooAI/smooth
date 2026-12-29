package ai.smoo.smoothflow.app

import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.After
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Every screen, light and dark, for a person to look at. Only runs with the instrumentation
 * argument `screenshots=true`; the pictures end up in the app's external folder, `screenshots/`.
 */
@RunWith(AndroidJUnit4::class)
class ScreenshotTest : MockTest() {
    override fun isWanted() = argument("screenshots") == "true"

    private var mode = ""

    /** Lets what moves come to rest first. */
    private fun shot(name: String) {
        compose.waitForIdle()
        Thread.sleep(900)
        snap("$mode-$name")
    }

    @After
    fun backToLight() {
        shell("cmd uimode night no")
    }

    @Test
    fun light() = tour("light", "no")

    @Test
    fun dark() = tour("dark", "yes")

    private fun tour(name: String, night: String) {
        mode = name
        shell("cmd uimode night $night")
        until("connected") { has(hasTestTag("sessions.connection") and hasText("· connected", substring = true)) }
        waitForTag("sessions.row.fs-3041bbbb.limited")
        shot("home")
        tap("sessions.row.fs-d3e842aa.needs_you")
        waitForText("Allow this command?")
        shot("session-chat")
        tap("session.tab.terminal")
        waitForTag("session.terminal.screen")
        shot("session-terminal")
        tap("session.tab.diff")
        waitForTag("diff.summary")
        shot("diff-files")
        tap("diff.file.crates/smooth-pearls/src/store.rs")
        waitForTag("diff.files.back")
        shot("diff-file")
        tap("session.tab.pearl")
        shot("session-pearl")
        tap("nav.back")
        tap("sessions.connection")
        waitForTag("connect.pair")
        shot("connect")
        tap("connect.pair")
        waitForTag("pair.link")
        shot("pair")
    }
}
