@testable import SmoothFlow
import XCTest

@MainActor
final class LoginItemTests: XCTestCase {
    private final class Mac: @unchecked Sendable {
        private let lock = NSLock()
        private var now = LoginItem.State.off, asked: [Bool] = []
        var fails = false
        var state: LoginItem.State { get { lock.withLock { now } } set { lock.withLock { now = newValue } } }
        var calls: [Bool] { lock.withLock { asked } }
        func set(_ on: Bool) throws {
            XCTAssertFalse(Thread.isMainThread)
            lock.withLock { asked.append(on) }
            if fails { throw CocoaError(.featureUnsupported) }
            state = on ? .on : .off
        }
    }

    private let mac = Mac()
    private var defaults: UserDefaults!

    override func setUp() async throws {
        defaults = UserDefaults(suiteName: "login-tests")
        defaults.removePersistentDomain(forName: "login-tests")
    }

    private func item() -> LoginItem { LoginItem(system: .init(state: { [mac] in mac.state }, set: { [mac] in try mac.set($0) }), defaults: defaults) }

    func testItIsOnOnceAndANoStays() async {
        await item().decide(true, isInstalled: true)
        XCTAssertEqual(mac.state, .on)
        // Off in macOS's settings: the next start leaves it.
        mac.state = .off
        await item().decide(true, isInstalled: true)
        XCTAssertEqual(mac.calls, [true])
    }

    func testUntickedInTheSetupStaysOff() async {
        await item().decide(false, isInstalled: true)
        await item().decide(true, isInstalled: true)
        XCTAssertEqual(mac.calls, [])
    }

    func testABuildInAFolderDecidesNothing() async {
        await item().decide(true, isInstalled: false)
        XCTAssertEqual(mac.calls, [])
        XCTAssertFalse(defaults.bool(forKey: LoginItem.decidedKey))
        let home = URL(fileURLWithPath: "/Users/x")
        XCTAssertTrue(LoginItem.isInstalled(URL(fileURLWithPath: "/Applications/SmoothFlow.app"), home: home))
        XCTAssertTrue(LoginItem.isInstalled(URL(fileURLWithPath: "/Users/x/Applications/SmoothFlow.app"), home: home))
        XCTAssertFalse(LoginItem.isInstalled(URL(fileURLWithPath: "/tmp/build/SmoothFlow.app"), home: home))
    }

    func testARefusalIsShown() async {
        mac.fails = true
        let l = item()
        await l.set(true)
        XCTAssertEqual(l.state, .off)
        XCTAssertNotNil(l.problem)
        // Waiting for the person in macOS's settings is not a failure.
        mac.state = .needsApproval
        await l.set(true)
        XCTAssertEqual(l.state, .needsApproval)
        XCTAssertNil(l.problem)
    }
}
