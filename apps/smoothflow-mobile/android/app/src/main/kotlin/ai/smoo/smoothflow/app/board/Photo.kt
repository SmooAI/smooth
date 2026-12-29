package ai.smoo.smoothflow.app.board

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.media.ExifInterface
import android.os.Build
import java.io.File
import java.util.Locale
import kotlin.math.max
import kotlin.math.roundToInt

/** Agents read PNG, JPEG, GIF and WebP, while a phone may take HEIC or AVIF. */
object Photo {
    /** No model sees more than this. */
    const val LONGEST = 3000
    const val LARGEST = 5L * 1024 * 1024
    private const val SMALL = 200

    private val kinds = setOf("jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "bmp", "tif", "tiff", "dng")

    /** What [type] the file is now, and a small picture of it to show. */
    class Ready(val type: String, val small: Bitmap)

    /** The name without what kind of picture it was: the seconds in "Photo-07.59.12" are no kind. */
    fun stem(name: String): String {
        val dot = name.lastIndexOf('.')
        return if (dot > 0 && name.substring(dot + 1).lowercase(Locale.ROOT) in kinds) name.take(dot) else name
    }

    /** Makes the picture in [file] one that agents can read, in place. Null when this phone can't read it itself. */
    fun forAgents(file: File): Ready? = try {
        val info = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.path, info)
        // A photo also says where it was taken, which writing it again leaves out.
        val known = mapOf("image/png" to "png", "image/gif" to "gif", "image/webp" to "webp")[info.outMimeType]
        if (known != null && file.length() <= LARGEST && max(info.outWidth, info.outHeight) <= LONGEST) {
            Ready(known, decode(file, SMALL))
        } else {
            val whole = decode(file, LONGEST)
            file.outputStream().use { check(whole.compress(Bitmap.CompressFormat.JPEG, 85, it)) }
            Ready("jpg", scaled(whole, SMALL))
        }
    } catch (_: Exception) {
        null
    } catch (_: OutOfMemoryError) {
        null
    }

    /** The right way up, without what was see-through, and no side longer than [longest]. */
    private fun decode(file: File, longest: Int): Bitmap {
        val read = if (Build.VERSION.SDK_INT >= 28) {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                val part = longest.toDouble() / max(info.size.width, info.size.height)
                if (part < 1) decoder.setTargetSize(max(1, (info.size.width * part).roundToInt()), max(1, (info.size.height * part).roundToInt()))
            }
        } else {
            decodeBefore28(file, longest)
        }
        if (!read.hasAlpha()) return read
        return Bitmap.createBitmap(read.width, read.height, Bitmap.Config.ARGB_8888).also {
            it.eraseColor(Color.WHITE)
            Canvas(it).drawBitmap(read, 0f, 0f, null)
        }
    }

    private fun decodeBefore28(file: File, longest: Int): Bitmap {
        val size = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.path, size)
        var part = 1
        while (max(size.outWidth, size.outHeight) / (part * 2) >= longest) part *= 2
        val read = scaled(checkNotNull(BitmapFactory.decodeFile(file.path, BitmapFactory.Options().apply { inSampleSize = part })), longest)
        val turn = when (runCatching { ExifInterface(file.path).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL) }.getOrNull()) {
            ExifInterface.ORIENTATION_ROTATE_90 -> 90f
            ExifInterface.ORIENTATION_ROTATE_180 -> 180f
            ExifInterface.ORIENTATION_ROTATE_270 -> 270f
            else -> return read
        }
        return Bitmap.createBitmap(read, 0, 0, read.width, read.height, Matrix().apply { postRotate(turn) }, true)
    }

    private fun scaled(whole: Bitmap, longest: Int): Bitmap {
        val part = longest.toDouble() / max(whole.width, whole.height)
        return if (part >= 1) whole else Bitmap.createScaledBitmap(whole, max(1, (whole.width * part).roundToInt()), max(1, (whole.height * part).roundToInt()), true)
    }
}
