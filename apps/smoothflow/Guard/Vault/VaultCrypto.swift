import CommonCrypto
import CryptoKit
import Foundation

/// The vault's file format, the same bytes as `crates/smooth-vault/src/crypto.rs`: `th`
/// and this app open each other's vaults. Only standard constructions. XChaCha20-Poly1305
/// is CryptoKit's ChaCha20-Poly1305 under a key HChaCha20 makes from the longer nonce.
enum VaultCrypto {
    private static let magic = Data("SVLT\u{01}".utf8)
    private static let nonceLength = 24

    static func seal(_ plain: Data, key: SymmetricKey, aad: String) throws -> Data {
        try seal(plain, key: key, aad: aad, nonce: random(nonceLength))
    }

    static func seal(_ plain: Data, key: SymmetricKey, aad: String, nonce: Data) throws -> Data {
        let (inner, short) = try split(nonce, key)
        let box = try ChaChaPoly.seal(plain, using: inner, nonce: short, authenticating: Data(aad.utf8))
        return magic + nonce + box.ciphertext + box.tag
    }

    static func open(_ blob: Data, key: SymmetricKey, aad: String) throws -> Data {
        let blob = Data(blob)
        guard blob.starts(with: magic), blob.count >= magic.count + nonceLength + 16 else { throw VaultError("this is not a vault file") }
        let nonce = Data(blob[magic.count ..< magic.count + nonceLength])
        let (inner, short) = try split(nonce, key)
        let box = try ChaChaPoly.SealedBox(nonce: short, ciphertext: blob[(magic.count + nonceLength) ..< (blob.count - 16)], tag: blob.suffix(16))
        guard let plain = try? ChaChaPoly.open(box, using: inner, authenticating: Data(aad.utf8)) else {
            throw VaultError("a vault file is damaged, or not from this vault")
        }
        return plain
    }

    static func random(_ count: Int) -> Data {
        var g = SystemRandomNumberGenerator()
        return Data((0 ..< count).map { _ in UInt8.random(in: .min ... .max, using: &g) })
    }

    private static func split(_ nonce: Data, _ key: SymmetricKey) throws -> (SymmetricKey, ChaChaPoly.Nonce) {
        let short = try ChaChaPoly.Nonce(data: Data(count: 4) + nonce.suffix(8))
        return (SymmetricKey(data: hChaCha20(key: key.withUnsafeBytes { Data($0) }, nonce: nonce.prefix(16))), short)
    }

    /// draft-irtf-cfrg-xchacha-03, section 2.2.
    static func hChaCha20(key: Data, nonce: Data) -> Data {
        func words(_ d: Data) -> [UInt32] {
            d.withUnsafeBytes { p in stride(from: 0, to: p.count, by: 4).map { UInt32(littleEndian: p.loadUnaligned(fromByteOffset: $0, as: UInt32.self)) } }
        }
        var s: [UInt32] = [0x6170_7865, 0x3320_646E, 0x7962_2D32, 0x6B20_6574]
        s += words(key)
        s += words(nonce)
        func quarter(_ a: Int, _ b: Int, _ c: Int, _ d: Int) {
            func turn(_ x: UInt32, _ n: UInt32) -> UInt32 { x << n | x >> (32 - n) }
            s[a] &+= s[b]; s[d] = turn(s[d] ^ s[a], 16)
            s[c] &+= s[d]; s[b] = turn(s[b] ^ s[c], 12)
            s[a] &+= s[b]; s[d] = turn(s[d] ^ s[a], 8)
            s[c] &+= s[d]; s[b] = turn(s[b] ^ s[c], 7)
        }
        for _ in 0 ..< 10 {
            quarter(0, 4, 8, 12); quarter(1, 5, 9, 13); quarter(2, 6, 10, 14); quarter(3, 7, 11, 15)
            quarter(0, 5, 10, 15); quarter(1, 6, 11, 12); quarter(2, 7, 8, 13); quarter(3, 4, 9, 14)
        }
        return Data((s[0 ..< 4] + s[12 ..< 16]).flatMap { w in withUnsafeBytes(of: w.littleEndian) { Array($0) } })
    }

    // MARK: codes a person copies

    private static let alphabet = Array("0123456789ABCDEFGHJKMNPQRSTVWXYZ")
    static let recoveryCodeLength = 32

    /// 160 random bits, in groups of four.
    static func newRecoveryCode() -> String {
        grouped(random(recoveryCodeLength).map { alphabet[Int($0 & 31)] })
    }

    private static func grouped(_ c: [Character]) -> String {
        stride(from: 0, to: c.count, by: 4).map { String(c[$0 ..< min($0 + 4, c.count)]) }.joined(separator: "-")
    }

    /// Any case, spaces and dashes, and letters that look like digits.
    static func normalised(_ code: String, length: Int) -> String? {
        let c = code.uppercased().filter { !$0.isWhitespace && $0 != "-" }.map { $0 == "O" ? "0" : $0 == "I" || $0 == "L" ? "1" : $0 }
        return c.count == length && c.allSatisfy(alphabet.contains) ? String(c) : nil
    }

    static func key(recoveryCode: String, salt: Data) throws -> SymmetricKey {
        guard let code = normalised(recoveryCode, length: recoveryCodeLength) else { throw VaultError("a recovery code has \(recoveryCodeLength) letters and digits") }
        return HKDF<SHA256>.deriveKey(inputKeyMaterial: SymmetricKey(data: Data(code.utf8)), salt: salt, info: Data("smooth-vault/v1/recovery".utf8), outputByteCount: 32)
    }

    /// What the extension shows for its key, and the person types here. Slow to make, so that
    /// nobody finds another key with the same eight characters. `vault.js` has the other half.
    static func pairingCode(for publicKey: Data) -> String {
        var out = [UInt8](repeating: 0, count: 8)
        let salt = Array("smooth-vault/pair/1".utf8)
        _ = publicKey.withUnsafeBytes {
            CCKeyDerivationPBKDF(CCPBKDFAlgorithm(kCCPBKDF2), $0.baseAddress?.assumingMemoryBound(to: CChar.self), publicKey.count,
                                 salt, salt.count, CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), 300_000, &out, out.count)
        }
        return grouped(out.map { alphabet[Int($0 & 31)] })
    }

    /// Something only that browser's extension can open.
    static func seal(_ plain: Data, for browser: Data) throws -> [String: String] {
        let to = try P256.KeyAgreement.PublicKey(x963Representation: browser)
        let once = P256.KeyAgreement.PrivateKey()
        let from = once.publicKey.x963Representation
        let key = try once.sharedSecretFromKeyAgreement(with: to)
            .hkdfDerivedSymmetricKey(using: SHA256.self, salt: from + browser, sharedInfo: Data("smooth-vault/fill/1".utf8), outputByteCount: 32)
        let box = try AES.GCM.seal(plain, using: key)
        return ["from": from.base64EncodedString(), "iv": Data(box.nonce).base64EncodedString(), "data": (box.ciphertext + box.tag).base64EncodedString()]
    }
}

struct VaultError: LocalizedError, Equatable {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}
