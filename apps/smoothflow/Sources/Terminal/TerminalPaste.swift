import AppKit

/// What ⌘V puts in a terminal when the clipboard holds no plain text. A
/// terminal only takes text, so a picture is saved and its path pasted:
/// coding agents attach the picture when they are given its path.
enum TerminalPaste {
    static let folder = FileManager.default.temporaryDirectory.appendingPathComponent("SmoothFlowPastes", isDirectory: true)

    /// Copied files and pictures, as paths. Nil when it is ordinary text (or
    /// nothing), which Ghostty pastes itself.
    static func paths(on board: NSPasteboard, folder: URL = folder) -> String? {
        let files = board.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
        if !files.isEmpty { return files.map { escaped($0.path) }.joined(separator: " ") }
        // A copied table or page often brings a picture along: its text wins.
        guard board.string(forType: .string)?.isEmpty != false, let png = png(on: board) else { return nil }
        return save(png, in: folder).map { escaped($0.path) }
    }

    // MARK: dropped

    /// Some apps (Photos, Mail, the picture of a fresh screenshot) drag a file they write only on arrival.
    static let droppable: [NSPasteboard.PasteboardType] = [.fileURL, .png, .tiff] + NSFilePromiseReceiver.readableDraggedTypes.map { .init($0) }

    static func canDrop(_ board: NSPasteboard) -> Bool {
        guard let first = board.availableType(from: droppable) else { return false }
        // Dragged text can bring a picture along, as copied text can.
        return ![.png, .tiff].contains(first) || board.string(forType: .string)?.isEmpty != false
    }

    /// Has promised files written, then tells their paths. False when none is promised.
    static func receive(from board: NSPasteboard, in folder: URL = folder, done: @escaping @MainActor (String) -> Void) -> Bool {
        let promised = board.readObjects(forClasses: [NSFilePromiseReceiver.self]) as? [NSFilePromiseReceiver] ?? []
        // A folder of its own: two drops may bring files of the same name.
        let own = folder.appendingPathComponent(UUID().uuidString.prefix(8).description, isDirectory: true)
        guard !promised.isEmpty,
              (try? FileManager.default.createDirectory(at: own, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])) != nil else { return false }
        for p in promised {
            p.receivePromisedFiles(atDestination: own, operationQueue: .main) { url, error in
                MainActor.assumeIsolated { if error == nil { done(escaped(url.path) + " ") } else { NSSound.beep() } }
            }
        }
        return true
    }

    private static func png(on board: NSPasteboard) -> Data? {
        if let png = board.data(forType: .png) { return png }
        guard let image = NSImage(pasteboard: board), let tiff = image.tiffRepresentation else { return nil }
        return NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:])
    }

    /// Only this person can read it, and macOS clears the folder by itself.
    private static func save(_ png: Data, in folder: URL) -> URL? {
        let file = folder.appendingPathComponent("picture-\(UUID().uuidString.prefix(8)).png")
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        } catch { return nil }
        return FileManager.default.createFile(atPath: file.path, contents: png, attributes: [.posixPermissions: 0o600]) ? file : nil
    }

    /// As a shell would need it typed, which is also how Terminal pastes files.
    static func escaped(_ path: String) -> String {
        var out = ""
        for c in path.unicodeScalars {
            let isPlain = c.value > 127 || CharacterSet.alphanumerics.contains(c) || "/._-+,:@%=".unicodeScalars.contains(c)
            if !isPlain { out.append("\\") }
            out.unicodeScalars.append(c)
        }
        return out
    }
}
