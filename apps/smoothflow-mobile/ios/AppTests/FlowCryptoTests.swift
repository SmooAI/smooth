import CryptoKit
import Foundation
import XCTest
@testable import SmoothFlow

/// FlowCrypto against `crates/smooth-daemon/tests/fixtures/flow-e2e-v1.json`, the
/// vectors the daemon generated (`flow_e2e.rs`). The daemon's tests and the mock
/// server's read the same file, so the three cannot drift apart silently.
final class FlowCryptoTests: XCTestCase {
    static func loadFixture() -> [String: Any] {
        let url = RepoFile.url("crates/smooth-daemon/tests/fixtures/flow-e2e-v1.json")
        let data = try! Data(contentsOf: url)
        return try! JSONSerialization.jsonObject(with: data) as! [String: Any]
    }

    lazy var fx: [String: Any] = Self.loadFixture()
    func str(_ k: String) -> String { fx[k] as! String }
    func hex(_ s: String) -> Data {
        var d = Data(); var i = s.startIndex
        while i < s.endIndex { let j = s.index(i, offsetBy: 2); d.append(UInt8(s[i..<j], radix: 16)!); i = j }
        return d
    }
    func hexString(_ d: Data) -> String { d.map { String(format: "%02x", $0) }.joined() }
    var phoneSecret: Curve25519.KeyAgreement.PrivateKey { try! .init(rawRepresentation: hex(str("phone_secret_hex"))) }
    var link: PairingLink { try! PairingLink.parse(str("qr_url")) }
    func json(_ d: Data) -> NSDictionary { try! JSONSerialization.jsonObject(with: d) as! NSDictionary }

    func testLinkParsesAndRoundTrips() throws {
        XCTAssertEqual(link.pairingId, str("pairing_id"))
        XCTAssertEqual(link.daemonDevice, str("daemon_device"))
        XCTAssertEqual(link.label, str("daemon_label"))
        XCTAssertEqual(FlowE2E.b64url(link.daemonPublicKey), str("daemon_public_b64url"))
        XCTAssertEqual(FlowE2E.b64url(link.code), str("code_b64url"))
        XCTAssertEqual(link.url, str("qr_url"))
        XCTAssertTrue(PairingLink.looksLike(" " + str("qr_url")))
        XCTAssertThrowsError(try PairingLink.parse("https://example.com/?v=1"))
        XCTAssertThrowsError(try PairingLink.parse(str("qr_url").replacingOccurrences(of: "v=1", with: "v=2")))
        XCTAssertThrowsError(try PairingLink.parse(str("qr_url").replacingOccurrences(of: "&c=", with: "&c=short")))
        XCTAssertEqual(try PairingLink.parse("smoothflow://pair?v=1&p=x&d=daemon-1&k=\(str("daemon_public_b64url"))&c=\(str("code_b64url"))&l=Ada%27s%20Mac").label, "Ada's Mac")
    }

    func testLinkCarriesTheTailnetAddress() throws {
        XCTAssertNil(link.direct)
        let raw = str("qr_url") + "&u=https%3A%2F%2Fstudio.example.ts.net%3A8443"
        let direct = try PairingLink.parse(raw)
        XCTAssertEqual(direct.direct, URL(string: "https://studio.example.ts.net:8443"))
        XCTAssertEqual(direct.url, raw)
        // Only an address with TLS counts.
        XCTAssertNil(try PairingLink.parse(str("qr_url") + "&u=http%3A%2F%2Fstudio.example.ts.net").direct)
        let dial = MacSocket.phoneURL(URL(string: "wss://m.ts.net/api/flow/phone")!, device: "phone-1")
        XCTAssertEqual(dial?.absoluteString, "wss://m.ts.net/api/flow/phone?device=phone-1")
    }

    func testKeyAgreementAndDerivationsMatchTheDaemon() throws {
        XCTAssertEqual(FlowE2E.b64url(phoneSecret.publicKey.rawRepresentation), str("phone_public_b64url"))
        let shared = try FlowE2E.sharedSecret(secret: phoneSecret, peerPublic: link.daemonPublicKey)
        XCTAssertEqual(hexString(shared), str("shared_secret_hex"))
        let pairingKey = FlowE2E.derivePairingKey(sharedSecret: shared, code: link.code, pairingId: link.pairingId)
        XCTAssertEqual(hexString(pairingKey.withUnsafeBytes { Data($0) }), str("pairing_key_hex"))
        let sessionKey = FlowE2E.deriveSessionKey(pairingKey: pairingKey, phoneSalt: Data(base64Encoded: str("phone_salt_b64"))!, daemonSalt: Data(base64Encoded: str("daemon_salt_b64"))!)
        XCTAssertEqual(hexString(sessionKey.withUnsafeBytes { Data($0) }), str("session_key_hex"))
        // Nonce layout.
        XCTAssertEqual(hexString(FlowE2E.nonce(dir: 0, n: 1)), "000000000000000000000001")
        XCTAssertEqual(hexString(FlowE2E.nonce(dir: 1, n: 0x0102_0304_0506_0708)), "010000000102030405060708")
    }

    func testLowOrderPointIsRefused() {
        XCTAssertThrowsError(try FlowE2E.sharedSecret(secret: phoneSecret, peerPublic: Data(count: 32)))
        var one = Data(count: 32); one[0] = 1
        XCTAssertThrowsError(try FlowE2E.sharedSecret(secret: phoneSecret, peerPublic: one))
        XCTAssertThrowsError(try FlowE2E.sharedSecret(secret: phoneSecret, peerPublic: Data(count: 31)))
    }

