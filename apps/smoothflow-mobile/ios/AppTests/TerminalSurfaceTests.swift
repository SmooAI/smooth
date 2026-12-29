@testable import SmoothFlow
import UIKit
import SwiftUI
import XCTest

/// libghostty on iOS, in-process (th-a33f6a): the runtime starts, a MANUAL-IO
/// surface measures a grid inside a real window, bytes fed to it reach the VT
/// parser (read back through `read_text`), a render goes through, and teardown
/// is clean. This is the simulator-side proof of the iOS apprt — no UI
/// automation, so it is safe to run anywhere the unit tests run.
@MainActor
final class TerminalSurfaceTests: XCTestCase {
    func testConfigUsesWarmPresencePalettesWithTheBundledNerdFont() {
        let dark = GhosttyRuntime.configText(settings: TerminalSettings(), dark: true)
        XCTAssertTrue(dark.contains("background = #171513"), "warm dark ground")
        XCTAssertTrue(dark.contains("foreground = #EFEAE2"), "warm dark ink")
        XCTAssertTrue(dark.contains("cursor-color = #DB5F40"))
        XCTAssertTrue(dark.contains("palette = 15=#F7F3EC"))
        XCTAssertTrue(dark.contains("font-family = JetBrainsMono Nerd Font"))
        XCTAssertTrue(dark.contains("font-size = 11"))
        XCTAssertTrue(dark.contains("shell-integration = none"), "no PTY of ours to integrate with")
        XCTAssertTrue(GhosttyRuntime.configText(settings: TerminalSettings(size: 14.5), dark: true).contains("font-size = 14.5"))

        let light = GhosttyRuntime.configText(settings: TerminalSettings(), dark: false)
        XCTAssertTrue(light.contains("background = #F5F2EC"), "warm light ground")
        XCTAssertTrue(light.contains("foreground = #1F1B18"), "warm light ink")
        XCTAssertTrue(light.contains("cursor-color = #BE4424"))
        XCTAssertTrue(light.contains("palette = 15=#1F1B18"))
    }

    func testFontSettingsRoundTripAndClamp() {
        let d = UserDefaults(suiteName: "TerminalSurfaceTests-\(UUID().uuidString)")!
        XCTAssertNil(TerminalSettings.load(d).size)
        TerminalSettings(size: 15).save(d)
        XCTAssertEqual(TerminalSettings.load(d).size, 15)
        d.set(400.0, forKey: TerminalSettings.sizeKey)
        XCTAssertNil(TerminalSettings.load(d).size, "an out-of-range size is ignored")
        XCTAssertEqual(TerminalFont.clamp(1), TerminalFont.sizeRange.lowerBound)
        XCTAssertEqual(TerminalFont.clamp(99), TerminalFont.sizeRange.upperBound)
    }

    func testBundledNerdFontRegisters() {
        XCTAssertEqual(TerminalFont.registerBundled(), TerminalFont.bundledFiles.count, "all four JetBrainsMono Nerd Font faces ship in the app")
    }

    func testRuntimeStarts() {
        XCTAssertNotNil(GhosttyRuntime.shared.app, "libghostty failed to start: \(GhosttyRuntime.shared.failure ?? "?")")
    }

