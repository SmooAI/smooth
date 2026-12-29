package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.flow.FlowClient
import ai.smoo.smoothflow.app.flow.FlowDecision
import ai.smoo.smoothflow.app.flow.FlowSession
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp

/** "Allow this command?": Allow and Deny answer the agent right away. */
@Composable
fun ApprovalCard(session: FlowSession, client: FlowClient, compact: Boolean = false) {
    val attention = session.attention?.takeIf { it.isPermission } ?: return
    val haptics = LocalHapticFeedback.current
    fun answer(decision: FlowDecision) {
        haptics.answered()
        client.approve(session, decision)
    }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (!compact) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                StateIndicator(Indicator.ASK)
                Text("Allow this command?", style = Type.title, color = Flow.ink)
            }
        }
        val shape = RoundedCornerShape(8.dp)
        Text(
            attention.detail ?: "permission request",
            Modifier.fillMaxWidth().clip(shape).background(Flow.fieldGround).border(1.dp, Flow.border, shape).padding(10.dp),
            style = Type.monoBody,
            color = Flow.ink,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PrimaryButton("Allow", { answer(FlowDecision.ALLOW) }, Modifier.weight(1f).testTag("approval.allow"))
            SecondaryButton("Deny", { answer(FlowDecision.DENY) }, Modifier.weight(1f).testTag("approval.deny"))
        }
    }
}
