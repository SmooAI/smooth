@testable import SmoothFlow
import XCTest

/// macOS's permission service can stop answering. The app froze at launch with
/// no window when it did (2026-12-28), because the check ran on the main thread.
@MainActor
final class PermissionsStuckTests: XCTestCase {
    private final class Count: @unchecked Sendable {
        private let lock = NSLock()
        private var n = 0
        func add() { lock.withLock { n += 1 } }
        var value: Int { lock.withLock { n } }
    }

    func testAStuckCheckHoldsNeitherTheAppNorMoreThanOneThread() async throws {
        let gate = DispatchSemaphore(value: 0)
        let runs = Count()
        let onMain = Count()
        let permissions = Permissions(slowChecks: {
            if Thread.isMainThread { onMain.add() } else {
                runs.add()
                gate.wait()
            }
            return [.fullDiskAccess: .granted]
        })

        for _ in 0 ..< 5 { permissions.refresh() }
        try await until { runs.value == 1 }
        XCTAssertEqual(onMain.value, 0)
        XCTAssertNil(permissions.status[.fullDiskAccess])

        // Answers at last: shown, and checked once more for the asks in between.
        gate.signal()
        try await until { permissions.status[.fullDiskAccess] == .granted && runs.value == 2 }
        gate.signal()
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(runs.value, 2)
    }

    private func until(_ done: () -> Bool) async throws {
        for _ in 0 ..< 500 where !done() { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(done())
    }
}
