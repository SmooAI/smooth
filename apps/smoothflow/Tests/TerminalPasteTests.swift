import AppKit
@testable import SmoothFlow
import XCTest

@MainActor
final class TerminalPasteTests: XCTestCase {
    private var board: NSPasteboard!
    private var folder: URL!

    override func setUp() async throws {
        board = NSPasteboard(name: .init("smoothflow-paste-test-\(UUID().uuidString)"))
        board.clearContents()
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("paste-test-\(UUID().uuidString)")
    }

    override func tearDown() async throws {
        board.releaseGlobally()
        try? FileManager.default.removeItem(at: folder)
    }

    private func picture() throws -> NSBitmapImageRep {
        try XCTUnwrap(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 3, bitsPerSample: 8, samplesPerPixel: 4,
                                       hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
    }

    func testAPictureIsSavedForThisPersonOnlyAndItsPathPasted() throws {
        let png = try XCTUnwrap(try picture().representation(using: .png, properties: [:]))
        board.setData(png, forType: .png)
        let path = try XCTUnwrap(TerminalPaste.paths(on: board, folder: folder)).replacingOccurrences(of: "\\", with: "")
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: path)), png)
        XCTAssertEqual(try FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? Int, 0o600)
    }

    func testAScreenshotToolsTIFFBecomesAPNG() throws {
        board.setData(try XCTUnwrap(try picture().tiffRepresentation), forType: .tiff)
        let path = try XCTUnwrap(TerminalPaste.paths(on: board, folder: folder)).replacingOccurrences(of: "\\", with: "")
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: path)).prefix(4), Data([0x89, 0x50, 0x4E, 0x47]))
    }

    func testTextWinsOverAPictureAndNothingIsSaved() throws {
        board.setString("a,b", forType: .string)
        board.setData(try XCTUnwrap(try picture().tiffRepresentation), forType: .tiff)
        XCTAssertNil(TerminalPaste.paths(on: board, folder: folder))
        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.path))
        board.clearContents()
        XCTAssertNil(TerminalPaste.paths(on: board, folder: folder))
    }

    func testCopiedFilesPasteTheirPathsEscaped() {
        board.writeObjects([URL(fileURLWithPath: "/tmp/My $(x) shot.png") as NSURL, URL(fileURLWithPath: "/tmp/b.png") as NSURL])
        XCTAssertEqual(TerminalPaste.paths(on: board, folder: folder), "/tmp/My\\ \\$\\(x\\)\\ shot.png /tmp/b.png")
    }

    func testFilesAndPicturesCanBeDroppedButTextCannot() throws {
        board.writeObjects([URL(fileURLWithPath: "/tmp/b.png") as NSURL])
        XCTAssertTrue(TerminalPaste.canDrop(board))
        board.clearContents()
        board.setData(try XCTUnwrap(try picture().tiffRepresentation), forType: .tiff)
        XCTAssertTrue(TerminalPaste.canDrop(board))
        board.setString("words", forType: .string)
        XCTAssertFalse(TerminalPaste.canDrop(board))
        board.clearContents()
        board.setString("words", forType: .string)
        XCTAssertFalse(TerminalPaste.canDrop(board))
    }

    func testAFileDroppedOnARealTerminalIsOnePaste() throws {
        try XCTSkipIf(GhosttyRuntime.shared.app == nil, "no ghostty app in this host")
        let surface = TerminalSurfaceView(sessionId: "drop-test")
        XCTAssertTrue(surface.registeredDraggedTypes.contains(.fileURL))
        var typed = Data()
        surface.onInput = { typed.append($0) }
        surface.feed(Data("\u{1b}[?2004h".utf8))
        board.writeObjects([URL(fileURLWithPath: "/tmp/my file.png") as NSURL])
        surface.opensFilesHere = { false }
        XCTAssertFalse(surface.drop(from: board, folder: folder), "its files are not on the other machine")
        surface.opensFilesHere = { true }
        XCTAssertTrue(surface.drop(from: board, folder: folder))
        let end = Date().addingTimeInterval(5)
        while !typed.contains(Data("\u{1b}[201~".utf8)), Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(0.02)) }
        XCTAssertEqual(String(decoding: typed, as: UTF8.self), "\u{1b}[200~/tmp/my\\ file.png\u{1b}[201~")
    }

    func testARealTerminalGetsItAsOnePaste() throws {
        try XCTSkipIf(GhosttyRuntime.shared.app == nil, "no ghostty app in this host")
        let surface = TerminalSurfaceView(sessionId: "paste-test")
        var typed = Data()
        surface.onInput = { typed.append($0) }
        surface.feed(Data("\u{1b}[?2004h".utf8))
        board.writeObjects([URL(fileURLWithPath: "/tmp/b.png") as NSURL])

        surface.opensFilesHere = { false }
        surface.paste(from: board, folder: folder)
        surface.opensFilesHere = { true }
        surface.paste(from: board, folder: folder)
        let end = Date().addingTimeInterval(5)
        while !typed.contains(Data("\u{1b}[201~".utf8)), Date() < end { RunLoop.current.run(until: Date().addingTimeInterval(0.02)) }
        XCTAssertEqual(String(decoding: typed, as: UTF8.self), "\u{1b}[200~/tmp/b.png\u{1b}[201~")
    }
}
