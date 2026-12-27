import CryptoKit
import XCTest
@testable import SmoothFlowGuard

/// The Keychain, in memory.
private final class Box: VaultDrawer {
    var things: [String: Data] = [:]
    private let lock = NSLock()
    func read(_ name: String) -> Data? { lock.withLock { things[name] } }
    func write(_ name: String, _ data: Data) throws { lock.withLock { things[name] = data } }
    func remove(_ name: String) { lock.withLock { things[name] = nil } }
}

/// A finger that says yes, or no. Its keys work like the chip's.
private final class Finger: VaultFinger, @unchecked Sendable {
    var isYes = true
    var asked: [String] = []
    func confirm(_ reason: String) throws {
        asked.append(reason)
        if !isYes { throw VaultError("Touch ID was cancelled") }
    }
    func newKey() throws -> (blob: Data, publicKey: P256.KeyAgreement.PublicKey) {
        let k = P256.KeyAgreement.PrivateKey()
        return (k.rawRepresentation, k.publicKey)
    }
    func agree(_ blob: Data, with other: P256.KeyAgreement.PublicKey, _ reason: String) throws -> SharedSecret {
        try confirm(reason)
        return try P256.KeyAgreement.PrivateKey(rawRepresentation: blob).sharedSecretFromKeyAgreement(with: other)
    }
}

final class VaultTests: XCTestCase {
    private var folder: URL!
    private let box = Box(), finger = Finger()
    private var time = Date(timeIntervalSince1970: 1_800_000_000)
    private let browser = P256.KeyAgreement.PrivateKey()
    private lazy var keeper = VaultKeeper(folder: folder, drawer: box, finger: finger, now: { [unowned self] in time })
    private let site = "https://shop.example.test"

    override func setUp() {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("vault-\(UUID().uuidString)")
        keeper.patience = 0.1
    }

    override func tearDown() { try? FileManager.default.removeItem(at: folder) }

