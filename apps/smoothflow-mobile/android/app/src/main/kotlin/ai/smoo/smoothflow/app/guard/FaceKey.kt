package ai.smoo.smoothflow.app.guard

import ai.smoo.smoothflow.app.BuildConfig
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.UserNotAuthenticatedException
import androidx.annotation.RequiresApi
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.ProviderException
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.util.UUID
import javax.crypto.KeyAgreement
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

/** A key that needs the person's finger, or face. */
interface FaceKey {
    class Made(/** Finds the key again and is useless anywhere else. */ val blob: ByteArray, /** x963. */ val publicKey: ByteArray)

    /** What it asks for, inside a sentence: "your fingerprint". */
    val name: String

    /** False on a phone that is too old for it. */
    val isPossible: Boolean

    /** @throws FaceProblem */
    suspend fun make(): Made

    /** @throws FaceProblem */
    suspend fun agree(blob: ByteArray, half: ByteArray, reason: String): ByteArray

    /** Nobody knows the key any more. */
    suspend fun forget(blob: ByteArray)
}

sealed class FaceProblem(message: String) : Exception(message) {
    class Cancelled : FaceProblem("cancelled")

    /** Other fingers or faces than before: the key is gone. */
    class Changed : FaceProblem("changed")
    class Said(val text: String) : FaceProblem(text)
}

/**
 * In this phone's security chip (StrongBox where there is one, else the processor's secure part).
 * It never leaves it, works only right after a strong fingerprint or face was shown, and dies when
 * another one is added.
 *
 * Android can tie one *use* of a key to one touch for signing and encrypting, but has no public way
 * for agreeing on a secret. So the key opens for [SECONDS] after the touch that [agree] always asks for.
 */
class ChipKey(private val context: Context) : FaceKey {
    /** Android's Keystore agrees on secrets since Android 12. */
    override val isPossible get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

    override val name: String
        get() {
            fun has(feature: String) = context.packageManager.hasSystemFeature(feature)
            val hasFinger = has(PackageManager.FEATURE_FINGERPRINT)
            val hasFace = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && has(PackageManager.FEATURE_FACE)
            return if (hasFinger && hasFace) "your fingerprint or face" else if (hasFace) "your face" else "your fingerprint"
        }

    override suspend fun make(): FaceKey.Made {
        if (!isPossible) throw FaceProblem.Said("This needs Android 12 or newer.")
        val can = context.getSystemService(BiometricManager::class.java).canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        if (can != BiometricManager.BIOMETRIC_SUCCESS) {
            throw FaceProblem.Said(
                if (can == BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED) "Set up a fingerprint or face for this phone in Settings first." else "This phone has no fingerprint or face unlock that is safe enough for this.",
            )
        }
        return withContext(Dispatchers.IO) { made() }
    }

