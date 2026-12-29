package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowDeepLink
import ai.smoo.smoothflow.app.ui.App
import ai.smoo.smoothflow.app.ui.FlowTheme
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge

/** The one activity. `smoothflow://session/<id>` opens that session, `smoothflow://pair?…` pairs with a Mac. */
class MainActivity : ComponentActivity() {
    private val graph get() = (application as SmoothFlowApplication).graph

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // Only a fresh launch follows its link: after a rotation the intent is still there, and
        // following it again would send a one-time pairing code a second time.
        if (savedInstanceState == null) route(intent)
        setContent { FlowTheme { App(graph) } }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        route(intent)
    }

    override fun onStart() {
        super.onStart()
        graph.appeared()
    }

    override fun onStop() {
        graph.disappeared()
        super.onStop()
    }

    private fun route(intent: Intent?) {
        val link = intent?.data?.toString()
        FlowDeepLink.sessionId(link)?.let { graph.pendingSessionId.value = it }
        FlowDeepLink.pairingLink(link)?.let { graph.pendingPairingLink.value = it }
    }
}
