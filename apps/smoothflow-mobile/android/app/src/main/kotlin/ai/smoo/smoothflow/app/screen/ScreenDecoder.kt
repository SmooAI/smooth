package ai.smoo.smoothflow.app.screen

import android.graphics.SurfaceTexture
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.view.Surface
import java.util.concurrent.ConcurrentHashMap

/**
 * HEVC from the Mac to a [texture] that a [ScreenCanvas] draws. A picture's number travels as its
 * time, so that whoever draws knows which part of the screen the texture holds just now.
 */
class ScreenDecoder(
    private val onShown: (MacScreen.Shown) -> Unit,
    /** It needs a whole picture to go on. */
    private val onLost: () -> Unit,
    /** It failed again and again: this phone can't. */
    private val onBroken: () -> Unit,
) : PictureTaker {
    /** Belongs to no drawing yet: pictures can be here before the view is. */
    val texture = SurfaceTexture(false)
    private val surface = Surface(texture)
    private val thread = HandlerThread("mac-screen").apply { start() }
    private val handler = Handler(thread.looper)

    /** What is on its way through the decoder, or on the texture. */
    private val shown = ConcurrentHashMap<Long, MacScreen.Shown>()

    // Used on [thread] only.
    private var codec: MediaCodec? = null
    private var parameters: List<ByteArray> = emptyList()
    private val free = ArrayDeque<Int>()
    private val waiting = ArrayDeque<ScreenTalk.Picture>()
    private var failures = 0

    /** What the texture holds, by the time it says; null for none of ours. */
    fun at(textureTime: Long): MacScreen.Shown? = shown[textureTime / 1000]

    override fun take(p: ScreenTalk.Picture) {
        handler.post {
            if (p.isWhole && (codec == null || !same(p.parameters, parameters))) open(p.parameters)
            if (codec == null) {
                // Behind one that was lost: the whole one is on its way.
                if (p.isWhole) lose()
                return@post
            }
            waiting += p
            feed()
        }
    }

    override fun release() {
        handler.post {
            drop()
            surface.release()
            texture.release()
            thread.quitSafely()
        }
    }

    private fun same(a: List<ByteArray>, b: List<ByteArray>) = a.size == b.size && a.indices.all { a[it].contentEquals(b[it]) }

    private fun drop() {
        val old = codec
        codec = null
        parameters = emptyList()
        free.clear()
        waiting.clear()
        old?.let {
            runCatching { it.stop() }
            it.release()
        }
    }

    private fun lose() {
        drop()
        // Asked for without end it would only warm both ends.
        if (++failures >= TRIES) onBroken() else onLost()
    }

    private fun open(sets: List<ByteArray>) {
        drop()
        val (width, height) = Hevc.size(sets) ?: return
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_HEVC, width, height).apply {
            setByteBuffer("csd-0", java.nio.ByteBuffer.wrap(Hevc.withStarts(Hevc.inOrder(sets))))
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, maxOf(width * height * 3 / 4, 1 shl 20))
        }
        var made: MediaCodec? = null
        try {
            // Asked before the rest is set: a decoder that lacks one of the wishes is still fine.
            val name = MediaCodecList(MediaCodecList.REGULAR_CODECS).findDecoderForFormat(format)
            made = if (name != null) MediaCodec.createByCodecName(name) else MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_HEVC)
            format.setInteger(MediaFormat.KEY_PRIORITY, 0)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R &&
                made.codecInfo.getCapabilitiesForType(MediaFormat.MIMETYPE_VIDEO_HEVC).isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
            ) {
                format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            }
            made.setCallback(Callback(), handler)
            made.configure(format, surface, null, 0)
            // Before it starts: its first word may come at once.
            codec = made
            parameters = sets
            made.start()
        } catch (e: Exception) {
            Log.w(TAG, "no decoder for $width x $height", e)
            if (codec == null) made?.release()
            drop()
        }
    }

    private fun feed() {
        val c = codec ?: return
        while (waiting.isNotEmpty() && free.isNotEmpty()) {
            val p = waiting.removeFirst()
            val data = Hevc.withStarts(p.data) ?: return lose()
            val index = free.removeFirst()
            try {
                val room = checkNotNull(c.getInputBuffer(index))
                if (room.capacity() < data.size) return lose()
                room.clear()
                room.put(data)
                shown[p.number] = MacScreen.Shown(p.number, p.display, p.rect)
                c.queueInputBuffer(index, 0, data.size, p.number, if (p.isWhole) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0)
            } catch (e: IllegalStateException) {
                Log.w(TAG, "the decoder took nothing", e)
                return lose()
            }
        }
    }

    private inner class Callback : MediaCodec.Callback() {
        override fun onInputBufferAvailable(c: MediaCodec, index: Int) {
            if (c !== codec) return
            free += index
            feed()
        }

        override fun onOutputBufferAvailable(c: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
            if (c !== codec) return
            try {
                c.releaseOutputBuffer(index, info.size > 0)
            } catch (e: IllegalStateException) {
                Log.w(TAG, "a picture was lost", e)
                return lose()
            }
            val s = shown[info.presentationTimeUs] ?: return
            failures = 0
            // Older ones may still be on the texture for a moment.
            shown.keys.removeAll { it < s.number - KEPT }
            onShown(s)
        }

        override fun onError(c: MediaCodec, e: MediaCodec.CodecException) {
            if (c !== codec) return
            Log.w(TAG, "the decoder failed", e)
            lose()
        }

        override fun onOutputFormatChanged(c: MediaCodec, format: MediaFormat) = Unit
    }

    private companion object {
        const val TAG = "MacScreen"
        const val TRIES = 5
        const val KEPT = 30
    }
}
