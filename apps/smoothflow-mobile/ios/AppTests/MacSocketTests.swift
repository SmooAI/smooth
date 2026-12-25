@testable import SmoothFlow
import XCTest

final class MacSocketTests: XCTestCase {
    func testWaitsLongerEachTimeUpToHalfAMinute() {
        let longest = (0 ..< 8).map { MacSocket.backoff(attempt: $0) { $0.upperBound } }
        XCTAssertEqual(longest, [1, 2, 4, 8, 16, 30, 30, 30])
        XCTAssertEqual(MacSocket.backoff(attempt: 3) { $0.lowerBound }, 0)
        XCTAssertEqual(MacSocket.backoff(attempt: -1) { $0.upperBound }, 1)
    }

    /// Nobody listens there: it says so, and dials again until closed.
    func testDialsAgainUntilClosed() async throws {
        let socket = MacSocket(url: URL(string: "ws://127.0.0.1:9/ws")!)
        var drops = 0
        for await event in await socket.connect() {
            guard case .disconnected = event else { continue }
            drops += 1
            if drops == 2 { await socket.close() }
        }
        XCTAssertEqual(drops, 2)
    }
}