    private func fixture(_ name: String) -> URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../crates/smooth-vault/tests/fixtures/\(name)").standardizedFileURL
    }

    private func hex(_ s: String) -> Data {
        let c = Array(s.filter { !$0.isWhitespace })
        return Data(stride(from: 0, to: c.count, by: 2).map { UInt8(String(c[$0 ... $0 + 1]), radix: 16)! })
    }

    private func said(_ body: () throws -> Void) -> String {
        do { try body(); return "nothing" } catch { return error.localizedDescription }
    }

    private func add(_ title: String, _ username: String, _ password: String, site: String? = nil, seed: String? = nil) throws {
        var l = VaultLogin.new(now: time)
        l.title = title; l.username = username; l.password = password; l.origins = [site ?? self.site]
        l.totp = try seed.map(VaultTotp.parse)
        try keeper.save(l)
    }

    private func pair() throws { try keeper.connect(key, code: VaultCrypto.pairingCode(for: key), name: "Chrome") }
    private var key: Data { browser.publicKey.x963Representation }

    private func fill(agent: String = "ivy", origin: String? = nil, wants: [String] = ["username", "password"], login: String? = nil, key: Data? = nil, around: String? = nil) throws -> [String: String] {
        var p: [String: Any] = ["origin": origin ?? site, "ticket": "ticket-0123456789", "key": (key ?? self.key).base64EncodedString(), "wants": wants]
        p["login"] = login
        p["around"] = around
        let out = try keeper.handle("vault.fill", agent: agent, p) as! [String: Any]
        XCTAssertEqual(Set(out.keys), ["login", "parcel"])
        return try opened(out["parcel"] as! [String: String])
    }

    /// What `vault.js` does with it.
    private func opened(_ parcel: [String: String]) throws -> [String: String] {
        let from = Data(base64Encoded: parcel["from"]!)!, data = Data(base64Encoded: parcel["data"]!)!
        let key = try browser.sharedSecretFromKeyAgreement(with: .init(x963Representation: from))
            .hkdfDerivedSymmetricKey(using: SHA256.self, salt: from + self.key, sharedInfo: Data("smooth-vault/fill/1".utf8), outputByteCount: 32)
        let box = try AES.GCM.SealedBox(nonce: .init(data: Data(base64Encoded: parcel["iv"]!)!), ciphertext: data.dropLast(16), tag: data.suffix(16))
        return try JSONSerialization.jsonObject(with: AES.GCM.open(box, using: key)) as! [String: String]
    }

    private func question() -> VaultKeeper.Question {
        let shown = expectation(for: NSPredicate { [keeper] _, _ in keeper.question != nil }, evaluatedWith: nil)
        wait(for: [shown], timeout: 5)
        return keeper.question!
    }

    // MARK: the format

    func testTheCipherIsTheStandardOne() throws {
        // draft-irtf-cfrg-xchacha-03, 2.2.1 and A.3.1.
        XCTAssertEqual(VaultCrypto.hChaCha20(key: Data(0 ..< 32), nonce: hex("000000090000004a0000000031415927")),
                       hex("82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc"))
    }

    func testItReadsAVaultThatThMade() throws {
        let files = VaultFiles(folder: fixture("th"))
        let key = try SymmetricKey(data: hex(String(contentsOf: fixture("th").appendingPathComponent("key.txt"), encoding: .utf8)))
        try files.verify(key, files.meta())
        let l = files.logins(key: key)
        XCTAssertEqual(l.map(\.title), ["Test Shop"], "the card is left alone")
        XCTAssertEqual(l[0].password, "not a real pässword")
        XCTAssertEqual(l[0].totp?.code(at: Date(timeIntervalSince1970: 59)), "94287082")
        XCTAssertTrue(said { _ = try files.key(recoveryCode: VaultCrypto.newRecoveryCode()) }.contains("passphrase"))
    }

    func testARecoveryCodeOpensTheVaultHoweverItWasCopied() throws {
        let files = VaultFiles(folder: folder)
        let made = try files.create()
        XCTAssertEqual(made.code.count, 39)
        for copied in [made.code, made.code.lowercased(), made.code.replacingOccurrences(of: "-", with: " ") + "\n"] {
            XCTAssertEqual(try files.key(recoveryCode: copied), made.key)
        }
        XCTAssertThrowsError(try files.key(recoveryCode: VaultCrypto.newRecoveryCode()))
        XCTAssertThrowsError(try files.key(recoveryCode: "short"))
        XCTAssertThrowsError(try files.create(), "one is there")
        let mode = try FileManager.default.attributesOfItem(atPath: folder.appendingPathComponent("vault.toml").path)[.posixPermissions] as? Int
        XCTAssertEqual(mode, 0o600)
    }

    func testAChangedOrMovedFileDoesNotOpen() throws {
        let files = VaultFiles(folder: folder), made = try files.create()
        var a = VaultLogin.new(), b = VaultLogin.new()
        a.title = "A"; a.origins = ["a.test"]; a.password = "secret-a"
        b.title = "B"; b.origins = ["b.test"]; b.password = "secret-b"
        try files.save(a, key: made.key)
        try files.save(b, key: made.key)
        let at = { (l: VaultLogin) in self.folder.appendingPathComponent("items/\(l.id).enc") }
        let blob = try Data(contentsOf: at(a))
        XCTAssertNil(blob.range(of: Data("secret-a".utf8)))
        try FileManager.default.removeItem(at: at(b))
        try blob.write(to: at(b))
        XCTAssertThrowsError(try files.login(b.id, key: made.key))
        for i in [0, 6, 40, blob.count - 1] {
            var bad = blob
            bad[i] ^= 1
            try bad.write(to: at(a))
            XCTAssertThrowsError(try files.login(a.id, key: made.key), "byte \(i)")
        }
        XCTAssertThrowsError(try files.login("../vault", key: made.key))
        XCTAssertTrue(files.logins(key: made.key).isEmpty)
    }

    func testSitesAreExact() {
        for (typed, want) in ["github.com": "https://github.com", " HTTPS://GitHub.com/login?x=@y ": "https://github.com", "https://a.test:443": "https://a.test",
                              "https://a.test:8443/": "https://a.test:8443", "http://localhost:3000": "http://localhost:3000", "http://127.0.0.1": "http://127.0.0.1", "https://xn--mnchen-3ya.de": "https://xn--mnchen-3ya.de"] {
            XCTAssertEqual(try VaultOrigin.parse(typed), want)
        }
        for bad in ["", "http://github.com", "https://github.com@evil.test", "https://github.com\\@evil.test", "https://münchen.de", "https://127.1", "https://0x7f.1", "https://2130706433",
                    "https://a..b", "https://-a.test", "https://a.test:0", "https://a.test:99999", "https://a.test:80x", "file:///etc", "javascript:alert(1)", "https://a%2eb", "https://a.test\nhttps://b.test", "http://localhost.evil.test"] {
            XCTAssertThrowsError(try VaultOrigin.parse(bad), bad)
        }
    }

    func testCodesFollowTheStandard() throws {
        // RFC 6238, appendix B.
        let ascii = "12345678901234567890"
        func b32(_ s: String) -> String {
            let bits = s.utf8.map { String(repeating: "0", count: 8 - String($0, radix: 2).count) + String($0, radix: 2) }.joined()
            let a = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"), c = Array(bits + String(repeating: "0", count: (5 - bits.count % 5) % 5))
            return String(stride(from: 0, to: c.count, by: 5).map { a[Int(String(c[$0 ..< $0 + 5]), radix: 2)!] })
        }
        for (alg, seed, t, want) in [("SHA1", ascii, 1_111_111_109.0, "07081804"), ("SHA256", ascii + "123456789012", 59, "46119246"),
                                     ("SHA512", String(String(repeating: "1234567890", count: 7).prefix(64)), 20_000_000_000, "47863826")] {
            let totp = try VaultTotp.parse("otpauth://totp/x?secret=\(b32(seed))&algorithm=\(alg)&digits=8")
            XCTAssertEqual(totp.code(at: Date(timeIntervalSince1970: t)), want)
        }
        XCTAssertEqual(try VaultTotp.parse("gezd gnbv-gy3t qojq").seed, "GEZDGNBVGY3TQOJQ")
        for bad in ["", "not base32!", "A", "otpauth://hotp/x?secret=GEZDGNBV", "otpauth://totp/x", "otpauth://totp/x?secret=GEZDGNBV&digits=2", "otpauth://totp/x?secret=GEZDGNBV&period=0"] {
            XCTAssertThrowsError(try VaultTotp.parse(bad), bad)
        }
    }

    // MARK: agents

    func testNothingIsFilledUntilThePersonSaysYesThenForAnHour() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        try pair()
        XCTAssertTrue(said { _ = try fill() }.contains("hasn't answered yet"))
        let q = question()
        XCTAssertEqual(q.agent, "ivy")
        guard case let .fill(offered) = q.kind else { return XCTFail() }
        XCTAssertEqual(offered.map(\.username), ["ada"])

        finger.isYes = false
        XCTAssertThrowsError(try keeper.approve(q, offered[0]))
        XCTAssertThrowsError(try fill(), "a cancelled finger is no yes")

        finger.isYes = true
        try keeper.approve(q, offered[0])
        XCTAssertEqual(finger.asked.last, "sign ivy in to shop.example.test as ada")
        XCTAssertEqual(try fill(), ["ticket": "ticket-0123456789", "origin": site, "username": "ada", "password": "hunter2"])
        XCTAssertEqual(try fill(wants: ["username"])["password"], nil, "only what the page asks for")
        XCTAssertNil(try fill(around: site)["around"])
        XCTAssertEqual(try fill(around: "https://evil.test")["around"], "https://evil.test", "the browser checks what was asked")
        XCTAssertThrowsError(try fill(agent: "sam"), "another agent asks for itself")
        time += 3601
        XCTAssertThrowsError(try fill())
    }

    func testAPageOnAnotherSiteGetsNothing() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        try pair()
        for evil in ["https://shop.example.test.evil.test", "https://evil.test", "https://shop.example.test:8443", "https://www.shop.example.test"] {
            XCTAssertTrue(said { _ = try fill(origin: evil) }.contains("has no login"), evil)
        }
        for odd in ["https://shop.example.test/", "HTTPS://shop.example.test", "http://shop.example.test", "null", ""] {
            XCTAssertThrowsError(try fill(origin: odd), odd)
        }
        XCTAssertNil(keeper.question, "the person isn't even asked")
        // Nor by saying yes to a login from another site.
        let other = VaultSummary(id: "x", title: "Bank", username: "ada", origins: ["https://bank.test"], hasCode: false)
        let q = VaultKeeper.Question(agent: "ivy", origin: site, kind: .fill([other]))
        XCTAssertThrowsError(try keeper.approve(q, other))
    }

    func testAnUnknownBrowserGetsNothingUntilItsCodeIsTyped() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        XCTAssertThrowsError(try fill())
        XCTAssertEqual(question().kind, .browser(key))
        let wrong = VaultCrypto.pairingCode(for: P256.KeyAgreement.PrivateKey().publicKey.x963Representation)
        XCTAssertThrowsError(try keeper.connect(key, code: wrong, name: "Chrome"))
        finger.isYes = false
        XCTAssertThrowsError(try pair(), "the code alone is not enough: an agent could type it")
        XCTAssertNil(box.read("browsers"))
        finger.isYes = true
        try pair()
        XCTAssertTrue(said { _ = try fill() }.contains("hasn't answered"))
        XCTAssertThrowsError(try fill(key: Data(repeating: 4, count: 65)))
    }

    func testNoHoldsAWhileAndLockingTheMacEndsEveryYes() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        try pair()
        XCTAssertThrowsError(try fill())
        keeper.refuse(question())
        XCTAssertTrue(said { _ = try fill() }.contains("said no"))
        time += 601
        XCTAssertTrue(said { _ = try fill() }.contains("hasn't answered"))
        let q = question()
        guard case let .fill(l) = q.kind else { return XCTFail() }
        try keeper.approve(q, l[0])
        XCTAssertNoThrow(try fill())
        keeper.lockUp()
        XCTAssertThrowsError(try fill())
    }

    func testAChangedLoginIsAskedAboutAgain() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        try pair()
        XCTAssertThrowsError(try fill())
        let q = question()
        guard case let .fill(l) = q.kind else { return XCTFail() }
        try keeper.approve(q, l[0])
        var changed = try keeper.read(l[0].id, title: "Test Shop")
        changed.password = "correct horse"
        try keeper.save(changed)
        XCTAssertThrowsError(try fill())
    }

    func testCodesAreFilledOnlyWhereThereAreAny() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        try pair()
        XCTAssertTrue(said { _ = try fill(wants: ["code"]) }.contains("no sign-in codes"))
        try add("Second", "bob", "pw", seed: "GEZDGNBVGY3TQOJQ")
        XCTAssertThrowsError(try fill(wants: ["code"]))
        let q = question()
        guard case let .fill(l) = q.kind else { return XCTFail() }
        XCTAssertEqual(l.map(\.username), ["bob"])
        try keeper.approve(q, l[0])
        XCTAssertEqual(try fill(wants: ["code"])["code"]?.count, 6)
    }

    func testAListTellsOnlyWhatIsForThatSiteAndNeverASecret() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2", seed: "GEZDGNBVGY3TQOJQ")
        try add("Bank", "ada-bank", "hunter3", site: "https://bank.test")
        let out = try JSONSerialization.data(withJSONObject: keeper.handle("vault.list", agent: "ivy", ["site": "shop.example.test"]))
        let text = String(decoding: out, as: UTF8.self)
        XCTAssertTrue(text.contains("ada"))
        for hidden in ["hunter", "bank", "GEZD"] { XCTAssertFalse(text.contains(hidden)) }
        XCTAssertThrowsError(try keeper.handle("vault.list", agent: "ivy", [:]), "not everything at once")
        for method in ["vault.read", "vault.save", "vault.key", "vault.export", "vault.approve", "vault.connect"] {
            XCTAssertThrowsError(try keeper.handle(method, agent: "ivy", ["site": site]))
        }
        for name in box.things.keys where !name.hasPrefix("key/") {
            XCTAssertFalse(String(decoding: box.things[name]!, as: UTF8.self).contains("hunter"), name)
        }
    }

    func testEveryUseIsWrittenDownWithoutTheSecret() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        try pair()
        XCTAssertThrowsError(try fill())
        let q = question()
        guard case let .fill(l) = q.kind else { return XCTFail() }
        try keeper.approve(q, l[0])
        _ = try fill()
        let uses = try JSONDecoder().decode([VaultKeeper.Use].self, from: XCTUnwrap(box.read("uses")))
        XCTAssertEqual(uses.map(\.what), [["username", "password"]])
        XCTAssertEqual(uses.map(\.agent), ["ivy"])
    }

    func testAnotherVaultPutInItsPlaceDoesNotOpen() throws {
        _ = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        try FileManager.default.removeItem(at: folder)
        _ = try VaultFiles(folder: folder).create()
        XCTAssertTrue(said { _ = try fill() }.contains("closed on this Mac"))
        XCTAssertThrowsError(try add("X", "x", "x"))
    }

    func testTheRecoveryCodeBringsBackTheVaultOnANewMac() throws {
        let code = try keeper.create()
        try add("Test Shop", "ada", "hunter2")
        box.things = [:]
        XCTAssertThrowsError(try keeper.read("x", title: "x"))
        try keeper.recover(code: code)
        let out = try keeper.handle("vault.list", agent: "ivy", ["site": site]) as! [String: Any]
        XCTAssertEqual((out["logins"] as? [[String: Any]])?.count, 1)
    }

    /// `scripts/chrome-vault-smoke.mjs` holds the extension to the same code.
    func testThePairingCodeIsTheExtensionsToo() {
        XCTAssertEqual(VaultCrypto.pairingCode(for: Data(repeating: 7, count: 65)), "8EMD-5M80")
    }
}
