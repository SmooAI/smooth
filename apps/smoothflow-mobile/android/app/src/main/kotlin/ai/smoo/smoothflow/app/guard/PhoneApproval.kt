package ai.smoo.smoothflow.app.guard

import ai.smoo.smoothflow.app.flow.FlowE2E
import java.net.URLDecoder
import java.security.GeneralSecurityException
import java.security.interfaces.ECPublicKey
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

/**
 * Yes from the phone (SMOODEV-4325). The Mac's side is
 * `apps/smoothflow/Guard/Shared/PhoneApproval.swift`; `guard-vectors.json` holds the two together.
 *
 * Everything between them passes through the daemon, which agents can reach, so nothing here trusts
 * it. The phone knows the Guard by the key in the code it scanned, and takes only questions signed
 * with it. The Guard knows the phone by a key in the phone's security chip that needs a finger or a
 * face. The vault key is sealed to that key, so a yes isn't a word somebody could say for the phone.
 */
object PhoneApproval {
    private val json = Json { ignoreUnknownKeys = true }

    // Connecting a phone

    /** What the code in the vault's window says: the Guard's signing key, and a secret good for one phone and a few minutes. */
    class Link(val mac: ByteArray, val secret: ByteArray, val name: String) {
        companion object {
            private const val START = "smoothflow://approvals?"

            fun looksLike(text: String) = text.trim().startsWith(START)

            fun parse(text: String): Link {
                if (!looksLike(text)) throw GuardProblem("That isn't a code for approvals.")
                val parts = text.trim().removePrefix(START).substringBefore('#').split('&').associate { p ->
                    // A plus is a plus here, not a space.
                    p.substringBefore('=') to runCatching { URLDecoder.decode(p.substringAfter('=', "").replace("+", "%2B"), "UTF-8") }.getOrDefault("")
                }
                if (parts["v"] != "1") throw GuardProblem("That code is from a newer SmoothFlow. Update this app.")
                val mac = parts["k"]?.let(FlowE2E::unb64url)?.takeIf(::isKey)
                val secret = parts["s"]?.let(FlowE2E::unb64url)?.takeIf { it.size == 32 }
                if (mac == null || secret == null) throw GuardProblem("That code is damaged. Show a new one on your Mac.")
                return Link(mac, secret, shownName(parts["n"].orEmpty(), "your Mac"))
            }

            private fun isKey(b: ByteArray) = try {
                P256.publicKey(b)
                true
            } catch (_: GeneralSecurityException) {
                false
            }
        }
    }

    /** The phone's answer to the code. Only one that saw it can make the proof. Its [key] is new for every Mac and every time. */
    @Serializable
    data class Hello(val phone: String, val name: String, val key: String, val proof: String) {
        companion object {
            fun to(link: Link, phone: String, name: String, key: ByteArray) =
                Hello(phone, name, FlowE2E.b64(key), FlowE2E.b64(hmac(link.secret, joined("hello", link.mac, phone.toByteArray(), name.toByteArray(), key))))
        }
    }

    /** What both keep from the code, for what needs no finger: saying no. */
    fun lasting(secret: ByteArray): ByteArray = FlowE2E.hkdf(ByteArray(0), secret, "smooth-vault/phone/no/1".toByteArray())

    fun no(question: String, lasting: ByteArray): ByteArray = hmac(lasting, joined("no", question.toByteArray()))

    // Asking

    @Serializable
    data class Choice(val id: String, val title: String, val username: String)

    @Serializable
    data class Question(
        val id: String,
        val phone: String,
        val agent: String,
        /** As shown: without https://. */
        val site: String,
        /** The page around it, when the sign-in form is another site's. */
        val around: String? = null,
        val choices: List<Choice>,
        /** Seconds since 1970. */
        val until: Long,
        /** The other half of what the vault key is sealed with, x963 in base64. */
        val half: String,
        /** Only for the answer to this one question, x963 in base64. */
        val answerTo: String,
    )

    /** The question as JSON, exactly as signed, and the signature; both in base64. */
    @Serializable
    data class Signed(val question: String, val signature: String) {
        fun opened(mac: ByteArray, phone: String): Question {
            val raw = FlowE2E.unb64(question)
            val by = FlowE2E.unb64(signature)
            if (raw == null || by == null || !P256.isSigned(joined("question", raw), by, mac)) throw GuardProblem("This question didn't come from your Mac.")
            val q = json.decodeFromString<Question>(String(raw))
            if (q.phone != phone) throw GuardProblem("This question is for another phone.")
            return q
        }
    }

    /** What the Mac answers when asked for questions. */
    @Serializable
    data class Asked(
        /** This phone may answer. False until the finger on the Mac, and after "Disconnect". */
        val connected: Boolean,
        val questions: List<Signed>,
        /** Sent back with the next one, which then waits for something new. */
        val seen: String,
    )

    // Answering

    /** [key]: what the finger gave, in base64. Opens the vault key once. */
    @Serializable
    data class Yes(val choice: String, val key: String) {
        /** It opens the vault: never in a log. */
        override fun toString() = "Yes($choice)"
    }

    @Serializable
    data class Sealed(val from: String, val box: String)

    /** [question] is what was signed: a yes to one question is nothing for another. */
    fun seal(yes: Yes, to: Question, question: ByteArray): Sealed {
        val once = P256.generate()
        val from = P256.x963(once.public as ECPublicKey)
        val answerTo = FlowE2E.unb64(to.answerTo) ?: throw GeneralSecurityException("no key to answer to")
        val key = FlowE2E.hkdf(from + answerTo, P256.agree(once.private, answerTo), "smooth-vault/phone/answer/1".toByteArray())
        val nonce = FlowE2E.randomBytes(12)
        val box = Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
            updateAAD(sha256(question))
            doFinal(json.encodeToString(yes).toByteArray())
        }
        return Sealed(FlowE2E.b64(from), FlowE2E.b64(nonce + box))
    }

    /** Seals the vault key for one phone. Both sides make it, each from its own half. */
    fun wrapping(shared: ByteArray, phone: String): ByteArray = FlowE2E.hkdf(phone.toByteArray(), shared, "smooth-vault/phone/key/1".toByteArray())

    private fun joined(what: String, vararg parts: ByteArray) = "smooth-vault/phone/$what/1".toByteArray() + lengthed(parts.toList())

    private fun hmac(key: ByteArray, data: ByteArray): ByteArray = Mac.getInstance("HmacSHA256").run {
        init(SecretKeySpec(key, "HmacSHA256"))
        doFinal(data)
    }
}
