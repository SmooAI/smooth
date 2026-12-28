@testable import SmoothFlow
import XCTest

/// "Allow Messages" used to do nothing: its script never reached Messages, so
/// macOS never asked, and the answer was forgotten when Messages was closed.
@MainActor
final class PermissionsMessagesTests: XCTestCase {
    private var defaults: UserDefaults!
    private let suite = "PermissionsMessagesTests"

    override func setUp() async throws {
        defaults = UserDefaults(suiteName: suite)
        defaults.removePersistentDomain(forName: suite)
    }

    override func tearDown() async throws { defaults.removePersistentDomain(forName: suite) }

    private func permissions(found: PermissionStatus = .unknown, answer: PermissionStatus = .unknown,
                             asked: @escaping @MainActor () -> Void = {}) -> Permissions {
        Permissions(slowChecks: { [.automation: found] }, askMessages: { await asked(); return answer }, defaults: defaults)
    }

    func testTheButtonAsksOnceAndShowsTheAnswer() async throws {
        var asks = 0
        let p = permissions(answer: .granted) { asks += 1 }
        p.request(.automation)
        p.request(.automation)
        XCTAssertTrue(p.isAskingMessages)
        try await until { !p.isAskingMessages }
        XCTAssertEqual(asks, 1)
        XCTAssertEqual(p.status[.automation], .granted)
        XCTAssertNil(p.messagesNote)
    }

    func testAYesStandsWhileMessagesIsClosed() async throws {
        let first = permissions(answer: .granted)
        first.request(.automation)
        try await until { first.status[.automation] == .granted }

        // Messages closed: macOS can't say.
        let next = permissions(found: .unknown)
        next.refresh()
        try await until { next.status[.automation] != nil }
        XCTAssertEqual(next.status[.automation], .granted)
    }

    func testSwitchingItOffInSystemSettingsWins() async throws {
        defaults.set(PermissionStatus.granted.rawValue, forKey: Permissions.messagesKey)
        let p = permissions(found: .denied)
        p.refresh()
        try await until { p.status[.automation] != nil }
        XCTAssertEqual(p.status[.automation], .denied)
        XCTAssertEqual(defaults.string(forKey: Permissions.messagesKey), "denied")
    }

    func testNoAnswerSaysSo() async throws {
        let p = permissions(answer: .unknown)
        p.request(.automation)
        try await until { !p.isAskingMessages }
        XCTAssertEqual(p.status[.automation], .unknown)
        XCTAssertNotNil(p.messagesNote)
    }

    private func until(_ done: () -> Bool) async throws {
        for _ in 0 ..< 500 where !done() { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(done())
    }
}
