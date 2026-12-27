import CryptoKit
import Foundation
import LocalAuthentication
import Security

/// Small things only this app can read back. A Keychain item belongs to the app that made
/// it: another program gets refused, or macOS asks the person first.
protocol VaultDrawer {
    func read(_ name: String) -> Data?
    func write(_ name: String, _ data: Data) throws
    func remove(_ name: String)
}

struct KeychainDrawer: VaultDrawer {
    private func query(_ name: String) -> [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: "ai.smoo.smoothflow.guard.vault", kSecAttrAccount: name]
    }

    func read(_ name: String) -> Data? {
        var out: CFTypeRef?
        let q = query(name).merging([kSecReturnData: true, kSecMatchLimit: kSecMatchLimitOne]) { $1 }
        return SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess ? out as? Data : nil
    }

    func write(_ name: String, _ data: Data) throws {
        var status = SecItemUpdate(query(name) as CFDictionary, [kSecValueData: data] as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query(name).merging([kSecValueData: data, kSecAttrLabel: "SmoothFlow vault"]) { $1 } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw VaultError("the Keychain refused: \(SecCopyErrorMessageString(status, nil) as String? ?? "\(status)")") }
    }

    func remove(_ name: String) { SecItemDelete(query(name) as CFDictionary) }
}

/// The person's finger, and keys in the security chip that only work with it.
protocol VaultFinger: Sendable {
    /// Throws unless the person just touched the sensor.
    func confirm(_ reason: String) throws
    func newKey() throws -> (blob: Data, publicKey: P256.KeyAgreement.PublicKey)
    func agree(_ blob: Data, with other: P256.KeyAgreement.PublicKey, _ reason: String) throws -> SharedSecret
}

struct TouchID: VaultFinger {
    /// The fingerprints as they are now: one added later doesn't open the vault.
    private static func rule() throws -> SecAccessControl {
        guard let r = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .biometryCurrentSet], nil) else {
            throw VaultError("this Mac has no security chip")
        }
        return r
    }

    /// Off the main thread: waits for the person.
    private func wait(_ start: (@escaping @Sendable (Bool, (any Error)?) -> Void) -> Void) throws {
        final class Answer: @unchecked Sendable { var isYes = false; var error: (any Error)? }
        let done = DispatchSemaphore(value: 0), a = Answer()
        start { a.isYes = $0; a.error = $1; done.signal() }
        done.wait()
        guard !a.isYes else { return }
        switch (a.error as? LAError)?.code {
        case .userCancel, .appCancel, .systemCancel, .userFallback: throw VaultError("Touch ID was cancelled")
        case .biometryNotAvailable, .biometryNotEnrolled: throw VaultError("Touch ID isn't available. Is the Mac's lid closed, or no fingerprint set up?")
        case .biometryLockout: throw VaultError("Touch ID is locked: lock the Mac and sign in with your password first")
        default: throw VaultError("Touch ID didn't work: \(a.error?.localizedDescription ?? "no answer")")
        }
    }

    func confirm(_ reason: String) throws {
        let context = LAContext()
        context.localizedFallbackTitle = ""
        defer { context.invalidate() }
        try wait { context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: reason, reply: $0) }
    }

    func newKey() throws -> (blob: Data, publicKey: P256.KeyAgreement.PublicKey) {
        guard SecureEnclave.isAvailable else { throw VaultError("this Mac has no security chip") }
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: Self.rule())
        return (key.dataRepresentation, key.publicKey)
    }

    func agree(_ blob: Data, with other: P256.KeyAgreement.PublicKey, _ reason: String) throws -> SharedSecret {
        let context = LAContext()
        context.localizedFallbackTitle = ""
        context.localizedReason = reason
        defer { context.invalidate() }
        try wait { reply in
            do { try context.evaluateAccessControl(Self.rule(), operation: .useKeyKeyExchange, localizedReason: reason, reply: reply) } catch { reply(false, error) }
        }
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: blob, authenticationContext: context)
        do { return try key.sharedSecretFromKeyAgreement(with: other) } catch {
            throw VaultError("the fingerprints on this Mac changed, so Touch ID no longer opens the vault. Open it with the recovery code.")
        }
    }
}

/// The vault key at rest: sealed so that only this Mac's chip opens it, for a finger.
struct VaultLock {
    private struct Kept: Codable { var chipKey: Data; var once: Data; var sealed: Data }
    let drawer: any VaultDrawer
    let finger: any VaultFinger

    private func name(_ vault: String) -> String { "key/\(vault)" }
    func has(_ vault: String) -> Bool { drawer.read(name(vault)) != nil }

    func keep(_ key: SymmetricKey, vault: String) throws {
        let chip = try finger.newKey(), once = P256.KeyAgreement.PrivateKey()
        let box = try AES.GCM.seal(key.withUnsafeBytes { Data($0) }, using: wrapping(once.sharedSecretFromKeyAgreement(with: chip.publicKey), vault), authenticating: Data(vault.utf8))
        try drawer.write(name(vault), JSONEncoder().encode(Kept(chipKey: chip.blob, once: once.publicKey.x963Representation, sealed: box.combined!)))
    }

    /// Off the main thread. Nobody keeps the answer.
    func open(_ vault: String, _ reason: String) throws -> SymmetricKey {
        guard let d = drawer.read(name(vault)), let kept = try? JSONDecoder().decode(Kept.self, from: d) else { throw VaultError("open the vault with its recovery code first") }
        let secret = try finger.agree(kept.chipKey, with: P256.KeyAgreement.PublicKey(x963Representation: kept.once), reason)
        return try SymmetricKey(data: AES.GCM.open(AES.GCM.SealedBox(combined: kept.sealed), using: wrapping(secret, vault), authenticating: Data(vault.utf8)))
    }

    private func wrapping(_ s: SharedSecret, _ vault: String) -> SymmetricKey {
        s.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(vault.utf8), sharedInfo: Data("smooth-vault/touch/1".utf8), outputByteCount: 32)
    }
}
