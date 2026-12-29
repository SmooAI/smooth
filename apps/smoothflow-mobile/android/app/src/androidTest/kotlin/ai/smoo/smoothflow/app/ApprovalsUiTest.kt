package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.str
import ai.smoo.smoothflow.app.guard.ChipKey
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Before
import org.junit.Test

/** The mock opens what the phone sealed with its own code (mock/board/vault.mjs). */
class ApprovalsUiTest : MockTest() {
    private lateinit var mac: MockObserver

    @Before
    fun pretend() {
        graph.face = PretendKey
        forget()
        mac = MockObserver(mockUrl)
    }

    @After
    fun letGo() {
        mac.close()
        forget()
        graph.face = ChipKey(InstrumentationRegistry.getInstrumentation().targetContext)
    }

    private fun forget() = runBlocking { withContext(Dispatchers.Main) { graph.approvals.forget() } }

    private fun vault(with: String = ""): JsonObject {
        mac.forget()
        mac.send("""{"channel":"flow","type":"flow.mock.vault"$with}""")
        return checkNotNull(mac.find { it.str("type") == "flow.mock.vault.ok" }) { "the mock doesn't answer" }
    }

    /** Once the sheet has come to rest. */
    private fun still(name: String) {
        Thread.sleep(900)
        snap(name)
    }

    /** As the camera app does after scanning the code. */
    private fun open(link: String) {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)).setPackage(context.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    /** The code on the Mac, then an agent that wants a login: yes, no and later. */
    @Test
    fun aSignInIsApprovedFromThePhone() {
        open(checkNotNull(vault().str("link")))
        waitForTag("approvals.connect")
        still("approvals-connect")
        tap("approvals.connect")
        waitForText("You can approve from here now")
        still("approvals-on")
        tap("approvals.done")
        gone("approvals.done")

        val before = (vault()["log"] as JsonArray).size
        vault(""","agent":"ivy","choices":[{"id":"l1","title":"GitHub","username":"ada@example.test"},{"id":"l2","title":"GitHub, work","username":"ada@work.example.test"}]""")
        waitForText("ivy wants to sign in to github.com")
        still("approvals-question")
        tap("signin.choice.l2")
        tap("signin.yes")
        gone("signin.yes")

        vault(""","agent":"bob"""")
        waitForText("bob wants to sign in to github.com")
        Thread.sleep(600)
        node("signin.title").performTouchInput { swipeDown(startY = 0f, endY = 1600f) }
        waitForTag("signin.later")
        gone("signin.no")
        still("approvals-later")
        tap("signin.later")
        tap("signin.no")
        gone("signin.no")

        // While another sheet is open, it waits for that to close.
        tap("sessions.connection")
        waitForTag("approvals.state")
        still("approvals-card")
        vault(""","agent":"eve"""")
        Thread.sleep(2000)
        assertFalse(has("signin.no"))
        tap("connect.done")
        waitForText("eve wants to sign in to github.com")
        tap("signin.no")
        gone("signin.no")

        assertEquals(listOf("yes l2", "no", "no"), (vault()["log"] as JsonArray).drop(before).map { it.jsonPrimitive.content })
    }
}
