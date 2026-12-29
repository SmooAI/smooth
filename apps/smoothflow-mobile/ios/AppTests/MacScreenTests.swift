@testable import SmoothFlow
import XCTest

@MainActor
final class MacScreenTests: XCTestCase {
    /// A whole picture from the Guard's encoder, as it travels.
    private func whole() throws -> ScreenTalk.Picture {
        let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../../mock/board/screen.bin")
        guard case let .picture(p) = try ScreenTalk.message(Data(contentsOf: file)) else { throw XCTSkip("not a picture") }
        return p
    }

    private func screen() -> MacScreen {
        let s = MacScreen(phone: "p", mac: "m", face: PretendKey(), backing: MemoryPairingBacking()) { throw CancellationError() }
        s.resized(to: CGSize(width: 400, height: 800))
        s.began([.init(id: 1, name: "One", size: CGSize(width: 2560, height: 1440), scale: 2), .init(id: 2, name: "Two", size: CGSize(width: 1920, height: 1080), scale: 1)])
        return s
    }

    func testAPictureFromTheMacIsDecoded() async throws {
        let (pictures, go) = AsyncStream<ScreenDecoder.Shown>.makeStream()
        let d = ScreenDecoder(onShown: { go.yield($0) }, onLost: { go.finish() })
        try d.take(whole())
        var next = pictures.makeAsyncIterator()
        let s = await next.next()
        XCTAssertEqual(s?.number, 1)
        XCTAssertEqual(s.map { CGSize(width: CVPixelBufferGetWidth($0.pixels), height: CVPixelBufferGetHeight($0.pixels)) }, CGSize(width: 1920, height: 1080))
        XCTAssertEqual(s?.rect, CGRect(x: 0, y: 0, width: 1920, height: 1080))
    }

    /// It came before the view did, and a Mac where nothing moves sends no other.
    func testAnEarlyPictureIsStillShown() throws {
        let s = screen()
        var pixels: CVPixelBuffer?
        CVPixelBufferCreate(nil, 64, 64, kCVPixelFormatType_32BGRA, nil, &pixels)
        try s.show(.init(number: 7, display: 1, rect: .zero, pixels: XCTUnwrap(pixels)))
        var got: UInt32?
        s.onPicture = { got = $0.number }
        XCTAssertEqual(got, 7)
    }

    func testADamagedPictureAsksForAWholeOne() async throws {
        let (lost, go) = AsyncStream<Void>.makeStream()
        let d = ScreenDecoder(onShown: { _ in }, onLost: { go.yield() })
        var p = try whole()
        p.parameters = [Data([1, 2, 3])]
        d.take(p)
        var next = lost.makeAsyncIterator()
        let one: Void? = await next.next()
        XCTAssertNotNil(one)
    }

    func testItGoesAfterThePointerUntilItIsMovedByHand() {
        let s = screen()
        func run(_ frames: Int) { for i in 0 ..< frames { s.tick(seconds: 1 / 60, now: Double(i), scale: 3, isPinching: false) } }
        s.moved(1, CGPoint(x: 2500, y: 1400))
        run(120)
        XCTAssertTrue(s.window!.rect.contains(CGPoint(x: 2500, y: 1400)))
        s.follows = false
        let there = s.window
        s.moved(1, CGPoint(x: 10, y: 10))
        run(120)
        XCTAssertEqual(s.window, there)
    }

    func testThePointerOnAnotherDisplayTakesItAlong() {
        let s = screen()
        s.moved(2, CGPoint(x: 5, y: 5))
        XCTAssertEqual(s.display?.id, 2)
        s.follows = false
        s.moved(1, CGPoint(x: 5, y: 5))
        XCTAssertEqual(s.display?.id, 2)
        XCTAssertNil(s.pointer, "it isn't on what is shown")
    }

    private func usable() -> (MacScreen, () -> [ScreenTalk.FromPhone]) {
        final class Said { var all: [ScreenTalk.FromPhone] = [] }
        let s = MacScreen(phone: "p", mac: "m", face: PretendKey(), backing: MemoryPairingBacking()) { throw CancellationError() }, said = Said()
        s.onSay = { m in if case .look = m { return }; said.all.append(m) }
        s.resized(to: CGSize(width: 400, height: 800))
        s.began(ScreenTalk.choices([.init(id: 5, name: "One", size: CGSize(width: 2560, height: 1440), scale: 2, origin: .zero, takesInput: true),
                                    .init(id: 6, name: "Two", size: CGSize(width: 1920, height: 1080), scale: 1, origin: CGPoint(x: 2560, y: 0), takesInput: true)]))
        return (s, { said.all })
    }

