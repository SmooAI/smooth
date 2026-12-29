import CryptoKit
import Foundation

/// The Mac's screen on the phone (SMOODEV-4327): the part SmoothFlow Guard and the phone share.
///
/// The bytes pass through the daemon, which agents can reach, so the two ends encrypt to each
/// other. The phone proves itself with a key in its security chip that needs a face; the Guard
/// signs with the key the phone kept. The first time neither knows the other: both show the same
/// six digits. The phone commits to its keys before it sees the Guard's, so somebody in between
/// gets one guess in a million instead of time to search for digits that match.
///
///     phone  Commit   hash of the Reveal
///     Guard  Offer    its keys, signed over the Commit
///     phone  Reveal   its keys
///     both   sealed messages; the first one from the phone proves the face
enum ScreenLink {
    struct Problem: LocalizedError, Equatable {
        let text: String
        init(_ text: String) { self.text = text }
        var errorDescription: String? { text }
    }

    static let version = 1

    struct Commit: Codable, Equatable, Sendable {
        var v = ScreenLink.version
        var hash: Data
    }

    struct Offer: Codable, Equatable, Sendable {
        var name: String
        /// The Guard's lasting signing key, x963.
        var mac: Data
        /// Only for this connection, x963.
        var once: Data
        var signature: Data

        init(name: String, identity: P256.Signing.PrivateKey, once: P256.KeyAgreement.PublicKey, to commit: Commit) throws {
            (self.name, mac, self.once) = (name, identity.publicKey.x963Representation, once.x963Representation)
            signature = Data()
            signature = try identity.signature(for: said(commit)).rawRepresentation
        }

        /// `known`: the key kept from last time. Any other Mac is refused, not asked about.
        func check(_ commit: Commit, known: Data?) throws {
            if let known, known != mac { throw Problem("This isn't the Mac you allowed before. If you set it up again, tap Forget next to it in Connect, then pair it again.") }
            guard let key = try? P256.Signing.PublicKey(x963Representation: mac), let s = try? P256.Signing.ECDSASignature(rawRepresentation: signature),
                  key.isValidSignature(s, for: said(commit)) else { throw Problem("The Mac's answer couldn't be trusted.") }
        }

        private func said(_ c: Commit) -> Data { joined("offer", Data(name.utf8), mac, once, c.hash) }
    }

    struct Reveal: Codable, Equatable, Sendable {
        var phone: String
        var name: String
        /// Its lasting key that needs a face, x963.
        var key: Data
        /// Only for this connection, x963.
        var once: Data
        var salt: Data

        init(phone: String, name: String, key: Data, once: P256.KeyAgreement.PublicKey) {
            (self.phone, self.name, self.key, self.once) = (phone, name, key, once.x963Representation)
            salt = SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }
        }

        var commit: Commit { Commit(hash: Data(SHA256.hash(data: joined("reveal", Data(phone.utf8), Data(name.utf8), key, once, salt)))) }
    }

    /// Everything said so far, which the digits and the keys depend on.
    static func transcript(_ c: Commit, _ o: Offer, _ r: Reveal) throws -> Data {
        guard c.v == version else { throw Problem("Update SmoothFlow here and on the Mac.") }
        guard r.commit.hash == c.hash else { throw Problem("The phone changed its mind midway.") }
        return Data(SHA256.hash(data: joined("transcript", c.hash, Data(o.name.utf8), o.mac, o.once, o.signature)))
    }

    static func digits(_ transcript: Data) -> String {
        let h = SHA256.hash(data: joined("digits", transcript)).prefix(8).reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
        let s = String(format: "%06llu", h % 1_000_000)
        return "\(s.prefix(3)) \(s.suffix(3))"
    }

    /// `face`: the phone's lasting key with the Guard's one-time key. `once`: the two one-time
    /// keys, so that a lasting key found later opens nothing that was recorded.
    static func channel(face: SharedSecret, once: SharedSecret, transcript: Data, isPhone: Bool) -> Channel {
        let both = face.withUnsafeBytes { Data($0) } + once.withUnsafeBytes { Data($0) }
        func key(_ way: String) -> SymmetricKey {
            HKDF<SHA256>.deriveKey(inputKeyMaterial: SymmetricKey(data: both), salt: transcript, info: Data("smoothflow-screen/1/\(way)".utf8), outputByteCount: 32)
        }
        let (up, down) = (key("phone"), key("mac"))
        return isPhone ? Channel(sending: up, receiving: down) : Channel(sending: down, receiving: up)
    }

    /// Sealed both ways. The transport keeps the order, so the counter isn't sent: a message
    /// left out, repeated or moved doesn't open, and the connection ends.
    struct Channel: Sendable {
        fileprivate let sending: SymmetricKey
        fileprivate let receiving: SymmetricKey
        private var sent: UInt64 = 0
        private var received: UInt64 = 0

        fileprivate init(sending: SymmetricKey, receiving: SymmetricKey) { (self.sending, self.receiving) = (sending, receiving) }

        mutating func seal(_ plain: Data) throws -> Data {
            let box = try ChaChaPoly.seal(plain, using: sending, nonce: Self.nonce(sent))
            sent += 1
            return box.ciphertext + box.tag
        }

        mutating func open(_ sealed: Data) throws -> Data {
            guard sealed.count >= 16, let box = try? ChaChaPoly.SealedBox(nonce: Self.nonce(received), ciphertext: sealed.dropLast(16), tag: sealed.suffix(16)),
                  let plain = try? ChaChaPoly.open(box, using: receiving) else { throw Problem("The connection was tampered with.") }
            received += 1
            return plain
        }

        private static func nonce(_ n: UInt64) throws -> ChaChaPoly.Nonce {
            try .init(data: Data(count: 4) + withUnsafeBytes(of: n.bigEndian) { Data($0) })
        }
    }

    /// Each part with its length, so that no two different lists read the same.
    private static func joined(_ what: String, _ parts: Data...) -> Data {
        ([Data("smoothflow-screen/1/\(what)".utf8)] + parts).reduce(into: Data()) { out, p in
            withUnsafeBytes(of: UInt32(p.count).bigEndian) { out.append(contentsOf: $0) }
            out.append(p)
        }
    }
}
