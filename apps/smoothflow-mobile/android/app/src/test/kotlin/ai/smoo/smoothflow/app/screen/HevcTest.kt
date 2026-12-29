package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.RepoFile
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class HevcTest {
    /** A whole picture from the Guard's encoder, as it travels. */
    private val whole = ScreenTalk.message(RepoFile.at("apps/smoothflow-mobile/mock/board/screen.bin").readBytes()) as ScreenTalk.Picture

    @Test
    fun `the size is read from the Guard's own parameters`() = assertEquals(1920 to 1080, Hevc.size(whole.parameters)?.let { it.first to if (it.second == 1088) 1080 else it.second })

    @Test
    fun `parameters that are none have no size`() {
        assertNull(Hevc.size(emptyList()))
        assertNull(Hevc.size(listOf(byteArrayOf(1, 2, 3))))
        val sps = whole.parameters.first { it[0].toInt() shr 1 and 0x3F == 33 }
        for (n in 0..12) assertNull(Hevc.size(listOf(sps.copyOf(n))))
        assertNull(Hevc.size(listOf(byteArrayOf(0x42, 1) + ByteArray(40))))
    }

    @Test
    fun `the Guard's pictures are said to come in order`() {
        val before = whole.parameters.single { it[0].toInt() shr 1 and 0x3F == 33 }
        // Keeps 4, 2 of them out of order, no limit of time: 00101 011 1. Then 00101 1 1, and the rest moves up.
        val want = "420101016000000300b00000030000030078a003c0801107cb8817b9165440"
        val got = Hevc.inOrder(whole.parameters)
        val after = got.single { it[0].toInt() shr 1 and 0x3F == 33 }
        assertEquals(want, after.joinToString("") { "%02x".format(it) })
        assertEquals(before.size, after.size)
        assertEquals(Hevc.size(whole.parameters), Hevc.size(got))
        assertArrayEquals("once is enough", after, Hevc.inOrder(got).single { it[0].toInt() shr 1 and 0x3F == 33 })
        assertArrayEquals("the others stay", whole.parameters[0], got[0])
        assertArrayEquals("what can't be read, too", byteArrayOf(0x42, 1, 9), Hevc.inOrder(listOf(byteArrayOf(0x42, 1, 9))).single())
    }

    @Test
    fun `lengths become start codes`() {
        assertArrayEquals(byteArrayOf(0, 0, 0, 1, 7, 8, 0, 0, 0, 1, 9), Hevc.withStarts(byteArrayOf(0, 0, 0, 2, 7, 8, 0, 0, 0, 1, 9)))
        assertArrayEquals(byteArrayOf(0, 0, 0, 1, 7, 0, 0, 0, 1, 8), Hevc.withStarts(listOf(byteArrayOf(7), byteArrayOf(8))))
        assertEquals(whole.data.size, Hevc.withStarts(whole.data)?.size)
        for (bad in listOf(byteArrayOf(), byteArrayOf(0, 0, 1), byteArrayOf(0, 0, 0, 0), byteArrayOf(0, 0, 0, 3, 1), byteArrayOf(-1, 0, 0, 0, 1), byteArrayOf(0, 0, 0, 1, 1, 0))) assertNull(Hevc.withStarts(bad))
    }
}
