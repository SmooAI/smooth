import CryptoKit
import Foundation

// End-to-end encryption of SmoothFlow frames (smooth pearl th-d98fde,
// SMOODEV-3141). The daemon-side reference is `crates/smooth-daemon/src/flow_e2e.rs`
// and the shared vectors `crates/smooth-daemon/tests/fixtures/flow-e2e-v1.json`
// and `FlowCryptoTests` asserts every one of them, so this file cannot drift
// from the daemon without a red test.
//
// Pairing (once per Mac): scan `smoothflow://pair?v=1&p=<id>&d=<daemon device>
// &k=<daemon pub>&c=<code>&l=<label>`, make an X25519 keypair, derive
//   pairing_key = HKDF-SHA256(salt = code, ikm = X25519(phone_sk, daemon_pk),
//                             info = "smoothflow-pair/v1" || id)
// and prove it by sending `{channel:"flow", v:1, type:"flow.pair", pair, pk, n:1,
// ct}` where `ct` seals `{"type":"flow.pair.hello", label, platform}`. The
// daemon answers the same shape sealing `{"type":"flow.pair.ok", device, label}`.
//
// Sessions (every connection): send `{channel:"flow", v:1, type:"flow.e2e.open",
// salt}`; the daemon answers with its own salt; both derive
//   session_key = HKDF-SHA256(salt = phone_salt || daemon_salt, ikm = pairing_key,
//                             info = "smoothflow-session/v1")
// Data frames are `{channel:"flow", v:1, n, ct}`: ChaCha20-Poly1305, nonce
// `[dir, 0, 0, 0, u64 BE n]` (dir 0 phone→daemon, 1 daemon→phone), AAD
// "smoothflow-e2e/v1", counters from 1, receivers require strictly increasing n.

/// The primitives, exactly as the daemon computes them.
public enum FlowE2E {
    public static let version = 1
    public static let aad = Data("smoothflow-e2e/v1".utf8)
    public static let pairInfoPrefix = Data("smoothflow-pair/v1".utf8)
    public static let sessionInfo = Data("smoothflow-session/v1".utf8)
    public static let dirPhoneToDaemon: UInt8 = 0
    public static let dirDaemonToPhone: UInt8 = 1
    public static let scheme = "smoothflow://pair"

    public enum Error: Swift.Error, Equatable {
        case badLink(String)
        case badKey
        case lowOrderPoint
        case authenticationFailed
        case replay(n: UInt64, last: UInt64)
        case malformed(String)
    }

    /// `[dir, 0, 0, 0, n as u64 big-endian]`
    public static func nonce(dir: UInt8, n: UInt64) -> Data {
        var out = Data(count: 12)
        out[0] = dir
        var be = n.bigEndian
        withUnsafeBytes(of: &be) { out.replaceSubrange(4..<12, with: $0) }
        return out
    }

    /// Seal → ciphertext || 16-byte tag.
    public static func seal(key: SymmetricKey, dir: UInt8, n: UInt64, plaintext: Data) throws -> Data {
        let box = try ChaChaPoly.seal(plaintext, using: key, nonce: ChaChaPoly.Nonce(data: nonce(dir: dir, n: n)), authenticating: aad)
        return box.ciphertext + box.tag
    }

    /// Open ciphertext || tag.
    public static func open(key: SymmetricKey, dir: UInt8, n: UInt64, ciphertext: Data) throws -> Data {
        guard ciphertext.count >= 16 else { throw Error.authenticationFailed }
        let box = try ChaChaPoly.SealedBox(nonce: ChaChaPoly.Nonce(data: nonce(dir: dir, n: n)), ciphertext: ciphertext.dropLast(16), tag: ciphertext.suffix(16))
        do { return try ChaChaPoly.open(box, using: key, authenticating: aad) } catch { throw Error.authenticationFailed }
    }

    /// X25519 with the contributory check (a low-order peer yields all zeros).
    public static func sharedSecret(secret: Curve25519.KeyAgreement.PrivateKey, peerPublic: Data) throws -> Data {
        guard let pub = try? Curve25519.KeyAgreement.PublicKey(rawRepresentation: peerPublic) else { throw Error.badKey }
        let shared: SharedSecret
        do { shared = try secret.sharedSecretFromKeyAgreement(with: pub) } catch { throw Error.lowOrderPoint }
        let bytes = shared.withUnsafeBytes { Data($0) }
        guard bytes.contains(where: { $0 != 0 }) else { throw Error.lowOrderPoint }
        return bytes
    }

