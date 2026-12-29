@testable import SmoothFlow
import XCTest

/// Pairing on the phone (SMOODEV-3141): the Keychain-backed store, the deep
/// link, and — when a mock flow server is running (`SMOOTHFLOW_MOCK_URL` +
/// `SMOOTHFLOW_MOCK_PAIR_LINK`, forwarded by `TEST_RUNNER_…`) — the full path:
/// pair, open the encrypted session, exchange sealed frames.
@MainActor
final class PairingTests: XCTestCase {
    func testPairingStoreRoundTripsUpsertsAndRemoves() async {
        let backing = MemoryPairingBacking()
        let store = PairingStore(backing: backing)
        await store.removeAll()
        let empty = await store.load()
        XCTAssertTrue(empty.isEmpty)
        let a = FlowPairing(daemonDevice: "daemon-a", daemonLabel: "A", key: Data(repeating: 1, count: 32), phonePublicKey: Data(repeating: 2, count: 32))
        await store.upsert(a)
        await store.upsert(FlowPairing(daemonDevice: "daemon-b", daemonLabel: "B", key: Data(repeating: 3, count: 32), phonePublicKey: Data()))
        let two = await store.load()
        XCTAssertEqual(two.map { $0.daemonDevice }, ["daemon-a", "daemon-b"])
        let aBack = await store.pairing(for: "daemon-a")
        XCTAssertEqual(aBack?.key, Data(repeating: 1, count: 32))
        // Re-pairing rotates in place.
        await store.upsert(FlowPairing(daemonDevice: "daemon-a", daemonLabel: "A2", key: Data(repeating: 9, count: 32), phonePublicKey: Data()))
        let rotated = await store.load()
        XCTAssertEqual(rotated.count, 2)
        let a2 = await store.pairing(for: "daemon-a")
        XCTAssertEqual(a2?.daemonLabel, "A2")
        await store.remove("daemon-a")
        let gone = await store.pairing(for: "daemon-a")
        XCTAssertNil(gone)
        // Survives a fresh instance over the same backing (it's persisted JSON, not memory).
        let again = PairingStore(backing: backing)
        let reloaded = await again.load()
        XCTAssertEqual(reloaded.map { $0.daemonDevice }, ["daemon-b"])
        await again.removeAll()
    }

    /// The real backing. An unsigned test host (CODE_SIGNING_ALLOWED=NO, as in
    /// CI) has no Keychain, so this only asserts when a write is visible.
    func testKeychainBackingPersistsWhenAvailable() async throws {
        let backing = KeychainPairingBacking(service: "ai.smoo.smoothflow.pairings.tests")
        await backing.clear()
        await backing.write("probe")
        let fresh = KeychainPairingBacking(service: "ai.smoo.smoothflow.pairings.tests")
        guard let back = try? await fresh.read() else { throw XCTSkip("Keychain unavailable to this (unsigned) test host") }
        XCTAssertEqual(back, "probe")
        await backing.clear()
        let cleared = try await KeychainPairingBacking(service: "ai.smoo.smoothflow.pairings.tests").read()
        XCTAssertNil(cleared)
    }

    private actor LockedBacking: PairingBacking {
        struct Locked: Error {}
        var saved: String?
        var locked = true
        init(_ saved: String?) { self.saved = saved }
        func unlock() { locked = false }
        func read() throws -> String? {
            if locked { throw Locked() }
            return saved
        }
        func write(_ json: String) { saved = json }
        func clear() { saved = nil }
    }

    private func paired(address: URL? = URL(string: "https://studio.tail1.ts.net:8447")) -> FlowPairing {
        var p = FlowPairing(daemonDevice: "daemon-a", daemonLabel: "studio", key: Data(repeating: 1, count: 32), phonePublicKey: Data())
        p.address = address
        p.phoneDevice = "phone-old"
        return p
    }

    private func client(_ backing: PairingBacking) -> (FlowClient, FlowEnvironment) {
        let name = "ai.smoo.smoothflow.tests.\(UUID().uuidString)"
        let env = FlowEnvironment(store: FlowSettingsStore(defaults: UserDefaults(suiteName: name)!))
        env.settings.useMock = false
        return (FlowClient(env: env, pairingStore: PairingStore(backing: backing)), env)
    }

    private func settle(_ done: () -> Bool) async {
        for _ in 0 ..< 200 where !done() { try? await Task.sleep(for: .milliseconds(10)) }
    }

    func testAPhoneThatLostItsSettingsGoesBackToItsMac() async throws {
        let json = try String(decoding: JSONEncoder().encode([paired()]), as: UTF8.self)
        let backing = MemoryPairingBacking()
        await backing.write(json)
        let (client, env) = client(backing)
        client.reconnect()
        await settle { env.settings.tailnetMac != nil }
        XCTAssertEqual(env.settings.tailnetMac, TailnetMac(device: "daemon-a", address: paired().address!))
        XCTAssertEqual(env.settings.deviceId, "phone-old", "the Mac knows it by that name")
    }

