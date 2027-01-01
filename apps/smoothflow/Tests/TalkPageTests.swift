@testable import SmoothFlow
import SwiftUI
import XCTest

@MainActor
final class TalkPageTests: XCTestCase {
    private func page(_ items: [(Int, String)], question: Bool = false) -> Data {
        let items = items.map { #"{"id":"\#($0.0)","by":"agent","text":"\#($0.1)"}"# }.joined(separator: ",")
        let asks = question ? #","question":{"id":"q","text":"Which?","options":["One\nmore","Two\nmore","Three\nmore","Four\nmore"],"takes_words":false}"# : ""
        return Data(#"{"items":[\#(items)],"from":0,"to":\#(question ? 101 : 100),"is_start":false,"is_working":true,"can_type":true\#(asks)}"#.utf8)
    }

    func testAQuestionComesIntoSight() async throws {
        guard #available(macOS 15, *) else { throw XCTSkip("nothing tells where it is scrolled to") }
        let who = Agent(name: "ada", harness: "codex", isLive: true, isWorking: true, needsYou: false, ago: "now", summary: "", hasTerminal: true)
        var next = page((0 ..< 30).map { ($0, "line \($0)") })
        let talking = Talking(agent: "ada") { what, _ in what == "say" ? Data("{}".utf8) : next } words: { _ in nil }
        let store = BoardStore()
        let view = NSHostingView(rootView: TalkPage(talking: talking, job: Job(who: who), actions: BoardActions(store: store, open: { _ in }, showNew: { _ in })))
        let window = NSWindow(contentRect: NSRect(x: -5000, y: -5000, width: 360, height: 500), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        func isAtEnd() -> Bool {
            view.layoutSubtreeIfNeeded()
            guard let s = Self.scrolls(in: view).max(by: { $0.frame.height < $1.frame.height }), let all = s.documentView, all.frame.height > 600 else { return false }
            return s.documentVisibleRect.maxY >= all.frame.height - 20
        }
        func wait(_ why: String) async throws {
            for _ in 0 ..< 100 where !isAtEnd() { try await Task.sleep(for: .milliseconds(50)) }
            XCTAssertTrue(isAtEnd(), why)
        }
        try await wait("it opens at the end")
        // Scrolling there for what was sent is what made it lose the end.
        next = page([])
        let went = await talking.say("go on")
        XCTAssertTrue(went)
        try await Task.sleep(for: .milliseconds(300))
        next = page([], question: true)
        await talking.read()
        XCTAssertNotNil(talking.question)
        try await Task.sleep(for: .milliseconds(200))
        try await wait("it follows")
    }

    private static func scrolls(in v: NSView) -> [NSScrollView] { (v as? NSScrollView).map { [$0] } ?? v.subviews.flatMap(scrolls) }
}