    public static func hkdf(salt: Data, ikm: Data, info: Data) -> SymmetricKey {
        HKDF<SHA256>.deriveKey(inputKeyMaterial: SymmetricKey(data: ikm), salt: salt, info: info, outputByteCount: 32)
    }

    public static func derivePairingKey(sharedSecret: Data, code: Data, pairingId: String) -> SymmetricKey {
        hkdf(salt: code, ikm: sharedSecret, info: pairInfoPrefix + Data(pairingId.utf8))
    }

    public static func deriveSessionKey(pairingKey: SymmetricKey, phoneSalt: Data, daemonSalt: Data) -> SymmetricKey {
        hkdf(salt: phoneSalt + daemonSalt, ikm: pairingKey.withUnsafeBytes { Data($0) }, info: sessionInfo)
    }

    // MARK: base64url (keys + code ride in a URL)

    public static func b64url(_ data: Data) -> String {
        data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }

    public static func unb64url(_ s: String) -> Data? {
        var t = s.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        while t.count % 4 != 0 { t += "=" }
        return Data(base64Encoded: t)
    }

    public static func randomBytes(_ n: Int) -> Data {
        var d = Data(count: n)
        d.withUnsafeMutableBytes { buf in
            _ = SecRandomCopyBytes(kSecRandomDefault, n, buf.baseAddress!)
        }
        return d
    }
}

/// What the QR (or the pasted / deep-linked URL) carries.
public struct PairingLink: Equatable, Sendable {
    public var version: Int
    public var pairingId: String
    public var daemonDevice: String
    public var daemonPublicKey: Data
    public var code: Data
    public var label: String
    /// Where the Mac answers by itself, on the tailnet (`https://…`). Nil = the link doesn't say.
    public var direct: URL?

    public init(version: Int = FlowE2E.version, pairingId: String, daemonDevice: String, daemonPublicKey: Data, code: Data, label: String, direct: URL? = nil) {
        self.version = version
        self.pairingId = pairingId
        self.daemonDevice = daemonDevice
        self.daemonPublicKey = daemonPublicKey
        self.code = code
        self.label = label
        self.direct = direct
    }

    /// True for anything that looks like our link, before validating it.
    public static func looksLike(_ raw: String) -> Bool {
        raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased().hasPrefix(FlowE2E.scheme)
    }

    public static func parse(_ raw: String) throws -> PairingLink {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard s.hasPrefix(FlowE2E.scheme + "?") else { throw FlowE2E.Error.badLink("not a SmoothFlow pairing link") }
        var fields: [String: String] = [:]
        for kv in s.dropFirst(FlowE2E.scheme.count + 1).split(separator: "&") {
            guard let eq = kv.firstIndex(of: "=") else { continue }
            let k = String(kv[..<eq])
            let v = String(kv[kv.index(after: eq)...]).replacingOccurrences(of: "+", with: " ").removingPercentEncoding ?? ""
            fields[k] = v
        }
        guard let v = fields["v"].flatMap(Int.init) else { throw FlowE2E.Error.badLink("missing v") }
        guard v == FlowE2E.version else { throw FlowE2E.Error.badLink("unsupported pairing version \(v)") }
        func need(_ k: String) throws -> String {
            guard let x = fields[k], !x.isEmpty else { throw FlowE2E.Error.badLink("missing \(k)") }
            return x
        }
        guard let key = FlowE2E.unb64url(try need("k")), key.count == 32 else { throw FlowE2E.Error.badLink("daemon public key must be 32 bytes") }
        guard let code = FlowE2E.unb64url(try need("c")), code.count == 16 else { throw FlowE2E.Error.badLink("code must be 16 bytes") }
        let direct = fields["u"].flatMap(URL.init(string:)).flatMap { $0.scheme == "https" && $0.host() != nil ? $0 : nil }
        return PairingLink(version: v, pairingId: try need("p"), daemonDevice: try need("d"), daemonPublicKey: key, code: code, label: fields["l"] ?? "", direct: direct)
    }

    public var url: String {
        func enc(_ s: String) -> String {
            var allowed = CharacterSet.alphanumerics
            allowed.insert(charactersIn: "-_.~")
            return s.addingPercentEncoding(withAllowedCharacters: allowed) ?? s
        }
        return "\(FlowE2E.scheme)?v=\(version)&p=\(enc(pairingId))&d=\(enc(daemonDevice))&k=\(enc(FlowE2E.b64url(daemonPublicKey)))&c=\(enc(FlowE2E.b64url(code)))&l=\(enc(label))" + (direct.map { "&u=\(enc($0.absoluteString))" } ?? "")
    }
}

