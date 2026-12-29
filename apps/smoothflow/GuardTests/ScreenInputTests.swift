import Carbon.HIToolbox
import CoreImage
@testable import SmoothFlowGuard
import XCTest

final class ScreenInputTests: XCTestCase {
    private var sent: [CGEvent] = [], time = 0.0
    /// Two displays: the second one left of and above the first. Nothing here is really posted.
    private lazy var hand = ScreenInput(place: { [1: CGRect(x: 0, y: 0, width: 1000, height: 500), 2: CGRect(x: -800, y: -600, width: 800, height: 600), 0: CGRect(x: -800, y: -600, width: 1800, height: 1100)][$0] },
                                        post: { [unowned self] in sent.append($0) }, now: { [unowned self] in time })

    private func click(_ b: ScreenTalk.Button = .left) { hand.take(.button(b, isDown: true)); hand.take(.button(b, isDown: false)) }

    func testThePointerGoesWhereTheDisplayIs() {
        hand.take(.point(display: 1, at: CGPoint(x: 10, y: 20)))
        hand.take(.point(display: 2, at: CGPoint(x: 10, y: 20)))
        hand.take(.point(display: 0, at: CGPoint(x: 900, y: 700)))
        hand.take(.point(display: 1, at: CGPoint(x: 9e9, y: -5)))
        XCTAssertEqual(sent.map(\.location), [CGPoint(x: 10, y: 20), CGPoint(x: -790, y: -580), CGPoint(x: 100, y: 100), CGPoint(x: 999, y: 0)])
        XCTAssertTrue(sent.allSatisfy { $0.type == .mouseMoved })
        hand.take(.point(display: 7, at: .zero))
        hand.take(.point(display: 1, at: CGPoint(x: CGFloat.nan, y: 0)))
        XCTAssertEqual(sent.count, 4)
    }

    func testQuickClicksCountAndSlowOnesDont() {
        hand.take(.point(display: 1, at: CGPoint(x: 10, y: 20)))
        sent = []
        click()
        time = 0.1
        click()
        time = 5
        click()
        click(.right)
        XCTAssertEqual(sent.map { $0.getIntegerValueField(.mouseEventClickState) }, [1, 1, 2, 2, 1, 1, 1, 1])
        XCTAssertEqual(sent.map(\.type), [.leftMouseDown, .leftMouseUp, .leftMouseDown, .leftMouseUp, .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp])
    }

    func testAHeldButtonDragsAndIsLetGoWhenThePhoneLeaves() {
        hand.take(.point(display: 1, at: CGPoint(x: 10, y: 20)))
        hand.take(.button(.left, isDown: true))
        hand.take(.button(.left, isDown: true))
        hand.take(.point(display: 1, at: CGPoint(x: 60, y: 20)))
        hand.letGo()
        hand.letGo()
        hand.take(.button(.left, isDown: false))
        XCTAssertEqual(sent.map(\.type), [.mouseMoved, .leftMouseDown, .leftMouseDragged, .leftMouseUp])
        XCTAssertEqual(sent.last?.location, CGPoint(x: 60, y: 20))
    }

    func testNothingIsClickedBeforeThereIsAPlace() {
        click()
        XCTAssertTrue(sent.isEmpty)
    }

    func testScrollingIsKeptWithinReason() {
        hand.take(.scroll(CGSize(width: -3, height: 12)))
        hand.take(.scroll(CGSize(width: 0, height: 1e12)))
        hand.take(.scroll(CGSize(width: CGFloat.infinity, height: 0)))
        XCTAssertEqual(sent.map { $0.getIntegerValueField(.scrollWheelEventPointDeltaAxis1) }, [12, 4000])
        XCTAssertEqual(sent[0].getIntegerValueField(.scrollWheelEventPointDeltaAxis2), -3)
    }

    func testTextIsTypedAsItIs() {
        func text(_ e: CGEvent) -> String {
            var n = 0, u = [UniChar](repeating: 0, count: 8)
            e.keyboardGetUnicodeString(maxStringLength: 8, actualStringLength: &n, unicodeString: &u)
            return String(utf16CodeUnits: u, count: n)
        }
        hand.take(.type("aÉ👍🏽"))
        XCTAssertEqual(sent.filter { $0.type == .keyDown }.map(text), ["a", "É", "👍🏽"])
        XCTAssertEqual(sent.count, 6)
        XCTAssertEqual(sent[0].flags, [])
        sent = []
        hand.take(.type("\n\t "))
        XCTAssertEqual(sent.filter { $0.type == .keyDown }.map { $0.getIntegerValueField(.keyboardEventKeycode) }, [kVK_Return, kVK_Tab, kVK_Space].map(Int64.init))
    }

    func testModifiersGoDownAndUpAroundTheKey() {
        hand.take(.key("cmd+shift+s"))
        XCTAssertEqual(sent.map { $0.getIntegerValueField(.keyboardEventKeycode) }, [kVK_Shift, kVK_Command, kVK_ANSI_S, kVK_ANSI_S, kVK_Command, kVK_Shift].map(Int64.init))
        XCTAssertTrue(sent[2].flags.contains([.maskCommand, .maskShift]))
        XCTAssertFalse(sent[5].flags.contains(.maskShift))
        sent = []
        hand.take(.key("nonsense"))
        XCTAssertTrue(sent.isEmpty)
    }

    /// The top left of what is asked for has to be the top left of the picture.
    func testSeveralDisplaysMakeOnePicture() throws {
        func filled(_ w: Int, _ h: Int, _ c: CIColor) throws -> CVPixelBuffer {
            var p: CVPixelBuffer?
            CVPixelBufferCreate(nil, w, h, kCVPixelFormatType_32BGRA, [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary, &p)
            let made = try XCTUnwrap(p)
            CIContext().render(CIImage(color: c).cropped(to: CGRect(x: 0, y: 0, width: w, height: h)), to: made)
            return made
        }
        // Red top left with two pixels a point, green right and lower.
        let parts = try [(filled(200, 100, .red), CGRect(x: 0, y: 0, width: 100, height: 50)), (filled(100, 100, .green), CGRect(x: 100, y: 50, width: 100, height: 100))]
        let i = ScreenCapture.image(parts.map { (picture: $0.0, place: $0.1) }, of: CGRect(x: 0, y: 0, width: 200, height: 150), size: CGSize(width: 400, height: 300))
        let picture = try XCTUnwrap(CIContext().createCGImage(i, from: CGRect(x: 0, y: 0, width: 400, height: 300)))
        let seen = NSBitmapImageRep(cgImage: picture)
        func at(_ x: Int, _ y: Int) -> [Bool] { let c = seen.colorAt(x: x, y: y)!; return [c.redComponent > 0.5, c.greenComponent > 0.3] }
        XCTAssertEqual(at(20, 20), [true, false])
        XCTAssertEqual(at(380, 280), [false, true])
        XCTAssertEqual(at(380, 20), [false, false], "no display there")
        XCTAssertEqual(at(20, 280), [false, false], "no display there")
    }
}
