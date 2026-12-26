@testable import SmoothFlow
import XCTest

@MainActor
final class MacFinderTests: XCTestCase {
    func testOnlyTailnetNamesBecomeMacs() {
        XCTAssertEqual(MacFinder.name(of: URL(string: "https://studio.tail1234.ts.net:8447")!), "studio")
        for bad in ["http://studio.tail1234.ts.net", "https://studio.example.com", "https://ts.net.example.com", "https://192.168.1.4"] {
            XCTAssertNil(MacFinder.name(of: URL(string: bad)!), bad)
        }
        XCTAssertEqual(MacFinder.address(in: Data(#"{"smoothflow":1,"name":"m","url":"https://m.t.ts.net"}"#.utf8))?.host(), "m.t.ts.net")
        XCTAssertNil(MacFinder.address(in: Data("hello".utf8)))
    }

    func testOnlyAddressesInsideTheTailnetCount() {
        for good in ["100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::1"] { XCTAssertTrue(MacFinder.isTailnetAddress(good), good) }
        for bad in ["100.63.0.1", "100.128.0.1", "192.168.1.4", "127.0.0.1", "8.8.8.8", "fd7a:115c:a1e1::1", "::1", "x"] {
            XCTAssertFalse(MacFinder.isTailnetAddress(bad), bad)
        }
    }

    func testAPublicNameIsNotOnTheTailnet() async {
        let isOn = await MacFinder.isOnTailnet("localhost")
        XCTAssertFalse(isOn)
    }

    func testALostConnectionIsAskedAgainOnceTheNumberWasShown() {
        let lost = URLError(.networkConnectionLost)
        XCTAssertTrue(MacFinder.isWorthAskingAgain(lost, shown: true))
        XCTAssertTrue(MacFinder.isWorthAskingAgain(NSError(domain: NSPOSIXErrorDomain, code: 57), shown: true))
        XCTAssertFalse(MacFinder.isWorthAskingAgain(lost, shown: false), "never reached the Mac")
        XCTAssertFalse(MacFinder.isWorthAskingAgain(MacFinder.Refusal(message: "The Mac said no."), shown: true))
        XCTAssertFalse(MacFinder.isWorthAskingAgain(CancellationError(), shown: true))
    }

    /// Live: a daemon with `tailscale.phones` on, whose phones screen is held open and
    /// whose Allow is clicked by the script that sets SMOOTHFLOW_NEARBY to its name.
    func testFindsAMacAsksAndPairs() async throws {
        guard let name = ProcessInfo.processInfo.environment["SMOOTHFLOW_NEARBY"] else {
            throw XCTSkip("set SMOOTHFLOW_NEARBY to run")
        }
        let defaults = UserDefaults(suiteName: "nearby-tests")!
        defaults.removePersistentDomain(forName: "nearby-tests")
        let env = FlowEnvironment(store: FlowSettingsStore(defaults: defaults))
        let client = FlowClient(env: env, pairingStore: PairingStore(backing: MemoryPairingBacking()))
        let finder = MacFinder(deviceId: { env.settings.deviceId }, onLink: client.beginPairing)
        finder.start()
        var number: String?
        for _ in 0 ..< 300 where !client.encrypted {
            if case let .searching(macs) = finder.state, let mac = macs.first(where: { $0.name == name }) { finder.ask(mac) }
            if case let .confirming(_, code) = finder.state { number = code }
            if case let .failed(why) = finder.state { return XCTFail(why) }
            try await Task.sleep(for: .milliseconds(200))
        }
        XCTAssertNotNil(number, "the number was on screen")
        XCTAssertTrue(client.encrypted)
        XCTAssertEqual(finder.state, .idle)
    }
}