/// A completed pairing — what the app keeps in the Keychain, one per Mac.
public struct FlowPairing: Codable, Equatable, Sendable, Identifiable {
    public var daemonDevice: String
    public var daemonLabel: String
    /// The 32-byte pairing key. Secret.
    public var key: Data
    public var phonePublicKey: Data
    public var pairedAt: Date
    /// Where that Mac is, and what this phone called itself there. Kept with the key,
    /// so a phone whose settings were lost still finds its way back (SMOODEV-4311).
    public var address: URL?
    public var phoneDevice: String?

    public var id: String { daemonDevice }

    public init(daemonDevice: String, daemonLabel: String, key: Data, phonePublicKey: Data, pairedAt: Date = Date()) {
        self.daemonDevice = daemonDevice
        self.daemonLabel = daemonLabel
        self.key = key
        self.phonePublicKey = phonePublicKey
        self.pairedAt = pairedAt
    }

    public var symmetricKey: SymmetricKey { SymmetricKey(data: key) }
}

/// A pairing in flight: the frame to send and what to remember until the reply.
public struct PendingPairing: Sendable {
    public let link: PairingLink
    public let key: Data
    public let phonePublicKey: Data
    /// The `flow.pair` request, ready to send to `link.daemonDevice`.
    public let requestFrame: Data
    public let startedAt: Date

    /// Build the request with a fresh X25519 keypair (or a fixed one, for tests).
    public static func begin(link: PairingLink, label: String, platform: String, secret: Curve25519.KeyAgreement.PrivateKey = .init()) throws -> PendingPairing {
        let shared = try FlowE2E.sharedSecret(secret: secret, peerPublic: link.daemonPublicKey)
        let key = FlowE2E.derivePairingKey(sharedSecret: shared, code: link.code, pairingId: link.pairingId)
        // Key order is part of the sealed bytes (the daemon's vectors are
        // `type, label, platform`), so build the hello by hand.
        func jsonString(_ s: String) -> String {
            let d = (try? JSONSerialization.data(withJSONObject: [s], options: [.withoutEscapingSlashes])) ?? Data("[\"\"]".utf8)
            return String(String(decoding: d, as: UTF8.self).dropFirst().dropLast())
        }
        let hello = Data("{\"type\":\"flow.pair.hello\",\"label\":\(jsonString(label)),\"platform\":\(jsonString(platform))}".utf8)
        let ct = try FlowE2E.seal(key: key, dir: FlowE2E.dirPhoneToDaemon, n: 1, plaintext: hello)
        let pk = secret.publicKey.rawRepresentation
        let frame: [String: Any] = ["channel": "flow", "v": FlowE2E.version, "type": "flow.pair", "pair": link.pairingId, "pk": FlowE2E.b64url(pk), "n": 1, "ct": ct.base64EncodedString()]
        let data = try JSONSerialization.data(withJSONObject: frame, options: [.sortedKeys, .withoutEscapingSlashes])
        return PendingPairing(link: link, key: key.withUnsafeBytes { Data($0) }, phonePublicKey: pk, requestFrame: data, startedAt: Date())
    }

    /// Feed an inbound frame. `nil` when it's not about this pairing; a
    /// `FlowPairing` on success; throws on a pairing error / a reply that does
    /// not authenticate (wrong code, wrong Mac).
    public func finish(_ frame: Data) throws -> FlowPairing? {
        guard let obj = try? JSONSerialization.jsonObject(with: frame) as? [String: Any], obj["channel"] as? String == "flow" else { return nil }
        if obj["type"] as? String == "flow.error", let code = obj["code"] as? String, code == "pair_failed" {
            throw FlowE2E.Error.malformed(obj["message"] as? String ?? "pairing failed")
        }
        guard obj["type"] as? String == "flow.pair", (obj["v"] as? Int) == FlowE2E.version else { return nil }
        guard let n = (obj["n"] as? NSNumber)?.uint64Value, n == 1, let ctB64 = obj["ct"] as? String, let ct = Data(base64Encoded: ctB64) else {
            throw FlowE2E.Error.malformed("flow.pair reply needs n=1 and ct")
        }
        let pt = try FlowE2E.open(key: SymmetricKey(data: key), dir: FlowE2E.dirDaemonToPhone, n: 1, ciphertext: ct)
        guard let reply = try? JSONSerialization.jsonObject(with: pt) as? [String: Any], reply["type"] as? String == "flow.pair.ok" else {
            throw FlowE2E.Error.malformed("flow.pair reply is not flow.pair.ok")
        }
        let device = reply["device"] as? String ?? link.daemonDevice
        let label = reply["label"] as? String ?? link.label
        return FlowPairing(daemonDevice: device, daemonLabel: label, key: key, phonePublicKey: phonePublicKey)
    }
}

