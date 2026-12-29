package ai.smoo.smoothflow.app.guard

import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.flow.obj
import ai.smoo.smoothflow.app.flow.str
import com.google.crypto.tink.subtle.EllipticCurves
import java.math.BigInteger
import java.security.KeyFactory
import java.security.KeyPair
import java.security.PrivateKey
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECPrivateKeySpec
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject

/** What the Mac's own code said and computed (scripts/GuardVectors.swift). */
object GuardVectors {
    private val all = Json.parseToJsonElement(checkNotNull(javaClass.getResource("/guard-vectors.json")).readText()) as JsonObject
    val screen = checkNotNull(all.obj("screen"))
    val talk = checkNotNull(all.obj("talk"))
    val window = checkNotNull(all["window"])
    val approval = checkNotNull(all.obj("approval"))
}

fun JsonObject.text(key: String): String = checkNotNull(str(key)) { key }
fun JsonObject.bytes(key: String): ByteArray = checkNotNull(FlowE2E.unb64(text(key))) { key }
fun JsonObject.privateKey(key: String): PrivateKey = KeyFactory.getInstance("EC").generatePrivate(ECPrivateKeySpec(BigInteger(1, bytes(key)), EllipticCurves.getNistP256Params()))

val KeyPair.x963 get() = P256.x963(public as ECPublicKey)

/** r and s, as the Guard signs. */
fun KeyPair.sign(data: ByteArray): ByteArray = EllipticCurves.ecdsaDer2Ieee(
    Signature.getInstance("SHA256withECDSA").run {
        initSign(private)
        update(data)
        sign()
    },
    64,
)

/** A pretended chip and a finger that always works, or doesn't. */
class PretendKey : FaceKey {
    val keys = HashMap<String, KeyPair>()
    val reasons = ArrayList<String>()
    var problem: FaceProblem? = null
    override val name = "your fingerprint"
    override val isPossible = true

    override suspend fun make(): FaceKey.Made {
        val blob = "key ${keys.size + reasons.size}"
        val pair = P256.generate().also { keys[blob] = it }
        return FaceKey.Made(blob.toByteArray(), pair.x963)
    }

    override suspend fun agree(blob: ByteArray, half: ByteArray, reason: String): ByteArray {
        reasons += reason
        problem?.let { throw it }
        return P256.agree((keys[String(blob)] ?: throw FaceProblem.Changed()).private, half)
    }

    override suspend fun forget(blob: ByteArray) { keys -= String(blob) }
}
