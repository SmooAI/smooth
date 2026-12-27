import CryptoKit
import Foundation

/// Yes from the phone (SMOODEV-4325), the part SmoothFlow Guard and the phone app share.
///
/// Everything between them passes through the daemon, which agents can reach, so nothing
/// here trusts it. The phone knows the Guard by the key in the code it scanned, and takes
/// only questions signed with it. The Guard knows the phone by a key in the phone's security
/// chip that needs a face for every use. The vault key is sealed to that key, so a yes isn't
/// a word somebody could say for the phone: without the face there is no key.
enum PhoneApproval {
    struct Problem: LocalizedError, Equatable {
        let text: String
        init(_ text: String) { self.text = text }
        var errorDescription: String? { text }
    }

    // MARK: connecting a phone

    /// What the code in the vault's window says.
    struct Link: Equatable, Sendable {
        /// The Guard's signing key, x963.
        var mac: Data
        /// Good for one phone and a few minutes.
        var secret: Data
        var name: String

        static func looksLike(_ text: String) -> Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix("smoothflow://approvals?") }

        var url: String {
            var c = URLComponents()
            (c.scheme, c.host) = ("smoothflow", "approvals")
            c.queryItems = [.init(name: "v", value: "1"), .init(name: "k", value: Self.text(mac)), .init(name: "s", value: Self.text(secret)), .init(name: "n", value: name)]
            return c.string!
        }

        init(mac: Data, secret: Data, name: String) { (self.mac, self.secret, self.name) = (mac, secret, name) }

        init(_ text: String) throws {
            guard Self.looksLike(text), let c = URLComponents(string: text.trimmingCharacters(in: .whitespacesAndNewlines)) else { throw Problem("That isn't a code for approvals.") }
            func part(_ n: String) -> String? { c.queryItems?.first { $0.name == n }?.value }
            guard part("v") == "1" else { throw Problem("That code is from a newer SmoothFlow. Update this app.") }
            guard let k = part("k").flatMap(Self.data), (try? P256.Signing.PublicKey(x963Representation: k)) != nil,
                  let s = part("s").flatMap(Self.data), s.count == 32 else { throw Problem("That code is damaged. Show a new one on your Mac.") }
            self.init(mac: k, secret: s, name: PhoneApproval.shownName(part("n") ?? "", "your Mac"))
        }

