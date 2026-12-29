package ai.smoo.smoothflow.app.flow

import kotlinx.serialization.json.JsonObject

/**
 * The phone's end-to-end encryption decisions for one connection (SMOODEV-3141),
 * pure over frames so it is unit-testable without a socket. [FlowClient] owns
 * one, feeds it every inbound frame and routes every outbound frame through it;
 * [FlowE2EChannel] does the sealing.
 */
class FlowE2EState(private val phoneLabel: String, private val platform: String = "android") {
    sealed interface Inbound {
        /** A decrypted (or plain, when unpaired) flow frame for the store. */
        data class Apply(val frame: JsonObject) : Inbound

        /** Control frames to send back as-is (the queue released after open). */
        data class SendRaw(val frames: List<JsonObject>) : Inbound

        data class Paired(val pairing: FlowPairing) : Inbound
        data class PairFailed(val message: String) : Inbound

        /** The Mac no longer trusts this pairing — forget it and say so. */
        data class Revoked(val pairing: FlowPairing, val message: String) : Inbound

        /** The Mac insists on encryption and we have no pairing for it. */
        data object Required : Inbound
        data class Dropped(val reason: String) : Inbound
    }

    private var channel: FlowE2EChannel? = null
    var pending: PendingPairing? = null
        private set

    val isOpen: Boolean get() = channel?.isOpen == true
    val pairing: FlowPairing? get() = channel?.pairing

    /** Start (or restart) the channel for [pairing]; returns the `flow.e2e.open` to send raw, or null when unpaired. */
    fun openFor(pairing: FlowPairing?): JsonObject? {
        channel = pairing?.let { FlowE2EChannel(it) }
        return channel?.openFrame()
    }

    fun close() {
        channel = null
    }

    /** Build the pairing request for [link]; the caller sends it raw. */
    fun begin(link: PairingLink): JsonObject {
        val p = PendingPairing.begin(link, phoneLabel, platform)
        pending = p
        return p.requestFrame
    }

    fun cancelPending() {
        pending = null
    }

    /**
     * An outbound flow frame → what goes on the wire. Null: it waits until the session opens, or,
     * with [sealedOnly] and no pairing, it goes nowhere: nothing readable is ever sent to a Mac's
     * own address.
     */
    fun outbound(frame: JsonObject, sealedOnly: Boolean = false): JsonObject? {
        val ch = channel ?: return frame.takeUnless { sealedOnly }
        return ch.seal(frame)
    }

    fun inbound(frame: JsonObject): Inbound {
        pending?.let { p ->
            try {
                p.finish(frame)?.let { done ->
                    pending = null
                    return Inbound.Paired(done)
                }
            } catch (e: FlowE2EException) {
                pending = null
                return Inbound.PairFailed(e.message ?: "pairing failed")
            }
        }
        val ch = channel
        if (ch == null) {
            // Unpaired: plain frames apply — except the Mac telling us it insists on encryption.
            val code = frame.str("code")
            val type = frame.str("type")
            return if (type == "flow.error" && code == "e2e_required") Inbound.Required else Inbound.Apply(frame)
        }
        return when (val r = ch.handle(frame)) {
            is FlowE2EChannel.Inbound.Plain -> Inbound.Apply(r.frame)
            is FlowE2EChannel.Inbound.Data -> Inbound.Apply(r.frame)
            FlowE2EChannel.Inbound.Opened -> Inbound.SendRaw(ch.drainQueued())
            is FlowE2EChannel.Inbound.Refused -> when (r.code) {
                "e2e_revoked", "e2e_not_paired" -> {
                    channel = null
                    Inbound.Revoked(ch.pairing, r.message)
                }
                "e2e_required" -> Inbound.Required
                else -> Inbound.Dropped("${r.code}: ${r.message}")
            }
            is FlowE2EChannel.Inbound.Dropped -> Inbound.Dropped(r.reason)
        }
    }
}