    func testPairingRequestAndReplyMatchTheFixture() throws {
        let hello = fx["hello"] as! [String: Any]
        let pending = try PendingPairing.begin(link: link, label: "Brent's iPhone", platform: "ios", secret: phoneSecret)
        XCTAssertEqual(hexString(pending.key), str("pairing_key_hex"))
        // Sealing is deterministic given (key, nonce, plaintext): the frame must be byte-identical.
        XCTAssertEqual(json(pending.requestFrame), hello["wire"] as! NSDictionary)
        let reply = fx["reply"] as! [String: Any]
        let replyWire = try JSONSerialization.data(withJSONObject: reply["wire"]!)
        let pairing = try XCTUnwrap(try pending.finish(replyWire))
        XCTAssertEqual(pairing.daemonDevice, str("daemon_device"))
        XCTAssertEqual(pairing.daemonLabel, str("daemon_label"))
        XCTAssertEqual(hexString(pairing.key), str("pairing_key_hex"))
        // Unrelated frames are ignored; a pair_failed error throws; a bad tag throws.
        XCTAssertNil(try pending.finish(Data(#"{"channel":"flow","type":"flow.hello"}"#.utf8)))
        XCTAssertThrowsError(try pending.finish(Data(#"{"channel":"flow","type":"flow.error","ref":null,"code":"pair_failed","message":"nope"}"#.utf8)))
        var tampered = reply["wire"] as! [String: Any]
        tampered["ct"] = Data(count: 40).base64EncodedString()
        XCTAssertThrowsError(try pending.finish(try JSONSerialization.data(withJSONObject: tampered)))
    }

    func testChannelOpensSealsAndOpensTheFixtureFrames() throws {
        let pairing = FlowPairing(daemonDevice: str("daemon_device"), daemonLabel: str("daemon_label"), key: hex(str("pairing_key_hex")), phonePublicKey: FlowE2E.unb64url(str("phone_public_b64url"))!)
        var channel = FlowE2EChannel(pairing: pairing, phoneSalt: Data(base64Encoded: str("phone_salt_b64"))!)
        let open = fx["open"] as! [String: Any]
        XCTAssertEqual(json(channel.openFrame()), open["phone_wire"] as! NSDictionary)
        XCTAssertFalse(channel.isOpen)
        // Queued until open.
        XCTAssertNil(try channel.seal(Data(#"{"channel":"flow","type":"flow.hello"}"#.utf8)))
        XCTAssertEqual(channel.handle(try JSONSerialization.data(withJSONObject: open["daemon_wire"]!)), .opened)
        XCTAssertTrue(channel.isOpen)
        // The first fixture frame (dir 0, n=1) is exactly the queued hello, sealed.
        let frames = fx["frames"] as! [[String: Any]]
        let drained = channel.drainQueued()
        XCTAssertEqual(drained.count, 1)
        XCTAssertEqual(json(drained[0]), frames[0]["wire"] as! NSDictionary)
        for f in frames.dropFirst() {
            let wire = try JSONSerialization.data(withJSONObject: f["wire"]!)
            let plaintext = Data((f["plaintext"] as! String).utf8)
            if f["dir"] as! Int == 0 {
                XCTAssertEqual(json(try XCTUnwrap(try channel.seal(plaintext))), f["wire"] as! NSDictionary, "phone → daemon n=\(f["n"]!)")
            } else {
                XCTAssertEqual(channel.handle(wire), .data(plaintext), "daemon → phone n=\(f["n"]!)")
            }
        }
        // Replay of the last daemon frame is dropped; tampering is dropped; plaintext control frames pass through.
        let last = try JSONSerialization.data(withJSONObject: frames.last(where: { $0["dir"] as! Int == 1 })!["wire"]!)
        if case .dropped = channel.handle(last) {} else { XCTFail("replay must be dropped") }
        var tampered = frames[1]["wire"] as! [String: Any]
        tampered["n"] = 99
        if case .dropped = channel.handle(try JSONSerialization.data(withJSONObject: tampered)) {} else { XCTFail("bad tag must be dropped") }
        let err = Data(#"{"channel":"flow","type":"flow.error","ref":null,"code":"e2e_required","message":"x"}"#.utf8)
        XCTAssertEqual(channel.handle(err), .refused(code: "e2e_required", message: "x"))
        XCTAssertEqual(channel.handle(Data(#"{"channel":"flow","type":"flow.session","session":{}}"#.utf8)), .plain(Data(#"{"channel":"flow","type":"flow.session","session":{}}"#.utf8)))
    }

    func testReopenResetsCountersWithAFreshSalt() throws {
        let pairing = FlowPairing(daemonDevice: "d", daemonLabel: "l", key: hex(str("pairing_key_hex")), phonePublicKey: Data())
        var channel = FlowE2EChannel(pairing: pairing)
        let first = json(channel.openFrame())["salt"] as! String
        _ = channel.handle(Data(#"{"channel":"flow","v":1,"type":"flow.e2e.open","salt":"\#(str("daemon_salt_b64"))"}"#.utf8))
        _ = try channel.seal(Data("{}".utf8))
        XCTAssertEqual(channel.sent, 1)
        let second = json(channel.openFrame())["salt"] as! String
        XCTAssertNotEqual(first, second, "a reconnect never reuses the salt (nonce hygiene)")
        XCTAssertFalse(channel.isOpen)
        XCTAssertEqual(channel.sent, 0)
    }
}