    func testAllDisplaysShowFirstAndThePointerStaysInTheMiddle() {
        let (s, said) = usable()
        XCTAssertEqual(s.display?.id, ScreenTalk.everything)
        s.moved(5, CGPoint(x: 1, y: 1))
        XCTAssertEqual(s.display?.id, ScreenTalk.everything, "a word from before the Mac knew what is shown")
        s.moved(0, CGPoint(x: 1000, y: 700))
        for i in 0 ..< 200 { s.tick(seconds: 1 / 60, now: Double(i) / 60, scale: 3, isPinching: false) }
        XCTAssertEqual(s.window?.inView(CGPoint(x: 1000, y: 700)), CGPoint(x: 200, y: 400))
        // The finger's way, at once.
        s.move(by: CGSize(width: 50, height: -20), speed: 0)
        s.tick(seconds: 1 / 60, now: 10, scale: 3, isPinching: false)
        XCTAssertEqual(s.pointer, CGPoint(x: 1050, y: 680))
        XCTAssertEqual(s.window?.inView(CGPoint(x: 1050, y: 680)), CGPoint(x: 200, y: 400))
        XCTAssertEqual(said(), [.point(display: 0, at: CGPoint(x: 1050, y: 680))])
    }

    func testAnOldWordFromTheMacDoesntPullThePointerBack() {
        let (s, _) = usable()
        s.moved(0, CGPoint(x: 1000, y: 700))
        s.move(by: CGSize(width: 100, height: 0), speed: 0)
        s.tick(seconds: 1 / 60, now: 10, scale: 3, isPinching: false)
        s.moved(0, CGPoint(x: 1020, y: 700))
        s.tick(seconds: 1 / 60, now: 10.1, scale: 3, isPinching: false)
        XCTAssertEqual(s.pointer, CGPoint(x: 1100, y: 700))
        // In the end it is where the Mac has it.
        s.tick(seconds: 1 / 60, now: 12, scale: 3, isPinching: false)
        XCTAssertEqual(s.pointer, CGPoint(x: 1020, y: 700))
        s.moved(0, CGPoint(x: 30, y: 40))
        XCTAssertEqual(s.pointer, CGPoint(x: 30, y: 40))
    }

    func testAClickIsWhereThePointerIsShown() {
        let (s, said) = usable()
        s.moved(0, CGPoint(x: 1000, y: 700))
        s.move(by: CGSize(width: 10, height: 0), speed: 0)
        s.click(.right)
        XCTAssertEqual(said(), [.point(display: 0, at: CGPoint(x: 1010, y: 700)), .button(.right, isDown: true), .button(.right, isDown: false)])
    }

    func testAFlingScrollsOnAndEnds() {
        let (s, said) = usable()
        s.scroll(by: CGSize(width: 0, height: 10.5))
        s.tick(seconds: 1 / 60, now: 1, scale: 3, isPinching: false)
        XCTAssertEqual(said(), [.scroll(CGSize(width: 0, height: 10))])
        s.fling(CGSize(width: 0, height: 1000))
        for i in 0 ..< 300 { s.tick(seconds: 1 / 60, now: 2 + Double(i) / 60, scale: 3, isPinching: false) }
        let far = said().reduce(0) { n, m in if case let .scroll(d) = m { n + d.height } else { n } }
        XCTAssertEqual(far, 290, accuracy: 25)
        let count = said().count
        s.tick(seconds: 1 / 60, now: 20, scale: 3, isPinching: false)
        XCTAssertEqual(said().count, count)
    }

    func testAMacThatOnlyShowsIsNotUsed() {
        let s = screen()
        var said: [ScreenTalk.FromPhone] = []
        s.onSay = { said.append($0) }
        s.click()
        s.type("secret")
        s.key("return")
        XCTAssertEqual(said, [])
    }

    func testTheKeyboardDoesntMakeItSmaller() {
        let (s, _) = usable()
        s.window?.pinch(to: 0, around: .zero)
        let zoom = s.window?.zoom
        s.resized(to: CGSize(width: 400, height: 90))
        s.resized(to: CGSize(width: 400, height: 800))
        XCTAssertEqual(s.window?.zoom, zoom)
    }

    func testARotatedPhoneKeepsItsPlace() {
        let s = screen()
        s.follows = false
        s.window?.drag(by: CGSize(width: -300, height: 0))
        let before = s.window!
        s.resized(to: CGSize(width: 800, height: 400))
        XCTAssertEqual(s.window?.zoom, before.zoom)
        XCTAssertEqual(s.window!.center.x, before.center.x, accuracy: 1)
    }

    func testARotatedPhoneStillShowsAllOfIt() {
        let s = screen()
        s.window?.pinch(to: 0, around: .zero)
        for v in [CGSize(width: 800, height: 400), CGSize(width: 400, height: 800)] {
            s.resized(to: v)
            XCTAssertEqual(s.window?.zoom, s.window?.whole)
        }
    }

    func testWithoutTheMacItSaysSo() async throws {
        let s = MacScreen(phone: "p", mac: "m", face: PretendKey(), backing: MemoryPairingBacking()) { throw BoardStore.Refusal(text: "Not now.") }
        s.open()
        for _ in 0 ..< 200 where s.state == .connecting { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(s.state, .ended("Not now."))
    }
}