    @RequiresApi(Build.VERSION_CODES.S)
    private fun made(): FaceKey.Made {
        val alias = "$PREFIX${UUID.randomUUID()}"
        val key = try {
            generate(alias, inStrongBox = context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE))
        } catch (_: ProviderException) {
            // Some StrongBoxes only sign.
            try {
                generate(alias, inStrongBox = false)
            } catch (_: ProviderException) {
                throw FaceProblem.Said("This phone can't keep a key for that.")
            }
        }
        // An emulator has no chip; a phone that people carry has to.
        if (isSoftware(key.private) && !BuildConfig.DEBUG) {
            store().deleteEntry(alias)
            throw FaceProblem.Said("This phone can't keep a key for that.")
        }
        return FaceKey.Made(alias.toByteArray(), P256.x963(key.public as ECPublicKey))
    }

    @RequiresApi(Build.VERSION_CODES.S)
    private fun generate(alias: String, inStrongBox: Boolean) = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, KEYSTORE).run {
        initialize(
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_AGREE_KEY)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setUserAuthenticationRequired(true)
                .setUserAuthenticationParameters(SECONDS, KeyProperties.AUTH_BIOMETRIC_STRONG)
                .setInvalidatedByBiometricEnrollment(true)
                .setIsStrongBoxBacked(inStrongBox)
                .build(),
        )
        generateKeyPair()
    }

    @RequiresApi(Build.VERSION_CODES.S)
    private fun isSoftware(key: PrivateKey): Boolean =
        KeyFactory.getInstance(key.algorithm, KEYSTORE).getKeySpec(key, KeyInfo::class.java).securityLevel == KeyProperties.SECURITY_LEVEL_SOFTWARE

    override suspend fun agree(blob: ByteArray, half: ByteArray, reason: String): ByteArray {
        if (!isPossible) throw FaceProblem.Said("This needs Android 12 or newer.")
        val other = P256.publicKey(half)
        val key = withContext(Dispatchers.IO) { store().getKey(String(blob), null) as? PrivateKey } ?: throw FaceProblem.Changed()
        // A key that died says so before anybody has to touch anything.
        if (runCatching { KeyAgreement.getInstance("ECDH", KEYSTORE).init(key) }.exceptionOrNull() is KeyPermanentlyInvalidatedException) throw FaceProblem.Changed()
        askThePerson(reason)
        return withContext(Dispatchers.IO) {
            try {
                KeyAgreement.getInstance("ECDH", KEYSTORE).run {
                    init(key)
                    doPhase(other, true)
                    generateSecret()
                }
            } catch (_: KeyPermanentlyInvalidatedException) {
                throw FaceProblem.Changed()
            } catch (_: UserNotAuthenticatedException) {
                throw FaceProblem.Said(AGAIN)
            } catch (_: GeneralSecurityException) {
                throw FaceProblem.Said(AGAIN)
            } catch (_: ProviderException) {
                throw FaceProblem.Said(AGAIN)
            }
        }
    }

    @SuppressLint("MissingPermission") // USE_BIOMETRIC is in the manifest.
    @RequiresApi(Build.VERSION_CODES.R)
    private suspend fun askThePerson(reason: String) = withContext(Dispatchers.Main) {
        suspendCancellableCoroutine { waiting ->
            val stop = CancellationSignal()
            waiting.invokeOnCancellation { stop.cancel() }
            val callback = object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) {
                    if (waiting.isActive) waiting.resume(Unit)
                }

                override fun onAuthenticationError(code: Int, text: CharSequence?) {
                    if (waiting.isActive) waiting.resumeWithException(problem(code))
                }
            }
            BiometricPrompt.Builder(context)
                .setTitle(reason)
                // No PIN instead: the key takes only a finger or a face.
                .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
                .setNegativeButton("Cancel", context.mainExecutor) { _, _ -> if (waiting.isActive) waiting.resumeWithException(FaceProblem.Cancelled()) }
                .build()
                .authenticate(stop, context.mainExecutor, callback)
        }
    }

    override suspend fun forget(blob: ByteArray) {
        withContext(Dispatchers.IO) { runCatching { store().deleteEntry(String(blob)) } }
    }

    private fun store() = KeyStore.getInstance(KEYSTORE).apply { load(null) }

    companion object {
        private const val KEYSTORE = "AndroidKeyStore"
        private const val PREFIX = "smoothflow.face."
        private const val SECONDS = 3
        private const val AGAIN = "That didn't work. Try again."

        internal fun problem(code: Int): FaceProblem = when (code) {
            BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED, BiometricPrompt.BIOMETRIC_ERROR_CANCELED -> FaceProblem.Cancelled()
            BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT, BiometricPrompt.BIOMETRIC_ERROR_LOCKOUT_PERMANENT ->
                FaceProblem.Said("Too many tries. Lock the phone and open it with your PIN first.")
            BiometricPrompt.BIOMETRIC_ERROR_NO_BIOMETRICS, BiometricPrompt.BIOMETRIC_ERROR_HW_NOT_PRESENT, BiometricPrompt.BIOMETRIC_ERROR_HW_UNAVAILABLE ->
                FaceProblem.Said("Fingerprint and face unlock are off for this phone. Turn one on in Settings.")
            else -> FaceProblem.Said(AGAIN)
        }
    }
}