    /// The screen's text and size are read a moment after output. Leaving the terminal in
    /// between frees it, and reading it then took the whole app down.
    func testLeavingRightAfterOutputReadsNothingFreed() async throws {
        try XCTSkipIf(GhosttyRuntime.shared.app == nil, "libghostty failed to start")
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first, "no window scene")
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 600)
        window.isHidden = false
        defer { window.isHidden = true }
        for round in 0 ..< 12 {
            let view = TerminalSurfaceView(sessionId: "leaving-\(round)")
            view.frame = window.bounds
            window.addSubview(view)
            view.feed(Data("round \(round)\r\n".utf8))
            for _ in 0 ..< 100 where !view.isLive { try await Task.sleep(for: .milliseconds(10)) }
            XCTAssertTrue(view.isLive)
            view.dismantle()
            view.removeFromSuperview()
        }
        try await Task.sleep(for: .milliseconds(500))
    }

    func testSurfaceMeasuresRendersAndParsesFedBytes() async throws {
        let runtime = GhosttyRuntime.shared
        try XCTSkipIf(runtime.app == nil, "libghostty failed to start: \(runtime.failure ?? "?")")
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first, "no window scene")
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 390, height: 600)
        let view = TerminalSurfaceView(sessionId: "test-surface")
        XCTAssertNotNil(view.surface, "ghostty_surface_new returned NULL for GHOSTTY_PLATFORM_IOS + MANUAL IO")
        var grids: [(Int, Int)] = []
        var input = Data()
        var wentLive = false
        view.onGrid = { grids.append(($0, $1)) }
        view.onInput = { input.append($0) }
        view.onLive = { wentLive = true }
        view.frame = window.bounds
        window.addSubview(view)
        window.isHidden = false
        defer {
            view.dismantle()
            view.removeFromSuperview()
            window.isHidden = true
        }

        try await eventually("a grid") { !grids.isEmpty }
        let (cols, rows) = try XCTUnwrap(grids.last)
        XCTAssertGreaterThan(cols, 20, "a 390 pt wide surface fits more than 20 columns")
        XCTAssertGreaterThan(rows, 10)

        view.feed(Data("\u{1B}[H\u{1B}[2J\u{1B}[1;32mhello from flow.output\u{1B}[0m\r\nsecond line\r\n".utf8))
        try await eventually("live") { wentLive && view.isLive }
        XCTAssertEqual(view.accessibilityValue, "live")
        try await eventually("the fed text in the viewport", timeout: 5) { view.accessibilityLabel?.contains("hello from flow.output") == true }
        XCTAssertTrue(view.accessibilityLabel?.contains("second line") == true, view.accessibilityLabel ?? "nil")

        // A device-status query is answered by the terminal itself, through io_write → flow.input.
        view.feed(Data("\u{1B}[6n".utf8))
        try await eventually("a cursor-position report on io_write", timeout: 5) { String(decoding: input, as: UTF8.self).contains("R") }
        XCTAssertTrue(input.starts(with: [0x1B, 0x5B]), "CPR is ESC [ row ; col R: \(Array(input))")

        // Accessory keys leave as encoded bytes.
        input.removeAll()
        view.press(.ctrlC)
        XCTAssertEqual(Array(input), [0x03])
        view.press(.ctrl)
        XCTAssertTrue(view.ctrlLatched)
        view.insertText("d")
        XCTAssertEqual(Array(input.suffix(1)), [0x04], "the ctrl latch applies to the next character")
        XCTAssertFalse(view.ctrlLatched, "and then releases")

        // Written text goes as one paste, and Return after it.
        input.removeAll()
        view.write("fix the login")
        try await eventually("the text and Return") { input.last == 0x0D }
        XCTAssertEqual(String(decoding: input, as: UTF8.self), "fix the login\r")
        view.feed(Data("\u{1B}[?2004h".utf8))
        try await Task.sleep(for: .milliseconds(200))
        input.removeAll()
        view.write("two\nlines")
        try await eventually("the pasted text and Return") { input.last == 0x0D && input.count > 9 }
        XCTAssertEqual(String(decoding: input, as: UTF8.self), "\u{1B}[200~two\nlines\u{1B}[201~\r", "a program that knows pastes gets one")
        input.removeAll()
        view.write("")
        XCTAssertEqual(Array(input), [0x0D])

        // Resizing the view re-measures the grid.
        let before = grids.count
        view.frame = CGRect(x: 0, y: 0, width: 250, height: 400)
        view.layoutIfNeeded()
        try await eventually("a smaller grid") { grids.count > before && (grids.last?.0 ?? cols) < cols }

        // Let a few display-link frames run through render_now.
        try await Task.sleep(for: .milliseconds(300))
    }

    func testTheWritingLineKeepsReturnCtrlAndBackspaceForTheTerminal() {
        let terminal = TerminalSurfaceView(sessionId: "w1")
        defer { terminal.dismantle() }
        var input = Data()
        terminal.onInput = { input.append($0) }
        let handle = TerminalHandle()
        handle.view = terminal
        var text = "", sent: [String] = []
        let line = TerminalWriter(text: Binding(get: { text }, set: { text = $0 }), handle: handle) { sent.append(text); text = "" }
        let coordinator = line.makeCoordinator()
        let field = WriterTextView()
        field.onEmptyDelete = { terminal.deleteBackward() }
        func types(_ s: String) -> Bool { coordinator.textView(field, shouldChangeTextIn: NSRange(location: 0, length: 0), replacementText: s) }

        XCTAssertTrue(types("a"))
        field.text = "the plan"
        XCTAssertFalse(types("\n"))
        XCTAssertEqual(sent, ["the plan"])
        terminal.press(.ctrl)
        XCTAssertFalse(types("r"))
        XCTAssertEqual(Array(input), [0x12])
        field.text = ""
        field.deleteBackward()
        XCTAssertEqual(Array(input), [0x12, 0x7F])
        field.text = "ab"
        field.deleteBackward()
        XCTAssertEqual(input.count, 2, "there is text to delete here")
    }

    private func eventually(_ what: String, timeout: TimeInterval = 10, _ cond: @MainActor () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if cond() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        throw Timeout(what: what)
    }

    private struct Timeout: Error, CustomStringConvertible {
        let what: String
        var description: String { "timed out waiting for \(what)" }
    }
}