        private static func text(_ d: Data) -> String { d.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "") }
        private static func data(_ s: String) -> Data? {
            let b = s.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
            return Data(base64Encoded: b + String(repeating: "=", count: (4 - b.count % 4) % 4))
        }
    }

    /// The phone's answer to the code. Only one that saw it can make the proof.
    struct Hello: Codable, Equatable, Sendable {
        var phone: String
        var name: String
        /// Its key that needs a face, x963. A new one for every Mac and every time: a Guard
        /// it doesn't know could otherwise ask for another one's secret.
        var key: Data
        var proof: Data

        init(link: Link, phone: String, name: String, key: Data) {
            (self.phone, self.name, self.key) = (phone, name, key)
            proof = Data()
            proof = Data(HMAC<SHA256>.authenticationCode(for: said(link.mac), using: SymmetricKey(data: link.secret)))
        }

        func isRight(for link: Link) -> Bool {
            HMAC<SHA256>.isValidAuthenticationCode(proof, authenticating: said(link.mac), using: SymmetricKey(data: link.secret))
        }

        private func said(_ mac: Data) -> Data { PhoneApproval.joined("hello", mac, Data(phone.utf8), Data(name.utf8), key) }
    }

    /// What both keep from the code, for what needs no face: saying no.
    static func lasting(_ secret: Data) -> Data {
        HKDF<SHA256>.deriveKey(inputKeyMaterial: SymmetricKey(data: secret), info: Data("smooth-vault/phone/no/1".utf8), outputByteCount: 32).withUnsafeBytes { Data($0) }
    }

    static func no(_ question: String, _ lasting: Data) -> Data {
        Data(HMAC<SHA256>.authenticationCode(for: joined("no", Data(question.utf8)), using: SymmetricKey(data: lasting)))
    }

    static func isNo(_ mac: Data, _ question: String, _ lasting: Data) -> Bool {
        HMAC<SHA256>.isValidAuthenticationCode(mac, authenticating: joined("no", Data(question.utf8)), using: SymmetricKey(data: lasting))
    }

    // MARK: asking

    struct Question: Codable, Equatable, Identifiable, Sendable {
        struct Choice: Codable, Equatable, Identifiable, Sendable {
            var id: String
            var title: String
            var username: String
        }
        var id: String
        var phone: String
        var agent: String
        /// As shown: without https://.
        var site: String
        /// The page around it, when the sign-in form is another site's.
        var around: String?
        var choices: [Choice]
        /// Seconds since 1970.
        var until: Int
        /// The other half of what the vault key is sealed with, x963.
        var half: Data
        /// Only for the answer to this one question, x963.
        var answerTo: Data
    }

    struct Signed: Codable, Equatable, Sendable {
        /// The question as JSON, exactly as signed.
        var question: Data
        var signature: Data

        init(_ q: Question, by key: P256.Signing.PrivateKey) throws {
            question = try JSONEncoder().encode(q)
            signature = try key.signature(for: PhoneApproval.joined("question", question)).rawRepresentation
        }

        func opened(mac: Data, phone: String) throws -> Question {
            let key = try P256.Signing.PublicKey(x963Representation: mac)
            guard let s = try? P256.Signing.ECDSASignature(rawRepresentation: signature), key.isValidSignature(s, for: PhoneApproval.joined("question", question)) else {
                throw Problem("This question didn't come from your Mac.")
            }
            let q = try JSONDecoder().decode(Question.self, from: question)
            guard q.phone == phone else { throw Problem("This question is for another phone.") }
            return q
        }
    }

    /// `vault.phone.questions` answers this.
    struct Asked: Codable, Equatable, Sendable {
        /// This phone may answer. False until the finger on the Mac, and after "Disconnect".
        var connected: Bool
        var questions: [Signed]
        /// Sent back with the next one, which then waits for something new.
        var seen: String
    }

    // MARK: answering

    struct Yes: Codable, Equatable, Sendable {
        var choice: String
        /// What the face gave: opens the vault key once.
        var key: Data
    }

    struct Sealed: Codable, Equatable, Sendable {
        var from: Data
        var box: Data
    }

    /// `question` is what was signed: a yes to one question is nothing for another.
    static func seal(_ yes: Yes, to q: Question, question: Data) throws -> Sealed {
        let once = P256.KeyAgreement.PrivateKey(), from = once.publicKey.x963Representation
        let secret = try once.sharedSecretFromKeyAgreement(with: .init(x963Representation: q.answerTo))
        let box = try AES.GCM.seal(JSONEncoder().encode(yes), using: answering(secret, from, q.answerTo), authenticating: Data(SHA256.hash(data: question)))
        return Sealed(from: from, box: box.combined!)
    }

    static func open(_ s: Sealed, with key: P256.KeyAgreement.PrivateKey, question: Data) throws -> Yes {
        let secret = try key.sharedSecretFromKeyAgreement(with: .init(x963Representation: s.from))
        let plain = try AES.GCM.open(.init(combined: s.box), using: answering(secret, s.from, key.publicKey.x963Representation), authenticating: Data(SHA256.hash(data: question)))
        return try JSONDecoder().decode(Yes.self, from: plain)
    }

    private static func answering(_ s: SharedSecret, _ from: Data, _ to: Data) -> SymmetricKey {
        s.hkdfDerivedSymmetricKey(using: SHA256.self, salt: from + to, sharedInfo: Data("smooth-vault/phone/answer/1".utf8), outputByteCount: 32)
    }

    /// Seals the vault key for one phone. Both sides make it, each from its own half.
    static func wrapping(_ s: SharedSecret, phone: String) -> Data {
        s.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(phone.utf8), sharedInfo: Data("smooth-vault/phone/key/1".utf8), outputByteCount: 32).withUnsafeBytes { Data($0) }
    }

    // MARK: small things

    /// Each part with its length, so that two different lists never read the same.
    private static func joined(_ what: String, _ parts: Data...) -> Data {
        parts.reduce(into: Data("smooth-vault/phone/\(what)/1".utf8)) { out, p in
            withUnsafeBytes(of: UInt32(p.count).bigEndian) { out.append(contentsOf: $0) }
            out.append(p)
        }
    }

    static func shownName(_ s: String, _ otherwise: String) -> String {
        let clean = String(s.unicodeScalars.filter { !CharacterSet.controlCharacters.contains($0) && $0.properties.generalCategory != .format }.prefix(40)).trimmingCharacters(in: .whitespaces)
        return clean.isEmpty ? otherwise : clean
    }
}
