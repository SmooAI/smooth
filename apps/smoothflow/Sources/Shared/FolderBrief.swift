import Foundation

/// What a folder's page says by itself: `th board folder`. The Mac app and the
/// phone app both build this file.
struct FolderBrief: Decodable, Equatable, Sendable {
    struct Pull: Decodable, Equatable, Sendable {
        var number: Int
        var title, url, state: String
        /// `#142 open`
        var label: String { "#\(number) \(state)" }
    }

    /// The last thing an agent or a pearl said about how it goes.
    struct Stand: Decodable, Equatable, Sendable {
        var text: String
        var next: String?
        var from, ago: String
        var source: String { "\(from), \(FolderBrief.since(ago))" }
    }

    struct Commit: Decodable, Equatable, Sendable {
        var title, by, ago: String
        var source: String { "\(by), \(FolderBrief.since(ago))" }
    }

    struct File: Decodable, Equatable, Identifiable, Sendable {
        var path, name: String
        var by: String?
        var ago: String
        var size: Int

        var id: String { path }
        var title: String { (name as NSString).lastPathComponent }
        var kind: String { (name as NSString).pathExtension.lowercased() }
        var isMarkdown: Bool { kind == "md" }

        /// Where it is, whose it is, and when it was written.
        var source: String {
            let dir = (name as NSString).deletingLastPathComponent
            return [dir, by ?? "", FolderBrief.since(ago), size.formatted(.byteCount(style: .file))].filter { !$0.isEmpty }.joined(separator: " · ")
        }

        var symbol: String {
            switch kind {
            case "md": "doc.text"
            case "pdf": "doc.richtext"
            case "html": "globe"
            case "csv": "tablecells"
            default: "photo"
            }
        }
    }

    var about: String
    var branch: String?
    var changed: Int
    var link: String?
    var pull: Pull?
    var stands: Stand?
    var commits: [Commit]
    var files: [File]

    var changes: String? { changed == 0 ? nil : "\(changed) \(changed == 1 ? "file" : "files") changed" }
    /// Only the web: what a remote says goes to the browser.
    var site: URL? { link.flatMap(Self.web) }
    var pullSite: URL? { pull.flatMap { Self.web($0.url) } }

    /// `github.com/hearth/billing` is its name there: `hearth/billing`.
    var siteName: String? { site.map { $0.path.trimmingCharacters(in: ["/"]) } }

    private static func web(_ link: String) -> URL? { URL(string: link).flatMap { $0.scheme == "https" ? $0 : nil } }
    static func since(_ ago: String) -> String { ago == "now" ? "just now" : "\(ago) ago" }
}
