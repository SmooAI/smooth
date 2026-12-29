@testable import SmoothFlowGuard
import XCTest

final class ScreenTalkTests: XCTestCase {
    func testMessagesArriveAsSent() throws {
        let whole = ScreenTalk.Picture(number: 7, display: 3, rect: CGRect(x: 10, y: 20.5, width: 300, height: 600), parameters: [Data([1, 2]), Data(), Data([3])], data: Data([9, 8, 7]))
        var next = whole
        next.parameters = []
        XCTAssertTrue(whole.isWhole)
        XCTAssertFalse(next.isWhole)
        for m: ScreenTalk.Message in [.picture(whole), .picture(next), .said(.asking), .said(.pointer(display: 1, at: CGPoint(x: 5, y: 6))), .said(.ended("bye")),
                                      .said(.displays([.init(id: 1, name: "Studio Display", size: CGSize(width: 2560, height: 1440), scale: 2)]))] {
            XCTAssertEqual(try ScreenTalk.message(ScreenTalk.bytes(m)), m)
        }
    }

    func testDamagedMessagesAreRefused() throws {
        let p = ScreenTalk.Picture(number: 7, display: 3, rect: .zero, parameters: [Data([1, 2])], data: Data())
        let d = try ScreenTalk.bytes(.picture(p))
        for n in 0 ..< d.count { XCTAssertThrowsError(try ScreenTalk.message(d.prefix(n)), "\(n) bytes") }
        XCTAssertThrowsError(try ScreenTalk.message(Data([9, 1])))
        var bad = d
        bad.replaceSubrange(9 ..< 13, with: [0x7F, 0xC0, 0, 0])
        XCTAssertThrowsError(try ScreenTalk.message(bad), "not a number")
    }

    func testAPhoneGetsNoMoreThanTheDisplay() {
        let size = CGSize(width: 1000, height: 500), all = CGRect(origin: .zero, size: size)
        func rect(_ r: CGRect) -> CGRect { ScreenTalk.bounded(.init(display: 1, rect: r, width: 100, height: 100), on: size).rect }
        XCTAssertEqual(rect(CGRect(x: 900, y: 400, width: 200, height: 200)), CGRect(x: 900, y: 400, width: 100, height: 100))
        for r in [CGRect(x: 5000, y: 0, width: 10, height: 10), .zero, .infinite, CGRect(x: CGFloat.nan, y: 0, width: 9, height: 9)] { XCTAssertEqual(rect(r), all) }
        let huge = ScreenTalk.bounded(.init(display: 1, rect: all, width: 1_000_000, height: -5), on: size)
        XCTAssertEqual([huge.width, huge.height], [4096, 64])
        XCTAssertEqual(ScreenTalk.bounded(.init(display: 1, rect: all, width: 101, height: 301), on: size).width, 100)
    }