    func testALockedPhoneDoesNotForgetItsMac() async throws {
        let json = try String(decoding: JSONEncoder().encode([paired()]), as: UTF8.self)
        let backing = LockedBacking(json)
        let (client, env) = client(backing)
        client.reconnect()
        await settle { client.store.connection == .offline(FlowClient.locked) }
        XCTAssertEqual(client.store.connection, .offline(FlowClient.locked))
        await backing.unlock()
        client.reconnect()
        await settle { env.settings.tailnetMac != nil }
        XCTAssertEqual(env.settings.tailnetMac?.device, "daemon-a")
    }

    func testAPairingFromBeforeStillReadsAndAsksForTheCode() async throws {
        let old = try JSONEncoder().encode([paired(address: nil)])
        let backing = MemoryPairingBacking()
        await backing.write(String(decoding: old, as: UTF8.self))
        let (client, env) = client(backing)
        client.reconnect()
        await settle { if case .offline = client.store.connection { true } else { false } }
        XCTAssertEqual(client.store.connection, .offline("Scan the code on your Mac: Settings, Phones."))
        XCTAssertNil(env.settings.tailnetMac)
    }

    func testDeepLinkRecognisesPairingLinks() {
        let good = URL(string: "smoothflow://pair?v=1&p=1a2b3c4d&d=daemon-0123456789ab&k=hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo&c=EDJUdpi63P4BI0VniavN7w&l=smoo-hub")!
        XCTAssertEqual(PairingDeepLink.link(from: good)?.daemonDevice, "daemon-0123456789ab")
        XCTAssertNil(PairingDeepLink.link(from: URL(string: "smoothflow://session/fs-1")!))
        XCTAssertNil(PairingDeepLink.link(from: URL(string: "smoothflow://pair?v=2&p=x")!))
        XCTAssertNil(FlowDeepLink.sessionId(from: good))
    }

    /// Live: pair with the mock over its bare WebSocket, then prove the session
    /// is sealed by round-tripping a snapshot. Needs `node mock/server.mjs` and
    /// the link it prints. Skipped otherwise.
    func testPairsWithTheMockAndSpeaksCiphertext() async throws {
        let envv = ProcessInfo.processInfo.environment
        guard let mockURL = envv["SMOOTHFLOW_MOCK_URL"], let linkText = envv["SMOOTHFLOW_MOCK_PAIR_LINK"] else {
            throw XCTSkip("set SMOOTHFLOW_MOCK_URL + SMOOTHFLOW_MOCK_PAIR_LINK (from `node mock/server.mjs`) to run")
        }
        let defaults = UserDefaults(suiteName: "pairing-live-tests")!
        defaults.removePersistentDomain(forName: "pairing-live-tests")
        let env = FlowEnvironment(store: FlowSettingsStore(defaults: defaults))
        env.settings.useMock = true
        env.settings.mockURL = mockURL
        let store = PairingStore(backing: MemoryPairingBacking())
        await store.removeAll()
        let client = FlowClient(env: env, pairingStore: store)
        client.reconnect()
        try await eventually("connected + hello") { if case .connected = client.store.connection { return !client.store.sessions.isEmpty } else { return false } }
        XCTAssertFalse(client.encrypted)

        client.beginPairing(try PairingLink.parse(linkText))
        try await eventually("paired") { client.pairings.count == 1 && client.pendingPairing == nil }
        XCTAssertTrue(client.pairingMessage?.hasPrefix("Paired") == true, client.pairingMessage ?? "nil")
        try await eventually("session open") { client.encrypted }
        XCTAssertEqual(env.settings.mockDaemonDevice, client.pairings[0].daemonDevice)

        // A sealed request → a sealed reply the store can only have seen decrypted.
        client.snapshot(sessionId: "fs-d3e842aa")
        try await eventually("screen") { client.store.screens["fs-d3e842aa"] != nil }

        // Reconnect: the pairing is found again and the session re-opens.
        client.reconnect()
        try await eventually("re-opened") { client.encrypted && !client.store.sessions.isEmpty }
        await store.removeAll()
    }

    /// Its screen goes too, so that a Mac that was set up again can be allowed anew.
    func testForgettingAMacForgetsItsScreenAndWhatWasSaidAboutIt() async throws {
        let screens = MemoryPairingBacking()
        let known = MacScreen.Known(mac: Data([1]), blob: Data([2]), key: Data([3]))
        await screens.write(String(decoding: try JSONEncoder().encode(["daemon-a": known, "daemon-b": known]), as: UTF8.self))
        let client = FlowClient(env: fresh("pairing-screen-tests"), pairingStore: PairingStore(backing: MemoryPairingBacking()), screens: screens)
        client.pairingMessage = "Paired with studio."
        client.unpair("daemon-a")
        XCTAssertNil(client.pairingMessage)
        for _ in 0 ..< 100 where await screens.read()?.contains("daemon-a") == true { try await Task.sleep(for: .milliseconds(20)) }
        let left = try JSONDecoder().decode([String: MacScreen.Known].self, from: Data(await screens.read()!.utf8))
        XCTAssertEqual(left, ["daemon-b": known])
    }

