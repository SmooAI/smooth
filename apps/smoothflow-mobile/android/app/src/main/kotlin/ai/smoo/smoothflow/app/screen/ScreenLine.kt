package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.flow.MacSocket
import ai.smoo.smoothflow.app.flow.str
import ai.smoo.smoothflow.app.guard.FaceKey
import ai.smoo.smoothflow.app.guard.GuardProblem
import ai.smoo.smoothflow.app.guard.P256
import ai.smoo.smoothflow.app.guard.shownName
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.interfaces.ECPublicKey
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString

/** What this phone keeps for a Mac that allowed it. */
@Serializable
data class KnownMac(
    /** The Mac's signing key, in base64 as it came. */
    val mac: String,
    /** What finds this phone's own key in the chip. */
    val blob: String,
    val key: String,
    /** The Mac was still asking when this was kept. The same key has to come back for its yes to count. */
    val isAsked: Boolean = false,
)

/** Somebody else answered than the Mac that was asking. */
class OtherMac : Exception()

/** The socket for the screen: first the handshake, then sealed messages in order. */
class ScreenLine(url: String, sockets: WebSocket.Factory) {
    private val arriving = Channel<ByteArray>(Channel.UNLIMITED)

    /** Guards the channel: the counters have to agree with the order on the wire. */
    private val lock = Any()
    private var channel: ScreenLink.Channel? = null

    private val socket = sockets.newWebSocket(
        Request.Builder().url(url).build(),
        object : WebSocketListener() {
            override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
                if (bytes.size > MacSocket.MAX_MESSAGE_CHARS) webSocket.cancel() else arriving.trySend(bytes.toByteArray())
            }

            /** The daemon's own words, before the Guard has the line. */
            override fun onMessage(webSocket: WebSocket, text: String) {
                val why = runCatching { (Json.parseToJsonElement(text) as JsonObject).str("error") }.getOrNull()
                arriving.close(GuardProblem(why ?: UPDATE))
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(1000, null)
                arriving.close()
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                arriving.close()
            }
        },
    )

    fun hangUp() {
        socket.cancel()
        arriving.close()
    }

    /** null once the Mac hung up. */
    private suspend fun receive(): ByteArray? = arriving.receiveCatching().run {
        exceptionOrNull()?.let { throw it }
        getOrNull()
    }

    class Met(val channel: ScreenLink.Channel, val digits: String, val known: KnownMac)

    /** [own]: this phone's key for that Mac, a new one for a Mac it doesn't know. */
    suspend fun meet(phone: String, name: String, known: KnownMac?, own: FaceKey.Made, face: FaceKey): Met = try {
        withContext(Dispatchers.Default) {
            val once = P256.generate()
            val reveal = ScreenLink.Reveal(phone, shownName(name, "Android phone"), FlowE2E.b64(own.publicKey), FlowE2E.b64(P256.x963(once.public as ECPublicKey)))
            val commit = reveal.commit
            tell(Json.encodeToString(commit))
            val offer = LENIENT.decodeFromString<ScreenLink.Offer>(String(receive() ?: throw IOException()))
            if (known?.isAsked == true && known.mac != offer.mac) throw OtherMac()
            offer.check(commit, known?.mac)
            val theirs = ScreenLink.bytes(offer.once)
            val secret = face.agree(own.blob, theirs, "See ${shownName(offer.name, "your Mac")}'s screen")
            tell(Json.encodeToString(reveal))
            val transcript = ScreenLink.transcript(commit, offer)
            Met(ScreenLink.channel(secret, P256.agree(once.private, theirs), transcript), ScreenLink.digits(transcript), KnownMac(offer.mac, FlowE2E.b64(own.blob), FlowE2E.b64(own.publicKey)))
        }
    } catch (_: GeneralSecurityException) {
        throw GuardProblem("The Mac's answer couldn't be trusted.")
    } catch (_: IllegalArgumentException) {
        throw GuardProblem(UPDATE)
    }

    private fun tell(text: String) {
        socket.send(text.toByteArray().toByteString())
    }

    fun seal(with: ScreenLink.Channel) = synchronized(lock) { channel = with }

    /** In the order of the calls; that the line is gone shows in [hear]. */
    fun say(m: ScreenTalk.FromPhone) {
        synchronized(lock) { channel?.let { socket.send(it.seal(ScreenTalk.bytes(m)).toByteString()) } }
    }

    /** null once the Mac hung up. */
    suspend fun hear(): ScreenTalk.FromMac? = withContext(Dispatchers.Default) {
        receive()?.let { sealed -> ScreenTalk.message(synchronized(lock) { checkNotNull(channel).open(sealed) }) }
    }

    private companion object {
        const val UPDATE = "Update SmoothFlow here and on the Mac."
        val LENIENT = Json { ignoreUnknownKeys = true }
    }
}
