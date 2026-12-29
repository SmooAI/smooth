package ai.smoo.smoothflow.app.flow

import ai.smoo.smoothflow.app.guard.shownName
import ai.smoo.smoothflow.app.store.TailnetMac
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * A pairing link that came from outside the app. Any web page or app can open one, and it names the
 * Mac that this phone would talk to from then on, so nothing happens before the person says so. What
 * they scan or paste in the app itself doesn't come here.
 */
class OutsidePairing(private val pair: (PairingLink) -> Unit) {
    private val waiting = MutableStateFlow<PairingLink?>(null)

    /** The link to ask about; the last one that came. */
    val link: StateFlow<PairingLink?> = waiting.asStateFlow()

    fun arrived(link: PairingLink) { waiting.value = link }

    /** Pairs, once: its code is good for one time. False when [link] isn't the one that is asked about any more. */
    fun connect(link: PairingLink): Boolean = waiting.compareAndSet(link, null).also { if (it) pair(link) }

    fun drop() { waiting.value = null }

    companion object {
        private const val LONGEST = 60

        /** What the sender calls the Mac. */
        fun name(link: PairingLink, nameless: String = "a Mac") = shownName(link.label, nameless)

        /** The host that would be dialled, or null when the link has none. Too long a one keeps its end: that part says whose it is. */
        fun host(link: PairingLink): String? {
            val at = link.direct?.let { TailnetMac(link.daemonDevice, it).socket } ?: return null
            val host = at.substringAfter("://").substringBefore('/')
            return if (host.length > LONGEST) "…" + host.takeLast(LONGEST) else host
        }
    }
}
