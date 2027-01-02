import XCTest
@testable import SmoothFlow

/// Undocking moves the window from a plain monitor to a Retina screen, or back.
@MainActor
final class TerminalScaleTests: XCTestCase {
    private final class Window: NSWindow {
        var scale: CGFloat = 1
        override var backingScaleFactor: CGFloat { scale }
    }

    func testTheTextKeepsItsSizeWhenTheScreenChanges() throws {
        let window = Window(contentRect: NSRect(x: 0, y: 0, width: 800, height: 600), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        let view = TerminalSurfaceView(sessionId: "scale")
        try XCTSkipIf(view.surface == nil, "no Ghostty here")
        window.contentView = view
        for scale: CGFloat in [2, 1, 2] {
            window.scale = scale
            view.viewDidChangeBackingProperties()
            // Ghostty draws this many pixels per point; a layer that believes
            // another number shows them too large (and blurred) or too small.
            XCTAssertEqual(view.layer?.contentsScale, scale, "\(type(of: view.layer as Any))")
        }
    }

    func testATabThatWasAwayCatchesUp() throws {
        let window = Window(contentRect: NSRect(x: 0, y: 0, width: 800, height: 600), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        let view = TerminalSurfaceView(sessionId: "scale-away")
        try XCTSkipIf(view.surface == nil, "no Ghostty here")
        window.contentView?.addSubview(view)
        XCTAssertEqual(view.layer?.contentsScale, 1)
        view.removeFromSuperview()
        window.scale = 2
        NotificationCenter.default.post(name: NSApplication.didChangeScreenParametersNotification, object: nil)
        window.contentView?.addSubview(view)
        XCTAssertEqual(view.layer?.contentsScale, 2)
    }
}
