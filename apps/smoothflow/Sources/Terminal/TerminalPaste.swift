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
