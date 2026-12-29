package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowDeepLink
import ai.smoo.smoothflow.app.guard.GuardProblem
import ai.smoo.smoothflow.app.guard.PhoneApproval
import ai.smoo.smoothflow.app.ui.App
import ai.smoo.smoothflow.app.ui.FlowTheme
import android.content.Intent
import android.content.res.Configuration
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge

/**
 * The one activity. `smoothflow://session/<id>` opens that session, `smoothflow://pair?…` pairs with a
 * Mac, `smoothflow://approvals?…` lets this phone approve sign-ins there.
 */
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

    /** The app draws itself anew for dark mode or larger text; the bars' own icons have to be told. */
    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        enableEdgeToEdge()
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
        // Not when Android only builds the window anew.
        if (!isChangingConfigurations) graph.disappeared()
        super.onStop()
    }

    private fun route(intent: Intent?) {
        val link = intent?.data?.toString()
        FlowDeepLink.sessionId(link)?.let { graph.pendingSessionId.value = it }
        FlowDeepLink.pairingLink(link)?.let { graph.pendingPairingLink.value = it }
        if (link != null && PhoneApproval.Link.looksLike(link)) {
            try {
                graph.pendingApprovalLink.value = PhoneApproval.Link.parse(link)
            } catch (e: GuardProblem) {
                Toast.makeText(this, e.text, Toast.LENGTH_LONG).show()
            }
        }
    }
}
