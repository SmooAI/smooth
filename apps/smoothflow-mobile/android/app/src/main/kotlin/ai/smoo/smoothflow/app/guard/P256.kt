package ai.smoo.smoothflow.app.guard

import com.google.crypto.tink.subtle.EllipticCurves
import java.math.BigInteger
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECFieldFp
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import javax.crypto.KeyAgreement

/** What went wrong with the Mac's Guard, in words for the person. */
class GuardProblem(val text: String, /** Another one than was allowed before. */ val isOtherMac: Boolean = false) : Exception(text)

/**
 * The curve that SmoothFlow Guard on the Mac speaks. An iPhone's security chip knows no other, and
 * Android's Keystore has it too. Keys travel in the x963 form: 4, then x and y with 32 bytes each.
 */
object P256 {
    private const val SIZE = 32
    private val curve = EllipticCurves.getNistP256Params()

    fun generate(): KeyPair = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()

    fun x963(key: ECPublicKey): ByteArray = byteArrayOf(4) + fixed(key.w.affineX) + fixed(key.w.affineY)

    /** @throws GeneralSecurityException for anything that isn't a point on the curve. */
    fun publicKey(x963: ByteArray): ECPublicKey {
        if (x963.size != 1 + 2 * SIZE || x963[0] != 4.toByte()) throw GeneralSecurityException("not a P-256 key")
        val point = ECPoint(BigInteger(1, x963.copyOfRange(1, 1 + SIZE)), BigInteger(1, x963.copyOfRange(1 + SIZE, x963.size)))
        val spec = ECPublicKeySpec(point, curve)
        // Not every provider looks: another point would give the private key away bit by bit.
        if (!isOnCurve(point)) throw GeneralSecurityException("not a P-256 key")
        return KeyFactory.getInstance("EC").generatePublic(spec) as ECPublicKey
    }

    fun agree(own: PrivateKey, other: ByteArray): ByteArray = KeyAgreement.getInstance("ECDH").run {
        init(own)
        doPhase(publicKey(other), true)
        generateSecret()
    }

    /** [signature]: r and s with 32 bytes each. */
    fun isSigned(data: ByteArray, signature: ByteArray, key: ByteArray): Boolean = try {
        signature.size == 2 * SIZE && Signature.getInstance("SHA256withECDSA").run {
            initVerify(publicKey(key))
            update(data)
            verify(EllipticCurves.ecdsaIeee2Der(signature))
        }
    } catch (_: GeneralSecurityException) {
        false
    }

    private fun isOnCurve(p: ECPoint): Boolean {
        val prime = (curve.curve.field as ECFieldFp).p
        val (x, y) = p.affineX to p.affineY
        return x < prime && y < prime && y.multiply(y).mod(prime) == (x.pow(3) + curve.curve.a.multiply(x) + curve.curve.b).mod(prime)
    }

    private fun fixed(n: BigInteger): ByteArray {
        val bytes = n.toByteArray().dropWhile { it == 0.toByte() }
        return ByteArray(SIZE - bytes.size) + bytes
    }
}

internal fun sha256(data: ByteArray): ByteArray = MessageDigest.getInstance("SHA-256").digest(data)

/** Four bytes, the highest first. */
internal fun big(n: Int): ByteArray = byteArrayOf((n ushr 24).toByte(), (n ushr 16).toByte(), (n ushr 8).toByte(), n.toByte())

/** Each part with its length, so that no two different lists read the same. */
internal fun lengthed(parts: List<ByteArray>): ByteArray = parts.fold(ByteArray(0)) { all, p -> all + big(p.size) + p }

/** A name from elsewhere, fit to be shown. */
fun shownName(name: String, otherwise: String): String {
    val clean = StringBuilder()
    name.codePoints().filter { Character.getType(it) != Character.CONTROL.toInt() && Character.getType(it) != Character.FORMAT.toInt() }.limit(40).forEach(clean::appendCodePoint)
    return clean.trim { Character.isSpaceChar(it) }.toString().ifEmpty { otherwise }
}
