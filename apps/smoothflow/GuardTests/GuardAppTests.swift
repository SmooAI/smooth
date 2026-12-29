import XCTest
@testable import SmoothFlowGuard

final class GuardAppTests: XCTestCase {
    /// Opened by itself, by anyone, it has no owner and quits.
    func testItBelongsOnlyToTheSmoothFlowItIsACopyFrom() throws {
        let files = FileManager.default, dir = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? files.removeItem(at: dir) }
        func make(_ at: URL, _ program: String) throws {
            let bin = at.appendingPathComponent("Contents/MacOS")
            try files.createDirectory(at: bin, withIntermediateDirectories: true)
            try Data(program.utf8).write(to: bin.appendingPathComponent("SmoothFlow Guard"))
        }
        let app = dir.appendingPathComponent("SmoothFlow.app"), copy = dir.appendingPathComponent("copy/SmoothFlow Guard.app")
        try make(copy, "one")
        XCTAssertFalse(GuardDelegate.ships(copy, in: app))
        try make(app.appendingPathComponent("Contents/Helpers/SmoothFlow Guard.app"), "one")
        XCTAssertTrue(GuardDelegate.ships(copy, in: app))
        try make(copy, "two")
        XCTAssertFalse(GuardDelegate.ships(copy, in: app), "left from another version")
        XCTAssertNil(GuardDelegate.owner(of: copy, among: NSWorkspace.shared.runningApplications))
    }

    func testItAsksForNothingThatWouldLetOthersIn() {
        XCTAssertEqual(Bundle.main.object(forInfoDictionaryKey: "LSUIElement") as? Bool, true)
        XCTAssertNotNil(Bundle.main.url(forResource: "SmoothFlow", withExtension: "icns"))
    }
}
