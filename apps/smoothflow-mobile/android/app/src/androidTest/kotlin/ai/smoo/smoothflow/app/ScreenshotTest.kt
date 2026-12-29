package ai.smoo.smoothflow.app

import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.performScrollTo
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
        scrollToTag("home.project.th-login1")
        shot("home-projects")
        tap("home.project.th-login1")
        waitForText("I split it in")
        shot("project-chat")
        for (tab in listOf("tasks", "docs", "changes")) {
            tap("project.tab.$tab")
            shot("project-$tab")
        }
        tap("nav.back")
        scrollToTag("home.folders")
        tap("home.folders")
        shot("home-more")
        scrollToTag("home.folder.smooth")
        tap("home.folder.smooth")
        waitForTag("folder.stands")
        shot("folder")
        scrollToTag("folder.file.login-plan.md", list = "folder.page")
        shot("folder-files")
        tap("folder.file.login-plan.md")
        waitForText("The profile can wait.")
        shot("file-md")
        tap("nav.back")
        scrollToTag("folder.file.login-audit.pdf", list = "folder.page")
        tap("folder.file.login-audit.pdf")
        waitForTag("file.page.0")
        shot("file-pdf")
        tap("nav.back")
        tap("nav.back")
        scrollToTag("home.agent.ivy")
        tap("home.agent.ivy")
        shot("agent-chat")
        tap("agent.tab.task")
        shot("agent-task")
        tap("agent.tab.docs")
        shot("agent-docs")
        tap("nav.back")
        scrollToTag("home.agent.max")
        tap("home.agent.max")
        shot("agent-closed")
        tap("nav.back")
        tap("home.search")
        waitForTag("search.project.th-login1")
        shot("search")
        type("search.field", "login")
        shot("search-found")
        tap("nav.back")
        tap("home.start")
        waitForTag("start.said")
        shot("start")
        tap("start.new")
        node("start.change").performScrollTo()
        tap("start.change")
        waitForTag("start.who.build")
        back() // The keyboard only.
        node("start.who.build").performScrollTo()
        shot("start-who")
        tap("start.cancel")
        gone("start.go")
        scrollToTag("sessions.row.fs-d3e842aa.needs_you")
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
