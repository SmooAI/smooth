package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.guard.FaceKey
import ai.smoo.smoothflow.app.guard.FaceProblem
import ai.smoo.smoothflow.app.guard.P256
import java.security.KeyPair
import java.security.interfaces.ECPublicKey

/** A pretended chip and a finger that always works: a test has no finger. One for all tests, as a chip is. */
object PretendKey : FaceKey {
    private val keys = HashMap<String, KeyPair>()
    private var made = System.currentTimeMillis()
    override val name = "your fingerprint"
    override val isPossible = true

    override suspend fun make(): FaceKey.Made {
        val pair = P256.generate()
        val blob = "key ${made++}".also { keys[it] = pair }
        return FaceKey.Made(blob.toByteArray(), P256.x963(pair.public as ECPublicKey))
    }

    override suspend fun agree(blob: ByteArray, half: ByteArray, reason: String): ByteArray = P256.agree((keys[String(blob)] ?: throw FaceProblem.Changed()).private, half)
    override suspend fun forget(blob: ByteArray) { keys -= String(blob) }
}
