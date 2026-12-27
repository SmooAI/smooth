import XCTest
@testable import SmoothFlowGuard

final class GuardAppTests: XCTestCase {
    /// Opened by itself, by anyone, it has no owner and quits.
    func testItBelongsOnlyToTheSmoothFlowItLiesIn() throws {
        let apps = NSWorkspace.shared.runningApplications
        let finder = try XCTUnwrap(apps.first { $0.bundleIdentifier == "com.apple.finder" }), at = try XCTUnwrap(finder.bundleURL)
        XCTAssertEqual(GuardDelegate.owner(of: at.appendingPathComponent("Contents/Helpers/SmoothFlow Guard.app"), among: apps), finder)
        XCTAssertNil(GuardDelegate.owner(of: URL(fileURLWithPath: "/tmp/SmoothFlow Guard.app"), among: apps))
    }

    func testItAsksForNothingThatWouldLetOthersIn() {
        XCTAssertEqual(Bundle.main.object(forInfoDictionaryKey: "LSUIElement") as? Bool, true)
        XCTAssertNotNil(Bundle.main.url(forResource: "SmoothFlow", withExtension: "icns"))
    }
}
