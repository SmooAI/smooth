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