/// One connection's encrypted channel to a paired Mac. Owned by the app's flow
/// client; not thread-safe on its own (call it from one actor).
public struct FlowE2EChannel: Sendable {
    public enum Inbound: Equatable, Sendable {
        /// Not an e2e frame (a plaintext control frame such as `flow.error`).
        case plain(Data)
        /// The daemon answered our open — the session is live; queued frames were released.
        case opened
        /// A decrypted flow frame.
        case data(Data)
        /// The daemon refused something; `code` is `e2e_*` / `pair_failed`.
        case refused(code: String, message: String)
        /// Dropped: replay, bad tag, or a data frame before the session opened.
        case dropped(String)
    }

    public let pairing: FlowPairing
    private var phoneSalt: Data
    private var sessionKey: SymmetricKey?
    private var sendN: UInt64 = 0
    private var recvLast: UInt64 = 0
    private var queued: [Data] = []
    public static let queueMax = 64

    public init(pairing: FlowPairing, phoneSalt: Data = FlowE2E.randomBytes(16)) {
        self.pairing = pairing
        self.phoneSalt = phoneSalt
    }

    public var isOpen: Bool { sessionKey != nil }
    public var sent: UInt64 { sendN }

    /// The `flow.e2e.open` to send first on every connection. Calling it again
    /// (a reconnect) resets the session with a fresh salt.
    public mutating func openFrame(freshSalt: Data? = nil) -> Data {
        if let freshSalt { phoneSalt = freshSalt } else if sessionKey != nil { phoneSalt = FlowE2E.randomBytes(16) }
        sessionKey = nil
        sendN = 0
        recvLast = 0
        let obj: [String: Any] = ["channel": "flow", "v": FlowE2E.version, "type": "flow.e2e.open", "salt": phoneSalt.base64EncodedString()]
        return (try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys, .withoutEscapingSlashes])) ?? Data()
    }

    /// Seal an outbound flow frame. Returns `nil` (and queues it) until the
    /// session is open; `drainQueued()` after `.opened` releases them sealed.
    public mutating func seal(_ plaintext: Data) throws -> Data? {
        guard let key = sessionKey else {
            if queued.count < Self.queueMax { queued.append(plaintext) }
            return nil
        }
        sendN += 1
        let ct = try FlowE2E.seal(key: key, dir: FlowE2E.dirPhoneToDaemon, n: sendN, plaintext: plaintext)
        let obj: [String: Any] = ["channel": "flow", "v": FlowE2E.version, "n": sendN, "ct": ct.base64EncodedString()]
        return try JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys, .withoutEscapingSlashes])
    }

    /// Frames queued before the session opened, sealed now.
    public mutating func drainQueued() -> [Data] {
        let pending = queued
        queued = []
        return pending.compactMap { try? seal($0) }
    }

    public mutating func handle(_ frame: Data) -> Inbound {
        guard let obj = try? JSONSerialization.jsonObject(with: frame) as? [String: Any], obj["channel"] as? String == "flow" else { return .plain(frame) }
        if obj["type"] as? String == "flow.error", let code = obj["code"] as? String, code.hasPrefix("e2e_") || code == "pair_failed" {
            return .refused(code: code, message: obj["message"] as? String ?? "")
        }
        guard obj["v"] != nil else { return .plain(frame) }
        guard (obj["v"] as? Int) == FlowE2E.version else { return .dropped("unsupported e2e version") }
        if obj["type"] as? String == "flow.e2e.open" {
            guard let saltB64 = obj["salt"] as? String, let daemonSalt = Data(base64Encoded: saltB64), daemonSalt.count == 16 else { return .dropped("open reply without a 16-byte salt") }
            sessionKey = FlowE2E.deriveSessionKey(pairingKey: pairing.symmetricKey, phoneSalt: phoneSalt, daemonSalt: daemonSalt)
            sendN = 0
            recvLast = 0
            return .opened
        }
        if obj["type"] as? String == "flow.pair" { return .plain(frame) }
        guard let key = sessionKey else { return .dropped("data frame before the session opened") }
        guard let n = (obj["n"] as? NSNumber)?.uint64Value, let ctB64 = obj["ct"] as? String, let ct = Data(base64Encoded: ctB64) else { return .dropped("data frame needs n and ct") }
        guard n > recvLast else { return .dropped("replayed or out-of-order frame (n=\(n), last=\(recvLast))") }
        guard let pt = try? FlowE2E.open(key: key, dir: FlowE2E.dirDaemonToPhone, n: n, ciphertext: ct) else { return .dropped("frame did not authenticate") }
        recvLast = n
        return .data(pt)
    }
}
