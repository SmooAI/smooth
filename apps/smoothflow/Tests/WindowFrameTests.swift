import XCTest
@testable import SmoothFlow

@MainActor
final class WindowFrameTests: XCTestCase {
    private let usual = NSRect(x: 60, y: 120, width: 1320, height: 820)

    func testAWindowThatFitsStaysWhereItIs() {
        XCTAssertEqual(MainWindowController.fitted(usual, in: NSRect(x: 0, y: 0, width: 1920, height: 1055)), usual)
    }

    func testASmallScreenGetsAWindowOfItsOwnSize() {
        let screen = NSRect(x: 0, y: 0, width: 1024, height: 743)
        XCTAssertEqual(MainWindowController.fitted(usual, in: screen), screen)
    }

    func testAWindowFromAnotherScreenComesBack() {
        let screen = NSRect(x: 0, y: 40, width: 1728, height: 1000)
        XCTAssertEqual(MainWindowController.fitted(usual.offsetBy(dx: 3000, dy: -900), in: screen), NSRect(x: 408, y: 40, width: 1320, height: 820))
        XCTAssertEqual(MainWindowController.fitted(usual.offsetBy(dx: -3000, dy: 900), in: screen), NSRect(x: 0, y: 220, width: 1320, height: 820))
    }
}
