import XCTest
@testable import SmoothFlow

final class GuardLinkTests: XCTestCase {
    /// macOS asks the outermost app about the screen, so inside SmoothFlow it would never see it.
    func testItRunsFromOutsideSmoothFlow() {
        XCTAssertFalse(GuardLink.bundle.path.contains("/SmoothFlow.app/"))
        XCTAssertTrue(GuardLink.bundle.path.hasSuffix("/\(GuardLink.id)/SmoothFlow Guard.app"))
        XCTAssertEqual(GuardLink.id, "ai.smoo.smoothflow.guard.debug", "a test build must not take the released one's permissions")
    }

    func testTheCopyIsWholeSignedAndReplacedWhenOld() throws {
        let files = FileManager.default, dir = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? files.removeItem(at: dir) }
        let from = dir.appendingPathComponent("from.app"), to = dir.appendingPathComponent("place/SmoothFlow Guard.app")
        try files.createDirectory(at: dir, withIntermediateDirectories: true)
        try files.copyItem(at: GuardLink.shipped, to: from)
        let mark = Data("0081;0;x;".utf8)
        XCTAssertEqual(mark.withUnsafeBytes { setxattr(from.path, "com.apple.quarantine", $0.baseAddress, $0.count, 0, 0) }, 0)
        try GuardLink.install(from, to: to)
        XCTAssertTrue(files.contentsEqual(atPath: from.path, andPath: to.path))
        XCTAssertLessThan(getxattr(to.path, "com.apple.quarantine", nil, 0, 0, 0), 0)
        var code: SecStaticCode?
        XCTAssertEqual(SecStaticCodeCreateWithPath(to as CFURL, [], &code), errSecSuccess)
        XCTAssertEqual(SecStaticCodeCheckValidity(try XCTUnwrap(code), SecCSFlags(rawValue: kSecCSStrictValidate), nil), errSecSuccess)

        let plist = to.appendingPathComponent("Contents/Info.plist"), extra = to.appendingPathComponent("Contents/old")
        try Data("old".utf8).write(to: plist)
        try Data().write(to: extra)
        try GuardLink.install(from, to: to)
        XCTAssertTrue(files.contentsEqual(atPath: from.path, andPath: to.path))
        XCTAssertFalse(files.fileExists(atPath: extra.path))
        XCTAssertEqual(try files.contentsOfDirectory(atPath: to.deletingLastPathComponent().path), ["SmoothFlow Guard.app"], "nothing left behind")
    }

    func testTheGuardComesWithTheAppAndSharesItsVersion() throws {
        let inside = try XCTUnwrap(Bundle(url: GuardLink.shipped), "the Guard is not in the app")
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
