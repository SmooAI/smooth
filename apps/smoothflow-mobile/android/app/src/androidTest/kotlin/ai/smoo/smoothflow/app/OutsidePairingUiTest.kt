package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowConnection
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** `smoothflow://pair?…` from a web page, another app or the camera app: asked about first. */
class OutsidePairingUiTest : MockTest() {
    @Before
    fun connected() = until("the mock") { graph.store.value.connection == FlowConnection.Connected }

    private fun open(link: String) {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)).setPackage(context.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    private fun says(tag: String, text: String) = has(hasTestTag(tag) and hasText(text))

    private fun nothingHappened() {
        assertNull(graph.settings.value.tailnetMac)
        assertFalse(graph.client.pairing.value.isPairing)
        assertNull(graph.client.pairing.value.message)
        assertEquals(FlowConnection.Connected, graph.store.value.connection)
        assertTrue(runBlocking { graph.pairings.load() }.isEmpty())
    }

    @Test
    fun aLinkFromOutsideAsksAndCancelKeepsTheMac() {
        open(pairingLink().replace(Regex("&l=[^&]*"), "&l=studio") + "&u=https%3A%2F%2Fstudio.tail0.example.test")
        waitForTag("outside.connect")
        assertTrue(says("outside.title", "Connect to studio?"))
        assertTrue(says("outside.host", "studio.tail0.example.test"))
        Thread.sleep(1_000)
        snap("pair-outside")
        nothingHappened()
        scenario.recreate()
        waitForTag("outside.connect")
        nothingHappened()
        tap("outside.cancel")
        gone("outside.connect")
        nothingHappened()
        scenario.recreate()
        waitForTag("sessions.list")
        Thread.sleep(500)
        assertFalse("asked again", has("outside.connect"))
        nothingHappened()
    }

    @Test
    fun connectPairsOnce() {
        open(pairingLink())
        tap("outside.connect")
        waitForText("Paired with", 20_000)
        until("an encrypted session") { graph.client.pairing.value.encrypted }
        assertFalse(has("outside.connect"))
        // A code sent twice would be refused.
        scenario.recreate()
        waitForText("Paired with")
        Thread.sleep(1_000)
        assertFalse(has("outside.connect"))
        assertTrue(graph.client.pairing.value.encrypted)
        assertEquals(1, runBlocking { graph.pairings.load() }.size)
    }
}
