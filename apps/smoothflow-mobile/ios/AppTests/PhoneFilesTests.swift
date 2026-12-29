import UIKit
import XCTest
@testable import SmoothFlow

@MainActor
final class PhoneFilesTests: XCTestCase {
    /// What the Mac was given, and how it answers.
    private final class Mac {
        var pieces: [[String: JSONValue]] = []
        var answer: (Int) throws -> Void = { _ in }
        func take(_ what: String, _ with: JSONValue) throws -> Data {
            XCTAssertEqual(what, "attach")
            guard case let .object(o) = with, case let .string(name)? = o["name"] else { throw CancellationError() }
            try answer(pieces.count)
            pieces.append(o)
            return Data((o["done"] == .bool(true) ? #"{"path":"/m/\#(name)"}"# : #"{"at":1}"#).utf8)
        }
        var bytes: Data {
            pieces.reduce(into: Data()) { all, p in if case let .string(d)? = p["data"] { all += Data(base64Encoded: d) ?? Data() } }
        }
    }

    private func settled(_ files: PhoneFiles) async {
        for _ in 0 ..< 500 where files.isSending || files.items.isEmpty { try? await Task.sleep(for: .milliseconds(10)) }
    }

    func testAFileGoesInPiecesAndItsPathIntoTheMessage() async {
        let mac = Mac(), files = PhoneFiles(piece: 4) { try mac.take($0, $1) }
        XCTAssertTrue(files.canGo(with: "words"))
        XCTAssertFalse(files.canGo(with: ""))
        files.add(Data("0123456789".utf8), name: "a.txt")
        XCTAssertFalse(files.canGo(with: "words"), "it is not there yet")
        await settled(files)
        XCTAssertEqual(mac.pieces.map { $0["at"] }, [.number(0), .number(4), .number(8)])
        XCTAssertEqual(mac.pieces.map { $0["done"] }, [.bool(false), .bool(false), .bool(true)])
        XCTAssertEqual(Set(mac.pieces.map { "\($0["id"]!)" }).count, 1)
        XCTAssertEqual(mac.bytes, Data("0123456789".utf8))
        XCTAssertTrue(files.canGo(with: ""), "a file alone will do")
        XCTAssertEqual(files.message("Look at this"), "Look at this\n/m/a.txt")
        XCTAssertEqual(files.message("", separator: " "), "/m/a.txt")
        files.clear()
        XCTAssertEqual(files.message("x"), "x")
    }

    func testWhatWentWrongIsSaidAndItCanBeTriedAgain() async {
        let mac = Mac(), files = PhoneFiles(piece: 4, patience: .zero) { try mac.take($0, $1) }
        mac.answer = { if $0 == 1 { throw CancellationError() } }
        files.add(Data("01234567".utf8), name: "a.txt")
        await settled(files)
        XCTAssertEqual(files.items[0].state, .failed("The connection to your Mac was lost."))
        XCTAssertFalse(files.canGo(with: "words"), "the message would miss it")
        mac.answer = { _ in throw BoardStore.Refusal(text: "Is its disk full?") }
        files.retry(files.items[0].id)
        await settled(files)
        XCTAssertEqual(files.items[0].state, .failed("Is its disk full?"))
        mac.answer = { _ in }
        mac.pieces = []
        files.retry(files.items[0].id)
        await settled(files)
        XCTAssertEqual(mac.bytes, Data("01234567".utf8), "from the start again")
        XCTAssertEqual(files.items[0].state, .sent(path: "/m/a.txt"))
        files.add(Data(), name: "empty")
        XCTAssertFalse(files.canRetry(files.items[1]))
        files.remove(files.items[1].id)
        XCTAssertTrue(files.isReady)
    }

    func testALostConnectionOnlyRepeatsThePieceItLost() async {
        let mac = Mac(), files = PhoneFiles(piece: 4, patience: .seconds(20)) { try mac.take($0, $1) }
        var losses = 2
        mac.answer = { if $0 == 1, losses > 0 { losses -= 1; throw CancellationError() } }
        files.add(Data("0123456789".utf8), name: "a.txt")
        await settled(files)
        XCTAssertEqual(files.items[0].state, .sent(path: "/m/a.txt"))
        XCTAssertEqual(losses, 0)
        XCTAssertEqual(mac.pieces.map { $0["at"] }, [.number(0), .number(4), .number(8)])
    }

    func testASlowPhoneIsNotToldThatItsMacIsOld() {
        let piece = FlowClient.limit("attach", .object([:]))
        XCTAssertEqual(piece.seconds, 180)
        XCTAssertTrue(piece.tooLate is CancellationError)
        XCTAssertEqual(FlowClient.limit("card", .object([:])).tooLate as? BoardStore.Refusal, BoardStore.tooOld)
        XCTAssertEqual(FlowClient.limit("start", .object(["clone": .string("x")])).seconds, 310)
    }

    private func picture(_ size: CGSize) -> UIImage {
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        return UIGraphicsImageRenderer(size: size, format: format).image { UIColor.red.setFill(); $0.fill(CGRect(origin: .zero, size: size)) }
    }

    func testAgentsGetPicturesTheyCanRead() throws {
        let png = try XCTUnwrap(picture(CGSize(width: 40, height: 30)).pngData())
        let kept = try XCTUnwrap(Photo.forAgents(png))
        XCTAssertEqual([kept.type, "\(kept.data == png)"], ["png", "true"], "a screenshot stays as it is")
        let big = try XCTUnwrap(Photo.forAgents(try XCTUnwrap(picture(CGSize(width: 4000, height: 1000)).pngData())))
        XCTAssertEqual(big.type, "jpg")
        XCTAssertEqual(try XCTUnwrap(UIImage(data: big.data)).size, CGSize(width: 3000, height: 750))
        let heic = try XCTUnwrap(picture(CGSize(width: 64, height: 64)).heicData())
        let read = try XCTUnwrap(Photo.forAgents(heic))
        XCTAssertEqual(read.type, "jpg")
        XCTAssertEqual(try XCTUnwrap(UIImage(data: read.data)).size.width, 64)
        XCTAssertNil(Photo.forAgents(Data("no picture".utf8)))
    }

    func testAPhotoIsNamedForWhatItBecame() async throws {
        let mac = Mac(), files = PhoneFiles { try mac.take($0, $1) }
        await files.add(photo: try XCTUnwrap(picture(CGSize(width: 64, height: 64)).heicData()), name: "IMG_1.HEIC")
        await files.add(photo: Data("x".utf8), name: "broken")
        XCTAssertEqual(["Photo-07.59.12", "IMG_1.HEIC", "a.b.png"].map(Photo.stem), ["Photo-07.59.12", "IMG_1", "a.b"])
        await settled(files)
        XCTAssertEqual(files.items.map(\.name), ["IMG_1.jpg", "broken"])
        XCTAssertNotNil(files.items[0].picture)
        XCTAssertEqual(files.paths, ["/m/IMG_1.jpg"])
        XCTAssertFalse(files.isReady)
    }

    func testAFileFromTheFilesAppIsReadAndAPictureThereIsAPicture() async throws {
        let mac = Mac(), files = PhoneFiles { try mac.take($0, $1) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try Data("hi".utf8).write(to: dir.appendingPathComponent("notes.md"))
        try XCTUnwrap(picture(CGSize(width: 8, height: 8)).heicData()).write(to: dir.appendingPathComponent("p.heic"))
        await files.add(file: dir.appendingPathComponent("notes.md"))
        await files.add(file: dir.appendingPathComponent("p.heic"))
        await files.add(file: dir.appendingPathComponent("gone"))
        await settled(files)
        XCTAssertEqual(files.items.map(\.name), ["notes.md", "p.jpg", "gone"])
        XCTAssertEqual(files.paths.count, 2)
    }
}