    func testTheNameInALinkIsShownShortAndClean() throws {
        func name(_ l: String) throws -> String {
            try PairingLink.parse("smoothflow://pair?v=1&p=x&d=daemon-1&k=hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo&c=EDJUdpi63P4BI0VniavN7w&l=\(l)").shownName
        }
        XCTAssertEqual(try name("studio"), "studio")
        XCTAssertEqual(try name(""), "a Mac")
        XCTAssertEqual(try name("a%E2%80%AEb%0Ac"), "abc")
        XCTAssertEqual(try name(String(repeating: "x", count: 99)).count, 40)
    }

    func testATailnetMacIsDialledAtItsPhoneSocket() {
        let mac = TailnetMac(device: "daemon-a", address: URL(string: "https://studio.example.ts.net:8443")!)
        XCTAssertEqual(mac.socket?.absoluteString, "wss://studio.example.ts.net:8443/api/flow/phone")
        XCTAssertEqual(TailnetMac(device: "d", address: URL(string: "http://127.0.0.1:4977")!).socket?.absoluteString, "ws://127.0.0.1:4977/api/flow/phone")
    }

    /// Settings from before the tailnet still load.
    func testOldSettingsStillLoad() throws {
        let old = #"{"deviceId":"phone-1","useMock":false,"mockURL":"ws://localhost:8787/ws"}"#
        let settings = try JSONDecoder().decode(FlowSettings.self, from: Data(old.utf8))
        XCTAssertEqual(settings.deviceId, "phone-1")
        XCTAssertNil(settings.tailnetMac)
    }

    /// Without the pairing's key there is no point in dialling, and nothing readable is sent.
    func testAMacWithoutItsPairingIsForgotten() async throws {
        let env = fresh("pairing-forgotten-tests")
        let client = FlowClient(env: env, pairingStore: PairingStore(backing: MemoryPairingBacking()))
        client.useTailnet(TailnetMac(device: "daemon-a", address: URL(string: "http://127.0.0.1:9")!))
        XCTAssertFalse(env.settings.useMock)
        XCTAssertEqual(env.settings.tailnetMac?.device, "daemon-a")
        client.unpair("daemon-a")
        try await eventually("forgotten") { env.settings.tailnetMac == nil }
        guard case .offline = client.store.connection else { return XCTFail("still dialling") }
    }

    /// Live, against a real daemon: `th flow pair --json` prints the link, and
    /// `SMOOTHFLOW_DIRECT` says where that daemon listens (`http://127.0.0.1:<port>`).
    func testPairsWithADaemonAtItsOwnAddress() async throws {
        let envv = ProcessInfo.processInfo.environment
        guard let raw = envv["SMOOTHFLOW_PAIR_LINK"], let at = envv["SMOOTHFLOW_DIRECT"].flatMap(URL.init(string:)) else {
            throw XCTSkip("set SMOOTHFLOW_PAIR_LINK + SMOOTHFLOW_DIRECT to run")
        }
        let env = fresh("pairing-direct-tests")
        var link = try PairingLink.parse(raw)
        link.direct = at
        let store = PairingStore(backing: MemoryPairingBacking())
        let client = FlowClient(env: env, pairingStore: store)
        client.beginPairing(link)
        try await eventually("paired and sealed") { client.encrypted && !client.isPairing }
        XCTAssertEqual(env.settings.tailnetMac, TailnetMac(device: link.daemonDevice, address: at))
        try await eventually("the Mac's hello") { client.store.daemon != nil }

        // The projects come over the same socket; `th` needs a moment for them.
        let projects = Task { await client.board.follow() }
        try await eventually("projects", timeout: 40) { client.board.board != nil }
        projects.cancel()
        // Every pearl there is, in one sealed frame.
        let pearls = try await client.board.graph().get().pearls.count
        print("read \(pearls) pearls")

        // A new launch finds its way back without the link.
        client.reconnect()
        XCTAssertFalse(client.encrypted)
        try await eventually("back") { client.encrypted && client.store.connection == .connected }

        // The same link a second time: the code is spent. Back to the Mac we had.
        client.beginPairing(link)
        try await eventually("refused") { client.pairingMessage?.hasPrefix("Pairing failed") == true }
        try await eventually("back again") { client.encrypted }
    }

    private func fresh(_ name: String) -> FlowEnvironment {
        let defaults = UserDefaults(suiteName: name)!
        defaults.removePersistentDomain(forName: name)
        return FlowEnvironment(store: FlowSettingsStore(defaults: defaults))
    }

    private func eventually(_ what: String, timeout: TimeInterval = 10, _ cond: @MainActor () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if cond() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("timed out waiting for \(what)")
    }
}
