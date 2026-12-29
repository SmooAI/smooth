package ai.smoo.smoothflow.app.flow

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import java.net.DatagramPacket
import java.net.DatagramSocket
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ProducerScope
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume

/**
 * The addresses of Macs that announce themselves, two ways: DNS-SD on the local network, and a
 * packet the Mac sends to its owner's phones over Tailscale, which has no broadcast and tells an
 * app nothing about the machines on it.
 */
class NearbyAnnouncements(context: Context) {
    private val nsd = context.getSystemService(Context.NSD_SERVICE) as? NsdManager

    fun heard(): Flow<String> = channelFlow {
        launch(Dispatchers.IO) { packets() }
        services()
    }

    private suspend fun ProducerScope<String>.packets() {
        // Fails when another copy of the app holds the port; the local network is still there then.
        val socket = runCatching { DatagramSocket(PORT) }.getOrNull() ?: return
        // `receive` doesn't notice a cancelled coroutine, but a closed socket ends it.
        invokeOnClose { socket.close() }
        val packet = DatagramPacket(ByteArray(2048), 2048)
        while (true) {
            packet.length = 2048
            if (runCatching { socket.receive(packet) }.isFailure) return
            MacFinder.addressIn(String(packet.data, 0, packet.length))?.let { trySend(it) }
        }
    }

    private suspend fun ProducerScope<String>.services() {
        val manager = nsd ?: return awaitClose()
        val found = Channel<NsdServiceInfo>(Channel.UNLIMITED)
        val listener = object : NsdManager.DiscoveryListener {
            override fun onServiceFound(service: NsdServiceInfo) { found.trySend(service) }
            override fun onServiceLost(service: NsdServiceInfo) = Unit
            override fun onDiscoveryStarted(serviceType: String) = Unit
            override fun onDiscoveryStopped(serviceType: String) = Unit
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) = Unit
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) = Unit
        }
        val began = runCatching { manager.discoverServices("_smoothflow._tcp", NsdManager.PROTOCOL_DNS_SD, listener) }.isSuccess
        // One at a time: older Androids refuse a second while the first is under way.
        launch { for (service in found) manager.addressOf(service)?.let { send(it) } }
        try {
            awaitClose()
        } finally {
            if (began) runCatching { manager.stopServiceDiscovery(listener) }
        }
    }

    /** The Mac's address stands in the `u` field of what it announces. */
    private suspend fun NsdManager.addressOf(service: NsdServiceInfo): String? = suspendCancellableCoroutine { waiting ->
        val listener = object : NsdManager.ResolveListener {
            override fun onServiceResolved(info: NsdServiceInfo) { if (waiting.isActive) waiting.resume(info.attributes["u"]?.let { String(it) }) }
            override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) { if (waiting.isActive) waiting.resume(null) }
        }
        @Suppress("DEPRECATION") // What replaces it needs Android 14.
        if (runCatching { resolveService(service, listener) }.isFailure && waiting.isActive) waiting.resume(null)
    }

    private companion object {
        const val PORT = 8449
    }
}
