package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.board.Photo
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.media.ExifInterface
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.io.File
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Pictures become what agents can read. Decoding is Android's own, so this runs on a phone. */
@RunWith(AndroidJUnit4::class)
class PhotoTest {
    private val file = File(ApplicationProvider.getApplicationContext<SmoothFlowApplication>().cacheDir, "photo-test")

    @After
    fun clean() {
        file.delete()
    }

    private fun picture(width: Int, height: Int, format: Bitmap.CompressFormat, color: Int = Color.RED) {
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888).apply { eraseColor(color) }
        file.outputStream().use { bitmap.compress(format, 90, it) }
    }

    private fun sizeNow() = BitmapFactory.decodeFile(file.path).let { it.width to it.height }

    @Test
    fun aScreenshotStaysAsItIs() {
        picture(40, 30, Bitmap.CompressFormat.PNG)
        val before = file.readBytes()
        assertEquals("png", Photo.forAgents(file)?.type)
        assertArrayEquals(before, file.readBytes())
    }

    @Test
    fun aHugeOneIsMadeSmaller() {
        picture(4000, 1000, Bitmap.CompressFormat.PNG)
        val ready = Photo.forAgents(file)
        assertEquals("jpg", ready?.type)
        assertEquals(3000 to 750, sizeNow())
        assertEquals(200, ready?.small?.width)
    }

    @Test
    fun aPhotoIsTurnedUprightAndDoesNotSayWhereItWasTaken() {
        picture(80, 40, Bitmap.CompressFormat.JPEG)
        ExifInterface(file.path).apply {
            setAttribute(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_ROTATE_90.toString())
            setAttribute(ExifInterface.TAG_GPS_LATITUDE, "52/1,30/1,0/1")
            setAttribute(ExifInterface.TAG_GPS_LATITUDE_REF, "N")
            setAttribute(ExifInterface.TAG_GPS_LONGITUDE, "13/1,24/1,0/1")
            setAttribute(ExifInterface.TAG_GPS_LONGITUDE_REF, "E")
            saveAttributes()
        }
        assertTrue(ExifInterface(file.path).getLatLong(FloatArray(2)))
        assertEquals("jpg", Photo.forAgents(file)?.type)
        assertEquals(40 to 80, sizeNow())
        assertTrue("no place in it", !ExifInterface(file.path).getLatLong(FloatArray(2)))
    }

    @Test
    fun whatWasSeeThroughIsWhiteAndNotBlack() {
        picture(3200, 10, Bitmap.CompressFormat.PNG, Color.TRANSPARENT)
        assertNotNull(Photo.forAgents(file))
        assertEquals(Color.WHITE, BitmapFactory.decodeFile(file.path).getPixel(5, 5))
    }

    @Test
    fun whatIsNoPictureIsRefused() {
        file.writeText("no picture")
        assertNull(Photo.forAgents(file))
        file.delete()
        assertNull(Photo.forAgents(file))
    }
}
