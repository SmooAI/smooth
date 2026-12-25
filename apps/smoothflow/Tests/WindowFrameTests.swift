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

    /// What a session runs can be a line of any length, and tabs can be many.
    func testNoTextWidensTheWindow() throws {
        let app = try XCTUnwrap(NSApp.delegate as? AppDelegate).app
        let center = CenterViewController(app: app)
        let bar = SurfaceTabBar()
        bar.translatesAutoresizingMaskIntoConstraints = false
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 500), styleMask: [.titled, .resizable], backing: .buffered, defer: true)
        let root = NSView()
        w.contentView = root
        center.view.translatesAutoresizingMaskIntoConstraints = false
        for v in [center.view, bar] {
            root.addSubview(v)
            NSLayoutConstraint.activate([v.leadingAnchor.constraint(equalTo: root.leadingAnchor), v.trailingAnchor.constraint(equalTo: root.trailingAnchor),
                                         v.topAnchor.constraint(equalTo: root.topAnchor)])
        }
        center.view.bottomAnchor.constraint(equalTo: root.bottomAnchor).isActive = true
        func label(_ id: String, in v: NSView) -> NSTextField? {
            if let t = v as? NSTextField, t.accessibilityIdentifier() == id { return t }
            return v.subviews.lazy.compactMap { label(id, in: $0) }.first
        }
        let path = try XCTUnwrap(label("center.path", in: center.view))
        path.stringValue = String(repeating: "/a/long/way/down --with-a-flag ", count: 40)
        bar.update(titles: (0 ..< 20).map { "a tab with quite a long name \($0)" }, active: 0)
        w.layoutIfNeeded()
        XCTAssertEqual(root.frame.width, 640)
        XCTAssertLessThan(path.frame.width, 640)
    }
}
