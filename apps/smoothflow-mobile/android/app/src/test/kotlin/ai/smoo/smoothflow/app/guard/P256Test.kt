package ai.smoo.smoothflow.app.guard

import java.security.GeneralSecurityException
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class P256Test {
    private val key = GuardVectors.approval.bytes("mac")

    @Test
    fun `a key keeps its form there and back`() {
        assertArrayEquals(key, P256.x963(P256.publicKey(key)))
        // Many, for coordinates that begin with zeros.
        repeat(300) { P256.generate().x963.let { k -> assertArrayEquals(k, P256.x963(P256.publicKey(k))) } }
    }

    @Test
    fun `what is no point on the curve is refused`() {
        val moved = key.copyOf().also { it[64] = (it[64] + 1).toByte() }
        val compressed = byteArrayOf(2) + key.copyOfRange(1, 33)
        val beyond = byteArrayOf(4) + ByteArray(64) { 0xFF.toByte() }
        for (bad in listOf(moved, compressed, beyond, byteArrayOf(4) + ByteArray(64), ByteArray(65), ByteArray(0), key.copyOf(64), key + 0)) {
            assertThrows(GeneralSecurityException::class.java) { P256.publicKey(bad) }
            assertThrows(GeneralSecurityException::class.java) { P256.agree(P256.generate().private, bad) }
            assertFalse(P256.isSigned(ByteArray(1), ByteArray(64) { 1 }, bad))
        }
    }

    @Test
    fun `both ends agree on the same`() {
        val (a, b) = P256.generate() to P256.generate()
        assertArrayEquals(P256.agree(a.private, b.x963), P256.agree(b.private, a.x963))
    }

    @Test
    fun `only the signer's words are signed`() {
        val signer = P256.generate()
        val words = "hello".toByteArray()
        val signature = signer.sign(words)
        assertTrue(P256.isSigned(words, signature, signer.x963))
        assertFalse(P256.isSigned("hallo".toByteArray(), signature, signer.x963))
        assertFalse(P256.isSigned(words, signature, P256.generate().x963))
        for (bad in listOf(ByteArray(64), ByteArray(0), signature.copyOf(63), signature + 0, ByteArray(64) { 0xFF.toByte() }, signature.copyOf().also { it[5] = (it[5] + 1).toByte() })) {
            assertFalse(P256.isSigned(words, bad, signer.x963))
        }
    }

    @Test
    fun `lists of different parts never read the same`() {
        assertFalse(lengthed(listOf("ab".toByteArray(), "c".toByteArray())).contentEquals(lengthed(listOf("a".toByteArray(), "bc".toByteArray()))))
        assertArrayEquals(byteArrayOf(0, 0, 0, 1, 7, 0, 0, 0, 0), lengthed(listOf(byteArrayOf(7), ByteArray(0))))
        assertArrayEquals(byteArrayOf(1, 2, 3, 4), big(0x01020304))
    }

    @Test
    fun `a shown name can't play tricks`() {
        val names = GuardVectors.approval["names"] as kotlinx.serialization.json.JsonArray
        names.forEach { pair ->
            val (from, to) = (pair as kotlinx.serialization.json.JsonArray).map { (it as kotlinx.serialization.json.JsonPrimitive).content }
            assertEquals(to, shownName(from, "none"))
        }
    }
}
