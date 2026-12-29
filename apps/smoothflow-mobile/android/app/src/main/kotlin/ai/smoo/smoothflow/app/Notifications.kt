package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowBucket
import ai.smoo.smoothflow.app.flow.FlowClientRules
import ai.smoo.smoothflow.app.flow.FlowStoreState
import ai.smoo.smoothflow.app.store.FlowSettingsRepository
import android.annotation.SuppressLint
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class NotificationStatus(val isAllowed: Boolean = false, val hasChecked: Boolean = false, val testSent: Boolean = false)

/** One thing to tell the person while they aren't looking. */
data class Alert(val session: String, val title: String, val text: String) {
    companion object {
        /** The sessions that need the person now and didn't before. */
        fun between(before: FlowStoreState, now: FlowStoreState): List<Alert> = now.sessions.values
            .filter { it.bucket == FlowBucket.NEEDS_YOU && before.sessions[it.id]?.let { was -> was.bucket != FlowBucket.NEEDS_YOU } == true }
            .map { s -> Alert(s.id, "${FlowClientRules.tabTitle(s, now.home)} needs you", s.attention?.detail ?: "Open it to answer.") }
    }
}

/**
 * Alerts made on the phone itself, for as long as Android keeps the app and its connection alive
 * in the background. Nothing is pushed: that would need a server between the Mac and the phone.
 */
class Notifications(private val context: Context, private val settings: FlowSettingsRepository, private val scope: CoroutineScope) {
    private val manager = NotificationManagerCompat.from(context)
    private val _status = MutableStateFlow(NotificationStatus())
    val status: StateFlow<NotificationStatus> = _status.asStateFlow()

    init {
        val channel = NotificationChannel(CHANNEL, "An agent needs you", NotificationManager.IMPORTANCE_HIGH)
        channel.description = "When an agent pauses or asks a question."
        manager.createNotificationChannel(channel)
    }

    fun refresh() = _status.update { it.copy(isAllowed = manager.areNotificationsEnabled(), hasChecked = true) }

    fun asked() {
        scope.launch { settings.update { it.copy(askedForNotifications = true) } }
        refresh()
    }

    /** Where Android lets the person turn them on after a no. */
    fun settingsIntent(): Intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)

    fun sendSample() {
        post("sample", "Faster login · bob asks", "Redis or memory?", Uri.parse("smoothflow://home"))
        _status.update { it.copy(testSent = true) }
    }

    fun post(alert: Alert) = post(alert.session, alert.title, alert.text, Uri.parse("smoothflow://session/${Uri.encode(alert.session)}"))

    fun clear() = manager.cancelAll()

    @SuppressLint("MissingPermission") // Asked for in areNotificationsEnabled.
    private fun post(tag: String, title: String, text: String, opens: Uri) {
        if (!manager.areNotificationsEnabled()) return
        val open = Intent(Intent.ACTION_VIEW, opens, context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        manager.notify(
            tag, 1,
            NotificationCompat.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.notification)
                .setColor(context.getColor(R.color.flow_coral))
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(NotificationCompat.BigTextStyle().bigText(text))
                // What an agent asks can hold a command or a path.
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                .setPriority(NotificationCompat.PRIORITY_HIGH)
                .setAutoCancel(true)
                .setContentIntent(PendingIntent.getActivity(context, tag.hashCode(), open, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE))
                .build(),
        )
    }

    private companion object {
        const val CHANNEL = "needs_you"
    }
}
