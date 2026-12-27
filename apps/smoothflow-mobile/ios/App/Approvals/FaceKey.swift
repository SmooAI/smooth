import CryptoKit
import Foundation
import LocalAuthentication
import Security

/// A key that needs the person's face, or finger, for every use.
protocol FaceKey: Sendable {
    /// `blob` finds the key again and is useless anywhere else.
    func make() throws -> (blob: Data, publicKey: Data)
    func agree(_ blob: Data, with half: Data, _ reason: String) async throws -> SharedSecret
}

enum FaceError: Error, Equatable {
    case cancelled
    case said(String)
}

/// In this phone's security chip. The key dies when the enrolled faces change.
struct ChipKey: FaceKey {
    private static func rule() throws -> SecAccessControl {
        guard let r = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .biometryCurrentSet], nil) else {
            throw FaceError.said("This phone can't keep a key for that.")
        }
        return r
    }

    func make() throws -> (blob: Data, publicKey: Data) {
        var why: NSError?
        guard SecureEnclave.isAvailable, LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &why) else {
            throw FaceError.said("Turn on \(Self.name) for this phone and for SmoothFlow in Settings first.")
        }
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: Self.rule())
        return (key.dataRepresentation, key.publicKey.x963Representation)
    }

    func agree(_ blob: Data, with half: Data, _ reason: String) async throws -> SharedSecret {
        let context = LAContext()
        // No passcode instead: the key takes only a face.
        context.localizedFallbackTitle = ""
        defer { context.invalidate() }
        do {
            _ = try await context.evaluateAccessControl(Self.rule(), operation: .useKeyKeyExchange, localizedReason: reason)
        } catch let e as LAError {
            switch e.code {
            case .userCancel, .appCancel, .systemCancel, .userFallback: throw FaceError.cancelled
            case .biometryLockout: throw FaceError.said("\(Self.name) is locked. Lock the phone and open it with your passcode first.")
            case .biometryNotAvailable, .biometryNotEnrolled: throw FaceError.said("\(Self.name) is off for SmoothFlow. Turn it on in Settings.")
            default: throw FaceError.said("\(Self.name) didn't work. Try again.")
            }
        }
        do {
            let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: blob, authenticationContext: context)
            return try key.sharedSecretFromKeyAgreement(with: .init(x963Representation: half))
        } catch {
            throw FaceError.said("\(Self.name) on this phone was changed, so it no longer opens the vault. Connect this phone again.")
        }
    }

    static var name: String {
        let c = LAContext()
        _ = c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        return c.biometryType == .touchID ? "Touch ID" : "Face ID"
    }
}

#if DEBUG
    /// For the tests: no chip, and a face that always says yes.
    struct PretendKey: FaceKey {
        func make() throws -> (blob: Data, publicKey: Data) {
            let k = P256.KeyAgreement.PrivateKey()
            return (k.rawRepresentation, k.publicKey.x963Representation)
        }

        func agree(_ blob: Data, with half: Data, _: String) async throws -> SharedSecret {
            try P256.KeyAgreement.PrivateKey(rawRepresentation: blob).sharedSecretFromKeyAgreement(with: .init(x963Representation: half))
        }
    }
#endif
