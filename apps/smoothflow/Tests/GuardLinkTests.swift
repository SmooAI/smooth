import XCTest
@testable import SmoothFlow

final class GuardLinkTests: XCTestCase {
    func testTheGuardComesWithTheAppAndSharesItsVersion() throws {
        let inside = try XCTUnwrap(Bundle(url: GuardLink.bundle), "the Guard is not in the app")
        XCTAssertEqual(inside.object(forInfoDictionaryKey: "CFBundleVersion") as? String, Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String)
        // The app that starts agents must never be able to ask for these itself.
        XCTAssertNotEqual(inside.bundleIdentifier, Bundle.main.bundleIdentifier)
    }

    func testItsAnswerIsReadAndSilenceIsNotAYes() {
        let s = GuardLink.Status(["access": true, "screen": false, "always": ["com.apple.Notes"]])
        XCTAssertTrue(s.canUseApps)
        XCTAssertFalse(s.canSeeScreen)
        XCTAssertEqual(s.always, ["com.apple.Notes"])
        XCTAssertEqual(GuardLink.Status(["error": "x"]), GuardLink.Status())
        XCTAssertNil(GuardLink.exchange(Data("{}".utf8), at: "/tmp/nobody-\(UUID().uuidString).sock"))
    }
}
