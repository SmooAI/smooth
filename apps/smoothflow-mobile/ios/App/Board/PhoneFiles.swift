import Foundation
import ImageIO
import Observation
import UIKit
import UniformTypeIdentifiers

/// Photos and files of this phone on their way into a message (SMOODEV-4336). An agent runs
/// on the Mac and can only open a path there, so the Mac keeps a copy and says where.
@MainActor
@Observable
final class PhoneFiles {
    enum State: Equatable { case sending(Double), sent(path: String), failed(String) }

    struct Item: Identifiable {
        let id = UUID()
        var name: String
        var picture: UIImage?
        var state: State = .sending(0)
        fileprivate var data = Data()
    }

    private(set) var items: [Item] = []
    @ObservationIgnored private let ask: BoardStore.Ask
    @ObservationIgnored private let piece: Int
    @ObservationIgnored private let patience: Duration
    /// The Mac takes no more.
    nonisolated static let most = 100 * 1024 * 1024

    /// A piece stays below the 1 MB a Mac takes at once: it grows by a third twice on the way,
    /// as text and when it is sealed.
    /// `patience`: how long a lost connection may take to come back.
    init(piece: Int = 384 * 1024, patience: Duration = .seconds(30), ask: @escaping BoardStore.Ask) {
        self.piece = piece
        self.patience = patience
        self.ask = ask
    }

    var isSending: Bool { items.contains { if case .sending = $0.state { true } else { false } } }
    var paths: [String] { items.compactMap { if case let .sent(path) = $0.state { path } else { nil } } }
    /// Something is there to send, and nothing is missing from it.
    var isReady: Bool { !items.isEmpty && paths.count == items.count }

    /// There is something to send, and all of it is on the Mac.
    func canGo(with text: String) -> Bool { items.isEmpty ? !text.isEmpty : isReady }

    /// What the agent reads: the words, then where the files are.
    func message(_ text: String, separator: String = "\n") -> String {
        ([text].filter { !$0.isEmpty } + paths).joined(separator: separator)
    }

    func clear() { items = [] }
    func remove(_ id: UUID) { items.removeAll { $0.id == id } }

    // MARK: adding

    func add(_ data: Data, name: String, picture: UIImage? = nil) {
        var item = Item(name: name, picture: picture, data: data)
        guard !data.isEmpty, data.count <= Self.most else {
            item.state = .failed(data.isEmpty ? "It is empty." : "Up to 100 MB works.")
            item.data = Data()
            items.append(item)
            return
        }
        items.append(item)
        Task { await send(item.id) }
    }

    func add(photo data: Data, name: String) async {
        let ready = await Task.detached { Photo.forAgents(data) }.value
        guard let ready else { return fail(name, "This phone can't read that picture.") }
        add(ready.data, name: Photo.stem(name) + "." + ready.type, picture: UIImage(data: ready.small))
    }

    /// From the Files app, which lends the file for as long as this reads it.
    func add(file url: URL) async {
        let read = await Task.detached { () -> Data? in
            let lent = url.startAccessingSecurityScopedResource()
            defer { if lent { url.stopAccessingSecurityScopedResource() } }
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0
            // Too much to read only to refuse it.
            return size > PhoneFiles.most ? nil : try? Data(contentsOf: url)
        }.value
        guard let read else { return fail(url.lastPathComponent, "It can't be opened, or is over 100 MB.") }
        if UTType(filenameExtension: url.pathExtension)?.conforms(to: .image) == true, Photo.forAgents(read) != nil {
            await add(photo: read, name: url.lastPathComponent)
        } else {
            add(read, name: url.lastPathComponent)
        }
    }

    func fail(_ name: String, _ why: String) {
        items.append(Item(name: name, state: .failed(why)))
    }

    // MARK: sending

    func canRetry(_ item: Item) -> Bool { !item.data.isEmpty }

    func retry(_ id: UUID) {
        guard let i = items.firstIndex(where: { $0.id == id }), canRetry(items[i]), case .failed = items[i].state else { return }
        items[i].state = .sending(0)
        Task { await send(id) }
    }

    private struct Kept: Decodable { var path: String? }

    private func send(_ id: UUID) async {
        guard let item = items.first(where: { $0.id == id }) else { return }
        var at = 0
        do {
            while at < item.data.count {
                let end = min(at + piece, item.data.count)
                let with: [String: JSONValue] = [
                    // Short: it is part of the path in the message.
                    "id": .string(String(id.uuidString.prefix(8))), "name": .string(item.name), "at": .number(Double(at)),
                    "data": .string(item.data[at ..< end].base64EncodedString()), "done": .bool(end == item.data.count),
                ]
                let said = try JSONDecoder().decode(Kept.self, from: await deliver(with, for: id))
                // Taken out of the message meanwhile.
                guard items.contains(where: { $0.id == id }) else { return }
                at = end
                if at == item.data.count {
                    guard let path = said.path else { throw BoardStore.Refusal(text: "Your Mac didn't say where it put it.") }
                    set(id, .sent(path: path))
                } else {
                    set(id, .sending(Double(at) / Double(item.data.count)))
                }
            }
        } catch {
            set(id, .failed(BoardStore.refusal(error)?.text ?? "The connection to your Mac was lost."))
        }
    }

    /// One piece, again when the connection was lost on the way: the Mac puts a piece it has
    /// already in the same place.
    private func deliver(_ with: [String: JSONValue], for id: UUID) async throws -> Data {
        let until = ContinuousClock.now + patience
        while true {
            do {
                return try await ask("attach", .object(with))
            } catch is CancellationError {
                guard ContinuousClock.now < until, items.contains(where: { $0.id == id }) else { throw CancellationError() }
                try await Task.sleep(for: min(patience, .milliseconds(500)))
            }
        }
    }

    private func set(_ id: UUID, _ state: State) {
        guard let i = items.firstIndex(where: { $0.id == id }) else { return }
        items[i].state = state
        if case .sent = state { items[i].data = Data() }
    }
}

/// Agents read PNG, JPEG, GIF and WebP, while an iPhone takes HEIC.
enum Photo {
    /// No model sees more than this.
    static let longest = 3000
    static let largest = 5 * 1024 * 1024

    struct Ready: Sendable { var data: Data, type: String, small: Data }

    static func forAgents(_ data: Data) -> Ready? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let kind = CGImageSourceGetType(source).flatMap({ UTType($0 as String) }),
              let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] else { return nil }
        let side = [kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight].compactMap { info[$0] as? Int }.max() ?? 0
        guard side > 0, let small = jpeg(source, longest: min(side, 200)) else { return nil }
        // A photo also says where it was taken, which writing it again leaves out.
        let known: [UTType: String] = [.png: "png", .gif: "gif", .webP: "webp"]
        if let type = known[kind], data.count <= largest, side <= longest { return Ready(data: data, type: type, small: small) }
        guard let whole = jpeg(source, longest: min(side, longest)) else { return nil }
        return Ready(data: whole, type: "jpg", small: small)
    }

    /// The name without what kind of picture it was: the seconds in "Photo-07.59.12" are no kind.
    static func stem(_ name: String) -> String {
        let kind = UTType(filenameExtension: (name as NSString).pathExtension)
        return kind?.conforms(to: .image) == true ? (name as NSString).deletingPathExtension : name
    }

    private static func jpeg(_ source: CGImageSource, longest: Int) -> Data? {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            // The right way up.
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: longest,
        ]
        let out = NSMutableData()
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary),
              let to = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(to, image, [kCGImageDestinationLossyCompressionQuality: 0.85] as CFDictionary)
        return CGImageDestinationFinalize(to) ? out as Data : nil
    }
}
