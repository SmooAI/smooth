@testable import SmoothFlow
import XCTest

@MainActor
final class PermissionCardTests: XCTestCase {
    private let screen = NSRect(x: 0, y: 0, width: 1440, height: 875)

    func testItSitsUnderTheWindowAndNeverLeavesTheScreen() {
        let size = PermissionCard.size
        XCTAssertEqual(PermissionCard.place(under: NSRect(x: 400, y: 300, width: 700, height: 500), on: [screen]),
                       NSPoint(x: 750 - size.width / 2, y: 300 - size.height - 10))
        // No room below: over the window's lower edge.
        XCTAssertEqual(PermissionCard.place(under: NSRect(x: 400, y: 40, width: 700, height: 800), on: [screen]).y, 52)
        // Half off the side.
        XCTAssertEqual(PermissionCard.place(under: NSRect(x: 1200, y: 300, width: 700, height: 500), on: [screen]).x, 1440 - size.width - 8)
    }

    func testItUsesTheDisplayTheWindowIsOn() {
        let second = NSRect(x: 1440, y: -200, width: 1920, height: 1080)
        let p = PermissionCard.place(under: NSRect(x: 2000, y: 100, width: 700, height: 500), on: [screen, second])
        XCTAssertEqual(p.y, 100 - PermissionCard.size.height - 10)
        XCTAssertGreaterThan(p.x, 1440)
    }

    func testItFindsTheSettingsWindowAmongOthers() {
        func window(_ pid: Int32, _ w: Int, _ h: Int, layer: Int = 0) -> [String: Any] {
            [kCGWindowOwnerPID as String: pid, kCGWindowLayer as String: layer, kCGWindowBounds as String: ["X": 100, "Y": 50, "Width": w, "Height": h]]
        }
        let all = [window(1, 1400, 800), window(7, 2000, 900, layer: 25), window(7, 320, 210), window(7, 700, 500)]
        XCTAssertEqual(PermissionCard.largest(all, of: [7], mainHeight: 900), NSRect(x: 100, y: 350, width: 700, height: 500))
        XCTAssertNil(PermissionCard.largest(all, of: [8], mainHeight: 900))
    }

    func testTheGuardIsWhatIsAddedForAppsAndTheScreen() {
        XCTAssertEqual(PermissionKind.useApps.holder.name, "SmoothFlow Guard")
        XCTAssertEqual(PermissionKind.seeScreen.holder.url, GuardLink.bundle)
        XCTAssertEqual(PermissionKind.fullDiskAccess.holder.url, Bundle.main.bundleURL)
        XCTAssertEqual(Permissions.tooMuch(apps: true, screen: false), [.useApps])
        XCTAssertEqual(Permissions.tooMuch(apps: false, screen: true), [.seeScreen])
    }

    func testNewerMacOSTakesNoDropInSomeLists() {
        let old = OperatingSystemVersion(majorVersion: 26, minorVersion: 4, patchVersion: 0)
        let new = OperatingSystemVersion(majorVersion: 27, minorVersion: 3, patchVersion: 0)
        XCTAssertTrue(PermissionKind.seeScreen.takesDrop(on: old))
        XCTAssertFalse(PermissionKind.seeScreen.takesDrop(on: new))
        XCTAssertFalse(PermissionKind.fullDiskAccess.takesDrop(on: new))
        XCTAssertTrue(PermissionKind.useApps.takesDrop(on: new))
    }
}
