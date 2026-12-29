@testable import SmoothFlow
import XCTest

/// A notification says only that something waits. What it opens is decided here (SMOODEV-4340).
@MainActor
final class PushTests: XCTestCase {
    private func env() -> FlowEnvironment { FlowEnvironment(store: FlowSettingsStore(defaults: UserDefaults(suiteName: "push-\(UUID().uuidString)")!)) }

    func testATapOpensWhatItIsAbout() {
        let e = env()
        e.open(notification: URL(string: "smoothflow://home")!)
        XCTAssertNil(e.pendingSessionId)
        XCTAssertFalse(e.pendingMac)
        e.open(notification: URL(string: "smoothflow://session/s1")!)
        XCTAssertEqual(e.pendingSessionId, "s1")
        XCTAssertFalse(e.pendingMac)
        e.open(notification: URL(string: "https://mac")!)
        XCTAssertFalse(e.pendingMac)
        e.open(notification: URL(string: "smoothflow://mac")!)
        XCTAssertTrue(e.pendingMac)
    }

    func testTheAddressIsWrittenTheWayAppleTakesIt() {
        let e = env()
        FlowEnvironment.current = e
        AppDelegate().application(.shared, didRegisterForRemoteNotificationsWithDeviceToken: Data([0, 10, 255]))
        XCTAssertEqual(e.pushToken, "000aff")
    }

    func testWithoutAMacNothingIsSaidAndNothingBreaks() async {
        let client = FlowClient(env: env(), screens: MemoryPairingBacking())
        await client.register("00ff")
        await client.register(nil)
        XCTAssertNotEqual(client.store.connection, .connected)
    }
}