    func testWhatAPhoneSaysArrivesAsSent() throws {
        for m: ScreenTalk.FromPhone in [.point(display: 0, at: CGPoint(x: 1.5, y: 2)), .button(.middle, isDown: true), .scroll(CGSize(width: 1, height: -2)), .type("é\n"), .key("cmd+c")] {
            XCTAssertEqual(try JSONDecoder().decode(ScreenTalk.FromPhone.self, from: JSONEncoder().encode(m)), m)
        }
        // From a Mac before 0.2.28.
        let old = try JSONDecoder().decode(ScreenTalk.Display.self, from: Data(#"{"id":1,"name":"One","size":[10,20],"scale":2}"#.utf8))
        XCTAssertNil(old.takesInput)
    }

    private let small = ScreenTalk.Display(id: 5, name: "Small", size: CGSize(width: 1000, height: 600), scale: 2, origin: CGPoint(x: 1500, y: -600), takesInput: true)
    private let large = ScreenTalk.Display(id: 6, name: "Large", size: CGSize(width: 2000, height: 1000), scale: 1, origin: .zero, takesInput: true)

    func testAllDisplaysComeFirstAndKeepTheirPlaces() {
        let all = ScreenTalk.choices([large, small])
        XCTAssertEqual(all.map(\.id), [ScreenTalk.everything, 6, 5])
        XCTAssertEqual(all[0].size, CGSize(width: 2500, height: 1600))
        XCTAssertEqual(all[0].scale, 2)
        XCTAssertEqual(all[0].takesInput, true)
        XCTAssertEqual(all[1].origin, CGPoint(x: 0, y: 600))
        XCTAssertEqual(all[2].origin, CGPoint(x: 1500, y: 0))
        XCTAssertEqual(ScreenTalk.choices([small]).map(\.id), [5])
        XCTAssertEqual(ScreenTalk.choices([]), [])
    }

    func testThePointerStaysWhereADisplayIs() {
        let all = ScreenTalk.choices([large, small])
        XCTAssertEqual(ScreenTalk.kept(CGPoint(x: 1600, y: 100), on: 0, of: all), CGPoint(x: 1600, y: 100))
        XCTAssertEqual(ScreenTalk.kept(CGPoint(x: 300, y: 500), on: 0, of: all), CGPoint(x: 300, y: 600), "above the large one is nothing")
        XCTAssertEqual(ScreenTalk.kept(CGPoint(x: -5, y: 9000), on: 5, of: all), CGPoint(x: 0, y: 599))
    }

    func testThePointerIsHeldInTheMiddleUntilTheEdge() {
        var w = ScreenWindow(display: big, view: phone)
        let p = CGPoint(x: 1200, y: 900)
        w.jump(to: w.holding(p))
        XCTAssertEqual(w.inView(p), CGPoint(x: 200, y: 400))
        XCTAssertEqual(w.holding(CGPoint(x: 0, y: 900)), CGPoint(x: 200, y: 900))
    }

    private let phone = CGSize(width: 400, height: 800), big = CGSize(width: 3840, height: 2160)

    func testThePointerIsFollowedOnlyNearTheEdge() {
        var w = ScreenWindow(display: big, view: phone)
        XCTAssertEqual(w.zoom, 1)
        let start = w.center
        XCTAssertEqual(w.following(CGPoint(x: start.x + 100, y: start.y - 200)), start)
        let far = CGPoint(x: 3000, y: 300), goal = w.following(far)
        for _ in 0 ..< 120 { w.glide(to: goal, seconds: 1 / 60) }
        XCTAssertEqual(w.center, goal)
        XCTAssertTrue(w.rect.insetBy(dx: 50, dy: 100).contains(far), "\(w.rect)")
        XCTAssertEqual(w.following(far), goal)
    }

    func testItNeverShowsBesideTheDisplay() {
        let all = CGRect(origin: .zero, size: big)
        for p in [CGPoint.zero, CGPoint(x: 3840, y: 2160), CGPoint(x: -500, y: 9000)] {
            var w = ScreenWindow(display: big, view: phone)
            w.glide(to: w.following(p), seconds: 0.1)
            w.drag(by: CGSize(width: -p.x * 9, height: -p.y * 9))
            XCTAssertTrue(all.contains(w.rect), "\(w.rect)")
        }
        var w = ScreenWindow(display: big, view: phone)
        w.pinch(to: 0.001, around: .zero)
        XCTAssertEqual(w.zoom, w.whole)
        XCTAssertEqual(w.center, CGPoint(x: 1920, y: 1080))
        w.pinch(to: 100, around: .zero)
        XCTAssertEqual(w.zoom, ScreenWindow.most)
    }

    func testPinchingKeepsWhatIsUnderTheFingers() {
        var w = ScreenWindow(display: big, view: phone)
        let finger = CGPoint(x: 300, y: 200), before = w.onMac(finger)
        w.pinch(to: 2, around: finger)
        XCTAssertEqual(w.onMac(finger).x, before.x, accuracy: 0.01)
        XCTAssertEqual(w.inView(before).y, finger.y, accuracy: 0.01)
    }

    func testItAsksForSomeMoreThanItShows() {
        let w = ScreenWindow(display: big, view: phone), l = w.look(1, pixels: 3)
        XCTAssertTrue(l.rect.contains(w.rect))
        XCTAssertEqual(l.width, 1800)
        XCTAssertEqual(l.height, 3600)
    }
}
