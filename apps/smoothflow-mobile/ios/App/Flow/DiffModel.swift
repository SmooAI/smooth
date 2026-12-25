import Foundation

// SmoothFlow Diff (th-26f5b9) on the phone: the `flow.diff` payload and the pure
// rules the viewer follows. The engine computes everything — hunks, word spans,
// syntax spans; this file only decodes it and decides layout. The rules mirror
// smooth's `crates/smooth-flow-client/src/diff.rs` (Client Spec §14) and are
// pinned by `spec/vectors/diff.json` (ConformanceVectorTests.testDiff). Twin of
// the Mac app's `Sources/Flow/DiffModel.swift` and Android's `flow/DiffModel.kt`.
//
// The wire keys are decoded by these types' own snake_case CodingKeys, so a
// diff is decoded with `DiffWire.decoder` — NOT `FlowFrames.decoder`, whose
// convertFromSnakeCase would rename the keys before they are matched.

public enum DiffBase: String, Codable, CaseIterable, Equatable, Sendable, Identifiable {
    case turn, uncommitted, branch
    public var id: String { rawValue }
}

public enum DiffLineKind: String, Codable, Equatable, Sendable {
    case add, del, ctx
}

public struct DiffSide: Codable, Equatable, Sendable {
    public var ref: String
    public var label: String
}

public struct DiffTurn: Codable, Equatable, Sendable {
    public var seq: Int
    public var live: Bool
    public var startedAt: String?
    public var endedAt: String?
    enum CodingKeys: String, CodingKey { case seq, live, startedAt = "started_at", endedAt = "ended_at" }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        seq = try c.decodeIfPresent(Int.self, forKey: .seq) ?? 0
        live = try c.decodeIfPresent(Bool.self, forKey: .live) ?? false
        startedAt = try c.decodeIfPresent(String.self, forKey: .startedAt)
        endedAt = try c.decodeIfPresent(String.self, forKey: .endedAt)
    }
}

public struct DiffLine: Codable, Equatable, Sendable {
    public var kind: DiffLineKind
    public var old: Int?
    public var new: Int?
    public var text: String
    public var noEol: Bool
    public var truncated: Bool
    /// `[start, end, kind]` in Unicode scalars; `kind` indexes `legend`.
    public var syntax: [[Int]]
    /// `[start, end]` in Unicode scalars.
    public var words: [[Int]]

    enum CodingKeys: String, CodingKey { case kind, old, new, text, noEol = "no_eol", truncated, syntax, words }

    public init(kind: DiffLineKind, old: Int? = nil, new: Int? = nil, text: String = "", noEol: Bool = false, truncated: Bool = false,
                syntax: [[Int]] = [], words: [[Int]] = []) {
        self.kind = kind; self.old = old; self.new = new; self.text = text; self.noEol = noEol; self.truncated = truncated
        self.syntax = syntax; self.words = words
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.decodeIfPresent(DiffLineKind.self, forKey: .kind) ?? .ctx
        old = try c.decodeIfPresent(Int.self, forKey: .old)
        new = try c.decodeIfPresent(Int.self, forKey: .new)
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        noEol = try c.decodeIfPresent(Bool.self, forKey: .noEol) ?? false
        truncated = try c.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
        syntax = (try? c.decodeIfPresent([[Int]].self, forKey: .syntax)) ?? []
        words = (try? c.decodeIfPresent([[Int]].self, forKey: .words)) ?? []
    }

    /// The number a comment on this line uses, and on which side: a deleted
    /// line only has an old number.
    public var anchor: (side: String, number: Int)? {
        if kind == .del { return old.map { ("old", $0) } }
        return new.map { ("new", $0) }
    }
}

public struct DiffHunk: Codable, Equatable, Sendable {
    public var id: String
    public var oldStart: Int
    public var oldLines: Int
    public var newStart: Int
    public var newLines: Int
    public var section: String
    public var lines: [DiffLine]
    public var truncated: Bool
    public var staged: Bool

    enum CodingKeys: String, CodingKey {
        case id, section, lines, truncated, staged
        case oldStart = "old_start", oldLines = "old_lines", newStart = "new_start", newLines = "new_lines"
    }

    public init(id: String, oldStart: Int = 1, oldLines: Int = 0, newStart: Int = 1, newLines: Int = 0, section: String = "",
                lines: [DiffLine] = [], truncated: Bool = false, staged: Bool = false) {
        self.id = id; self.oldStart = oldStart; self.oldLines = oldLines; self.newStart = newStart; self.newLines = newLines
        self.section = section; self.lines = lines; self.truncated = truncated; self.staged = staged
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        oldStart = try c.decodeIfPresent(Int.self, forKey: .oldStart) ?? 0
        oldLines = try c.decodeIfPresent(Int.self, forKey: .oldLines) ?? 0
        newStart = try c.decodeIfPresent(Int.self, forKey: .newStart) ?? 0
        newLines = try c.decodeIfPresent(Int.self, forKey: .newLines) ?? 0
        section = try c.decodeIfPresent(String.self, forKey: .section) ?? ""
        lines = try c.decodeIfPresent([DiffLine].self, forKey: .lines) ?? []
        truncated = try c.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
        staged = try c.decodeIfPresent(Bool.self, forKey: .staged) ?? false
    }

    /// `@@ -a,b +c,d @@ section`
    public var header: String {
        "@@ -\(oldStart),\(oldLines) +\(newStart),\(newLines) @@" + (section.isEmpty ? "" : " \(section)")
    }
}

public struct DiffFile: Codable, Equatable, Sendable {
    public var path: String
    public var oldPath: String?
    /// added | deleted | modified | renamed | copied | mode_changed
    public var status: String
    public var binary: Bool
    public var language: String?
    public var added: Int
    public var deleted: Int
    /// lockfile | generated | vendored | minified | large
    public var noise: String?
    public var collapsedByDefault: Bool
    /// collapsed | budget — the hunks are not in this payload; fetch with `path`.
    public var hunksOmitted: String?
    public var truncated: Bool
    public var hunks: [DiffHunk]

    enum CodingKeys: String, CodingKey {
        case path, status, binary, language, added, deleted, noise, truncated, hunks
        case oldPath = "old_path", collapsedByDefault = "collapsed_by_default", hunksOmitted = "hunks_omitted"
    }

    public init(path: String, oldPath: String? = nil, status: String = "modified", binary: Bool = false, language: String? = nil,
                added: Int = 0, deleted: Int = 0, noise: String? = nil, collapsedByDefault: Bool = false, hunksOmitted: String? = nil,
                truncated: Bool = false, hunks: [DiffHunk] = []) {
        self.path = path; self.oldPath = oldPath; self.status = status; self.binary = binary; self.language = language
        self.added = added; self.deleted = deleted; self.noise = noise; self.collapsedByDefault = collapsedByDefault
        self.hunksOmitted = hunksOmitted; self.truncated = truncated; self.hunks = hunks
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        path = try c.decode(String.self, forKey: .path)
        oldPath = try c.decodeIfPresent(String.self, forKey: .oldPath)
        status = try c.decodeIfPresent(String.self, forKey: .status) ?? "modified"
        binary = try c.decodeIfPresent(Bool.self, forKey: .binary) ?? false
        language = try c.decodeIfPresent(String.self, forKey: .language)
        added = try c.decodeIfPresent(Int.self, forKey: .added) ?? 0
        deleted = try c.decodeIfPresent(Int.self, forKey: .deleted) ?? 0
        noise = try c.decodeIfPresent(String.self, forKey: .noise)
        collapsedByDefault = try c.decodeIfPresent(Bool.self, forKey: .collapsedByDefault) ?? false
        hunksOmitted = try c.decodeIfPresent(String.self, forKey: .hunksOmitted)
        truncated = try c.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
        hunks = try c.decodeIfPresent([DiffHunk].self, forKey: .hunks) ?? []
    }

    /// The one-letter badge the file list shows.
    public var badge: String {
        switch status {
        case "added": "A"
        case "deleted": "D"
        case "renamed": "R"
        case "copied": "C"
        case "mode_changed": "X"
        default: "M"
        }
    }

    /// The file's name, for a row; the directory goes on the line under it.
    public var name: String { (path as NSString).lastPathComponent }
    public var directory: String { (path as NSString).deletingLastPathComponent }
}

public struct DiffPayload: Codable, Equatable, Sendable {
    public var base: DiffBase
    public var from: DiffSide
    public var to: DiffSide
    public var turn: DiffTurn?
    public var note: String?
    public var files: [DiffFile]
    public var added: Int
    public var deleted: Int
    public var truncated: Bool
    public var filesOmitted: Int
    public var legend: [String]

    enum CodingKeys: String, CodingKey { case base, from, to, turn, note, files, added, deleted, truncated, legend, filesOmitted = "files_omitted" }

    public init(base: DiffBase, files: [DiffFile] = [], note: String? = nil) {
        self.base = base; from = DiffSide(ref: "", label: ""); to = DiffSide(ref: "", label: ""); turn = nil; self.note = note
        self.files = files; added = files.reduce(0) { $0 + $1.added }; deleted = files.reduce(0) { $0 + $1.deleted }
        truncated = false; filesOmitted = 0; legend = []
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        base = try c.decodeIfPresent(DiffBase.self, forKey: .base) ?? .uncommitted
        from = try c.decodeIfPresent(DiffSide.self, forKey: .from) ?? DiffSide(ref: "", label: "")
        to = try c.decodeIfPresent(DiffSide.self, forKey: .to) ?? DiffSide(ref: "", label: "")
        turn = try c.decodeIfPresent(DiffTurn.self, forKey: .turn)
        note = try c.decodeIfPresent(String.self, forKey: .note)
        files = try c.decodeIfPresent([DiffFile].self, forKey: .files) ?? []
        added = try c.decodeIfPresent(Int.self, forKey: .added) ?? 0
        deleted = try c.decodeIfPresent(Int.self, forKey: .deleted) ?? 0
        truncated = try c.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
        filesOmitted = try c.decodeIfPresent(Int.self, forKey: .filesOmitted) ?? 0
        legend = try c.decodeIfPresent([String].self, forKey: .legend) ?? []
    }

    /// A one-file page (`flow.diff{path}`) folded into this listing: the file
    /// with the same path is replaced; the counts stay the listing's.
    public func merging(page: DiffPayload) -> DiffPayload {
        var out = self
        for f in page.files {
            if let i = out.files.firstIndex(where: { $0.path == f.path }) { out.files[i] = f }
        }
        return out
    }
}

/// `flow.diff.result`.
public struct DiffResult: Equatable, Sendable {
    public var id: String
    /// `revert` | `stage` | `unstage` | `review`
    public var action: String
    public var hunkId: String?
    public var file: String?
    /// `review`: the steer message that was sent.
    public var message: String?
}

/// One review comment, kept on the phone until "Send review".
public struct DiffComment: Equatable, Identifiable, Sendable {
    public var id = UUID()
    public var file: String
    public var hunkId: String?
    /// Inclusive line numbers on `side`.
    public var range: ClosedRange<Int>?
    /// `new` or `old`.
    public var side: String = "new"
    public var text: String

    public init(file: String, hunkId: String? = nil, range: ClosedRange<Int>? = nil, side: String = "new", text: String) {
        self.file = file; self.hunkId = hunkId; self.range = range; self.side = side; self.text = text
    }

    /// `{file, hunk_id?, line_range?, side, text}` — the engine's `ReviewComment`.
    public var json: JSONValue {
        var o: [String: JSONValue] = ["file": .string(file), "text": .string(text), "side": .string(side)]
        if let hunkId { o["hunk_id"] = .string(hunkId) }
        if let range { o["line_range"] = .array([.number(Double(range.lowerBound)), .number(Double(range.upperBound))]) }
        return .object(o)
    }

    /// Where it points, for the pending-review list: `src/a.rs:12-14`.
    public var location: String {
        guard let range else { return file }
        return range.lowerBound == range.upperBound ? "\(file):\(range.lowerBound)" : "\(file):\(range.lowerBound)-\(range.upperBound)"
    }
}

/// A one-line outcome the Diff screen shows: an action that worked, or the
/// engine's `stale` / `blocked` / `failed` message, verbatim.
public struct DiffNotice: Equatable, Sendable {
    public var text: String
    public var isError: Bool
    /// The engine's error code, when it is one.
    public var code: String?
}

enum DiffWire {
    /// Plain keys: the diff types carry their own snake_case CodingKeys.
    static let decoder = JSONDecoder()
}

// MARK: - rules (Client Spec §14)

public enum DiffRules {
    public struct Row: Equatable { public var left: Int?; public var right: Int? }

    /// Side-by-side rows of one hunk: context fills both columns; in a change
    /// block the i-th del sits beside the i-th add, the rest get blanks. The
    /// phone draws unified, but the rule is the spec's and is pinned here too.
    public static func sideBySide(_ kinds: [DiffLineKind]) -> [Row] {
        var rows: [Row] = []
        var i = 0
        while i < kinds.count {
            if kinds[i] == .ctx {
                rows.append(Row(left: i, right: i))
                i += 1
                continue
            }
            let delStart = i
            while i < kinds.count, kinds[i] == .del { i += 1 }
            let addStart = i
            while i < kinds.count, kinds[i] == .add { i += 1 }
            let dels = addStart - delStart, adds = i - addStart
            for k in 0 ..< max(dels, adds) {
                rows.append(Row(left: k < dels ? delStart + k : nil, right: k < adds ? addStart + k : nil))
            }
        }
        return rows
    }

    public struct TreeRow: Equatable, Sendable {
        public var kind: String
        public var name: String
        public var path: String
        public var depth: Int
        public var file: Int?
    }

    private final class Dir {
        let name: String
        var dirs: [Dir] = []
        var files: [(String, Int)] = []
        init(_ name: String) { self.name = name }

        func insert(_ parts: ArraySlice<String>, _ idx: Int) {
            guard let first = parts.first else { return }
            if parts.count == 1 { files.append((first, idx)); return }
            let d = dirs.first { $0.name == first } ?? { let n = Dir(first); dirs.append(n); return n }()
            d.insert(parts.dropFirst(), idx)
        }

        static func less(_ a: String, _ b: String) -> Bool {
            let (la, lb) = (a.lowercased(), b.lowercased())
            // Byte order, like Rust's String Ord — not a localized compare.
            return la != lb ? Array(la.utf8).lexicographicallyPrecedes(Array(lb.utf8)) : Array(a.utf8).lexicographicallyPrecedes(Array(b.utf8))
        }

        func flatten(_ prefix: String, _ depth: Int, into out: inout [TreeRow]) {
            for d in dirs.sorted(by: { Dir.less($0.name, $1.name) }) {
                var name = d.name
                var node = d
                while node.files.isEmpty, node.dirs.count == 1 {
                    node = node.dirs[0]
                    name += "/" + node.name
                }
                let path = prefix.isEmpty ? name : prefix + "/" + name
                out.append(TreeRow(kind: "dir", name: name, path: path, depth: depth, file: nil))
                node.flatten(path, depth + 1, into: &out)
            }
            for (n, idx) in files.sorted(by: { Dir.less($0.0, $1.0) }) {
                out.append(TreeRow(kind: "file", name: n, path: prefix.isEmpty ? n : prefix + "/" + n, depth: depth, file: idx))
            }
        }
    }

    /// The file tree: directories first, case-insensitive, chains compressed.
    public static func tree(_ paths: [String]) -> [TreeRow] {
        let root = Dir("")
        for (i, p) in paths.enumerated() { root.insert(ArraySlice(p.split(separator: "/").map(String.init)), i) }
        var out: [TreeRow] = []
        root.flatten("", 0, into: &out)
        return out
    }

    /// File indexes in tree order — the order the file list shows and Next/Previous walk.
    public static func fileOrder(_ paths: [String]) -> [Int] { tree(paths).compactMap(\.file) }

    public struct Display: Equatable, Sendable { public var collapsed: Bool; public var reason: String?; public var fetch: Bool }

    /// Whether a file starts collapsed, and why: viewed, then noise, then
    /// nothing to show inline (binary, mode-only, pure rename).
    public static func display(_ f: DiffFile, viewed: Bool) -> Display {
        let reason: String? = if viewed { "viewed" }
        else if f.collapsedByDefault || f.noise != nil { "noise" }
        else if f.binary { "binary" }
        else if f.hunks.isEmpty, f.hunksOmitted == nil { "no_content" }
        else { nil }
        return Display(collapsed: reason != nil, reason: reason, fetch: f.hunksOmitted != nil)
    }

    /// The key a viewed mark is stored under; it changes when the file's change does.
    public static func viewedKey(_ f: DiffFile) -> String {
        f.hunks.isEmpty ? "\(f.path)|\(f.status)|+\(f.added)-\(f.deleted)" : "\(f.path)|" + f.hunks.map(\.id).joined(separator: ",")
    }

    public typealias Pos = (file: Int, hunk: Int)

    public static func nextHunk(hunkCounts: [Int], order: [Int], collapsed: [Bool], at: Pos?, forward: Bool) -> Pos? {
        let all: [Pos] = order.filter { !(collapsed.indices.contains($0) && collapsed[$0]) }
            .flatMap { f in (0 ..< (hunkCounts.indices.contains(f) ? hunkCounts[f] : 0)).map { (file: f, hunk: $0) } }
        let here = at.flatMap { p in all.firstIndex { $0.file == p.file && $0.hunk == p.hunk } }
        switch (here, forward) {
        case (nil, true): return all.first
        case (nil, false): return all.last
        case let (i?, true): return i + 1 < all.count ? all[i + 1] : nil
        case let (i?, false): return i > 0 ? all[i - 1] : nil
        }
    }

    public static func nextFile(order: [Int], at: Int?, forward: Bool) -> Int? {
        let here = at.flatMap { order.firstIndex(of: $0) }
        switch (here, forward) {
        case (nil, true): return order.first
        case (nil, false): return order.last
        case let (i?, true): return i + 1 < order.count ? order[i + 1] : nil
        case let (i?, false): return i > 0 ? order[i - 1] : nil
        }
    }

    /// The base a session's Diff tab opens on: the last turn for an agent, the uncommitted work for a shell.
    public static func defaultBase(kind: String) -> DiffBase { kind == "shell" ? .uncommitted : .turn }

    /// The ref inside the engine's branch label (`merge base with origin/main`).
    public static func branchRef(fromLabel label: String) -> String? {
        label.hasPrefix("merge base with ") ? String(label.dropFirst("merge base with ".count)).trimmingCharacters(in: .whitespaces) : nil
    }

    public static func baseLabel(_ base: DiffBase, branchRef: String?) -> String {
        switch base {
        case .turn: return "Last turn"
        case .uncommitted: return "Uncommitted"
        case .branch:
            if let r = branchRef?.split(separator: "/").last.map(String.init), !r.isEmpty, r != "HEAD" { return "vs \(r)" }
            return "vs default branch"
        }
    }

    /// The Diff viewer's actions (spec §14 keys). A phone has no shortcut
    /// layer, so each one is a visible control instead — this table is what
    /// the vectors pin, and what the screen's controls are named after.
    public static let actions: [(key: String, action: String)] = [
        ("j", "next_line"), ("k", "previous_line"), ("n", "next_hunk"), ("p", "previous_hunk"),
        ("]", "next_file"), ("[", "previous_file"), ("v", "toggle_viewed"), ("c", "comment"),
        ("r", "revert_hunk"), ("s", "stage_hunk"), ("u", "toggle_split"),
    ]

    /// Why a collapsed or content-less file shows no lines.
    public static func noticeText(_ f: DiffFile, _ d: Display) -> String {
        switch d.reason {
        case "viewed": return "Viewed"
        case "noise":
            let what = switch f.noise ?? "" {
            case "lockfile": "Lockfile"
            case "vendored": "Vendored code"
            case "minified": "Minified file"
            case "large": "Large change"
            default: "Generated file"
            }
            return "\(what) · +\(f.added) −\(f.deleted) · collapsed"
        case "binary": return "Binary file"
        case "no_content":
            if f.status == "renamed" { return "Renamed from \(f.oldPath ?? "?") with no content change" }
            if f.status == "mode_changed" { return "File mode changed" }
            return "No content change"
        default: return f.hunksOmitted == "budget" ? "Large diff · +\(f.added) −\(f.deleted) · not loaded yet" : ""
        }
    }

    /// Whether `comment` sits under line `line` of hunk `hunk`: the last line of its range, on its side.
    public static func anchors(_ comment: DiffComment, in f: DiffFile, hunk: Int, line: Int) -> Bool {
        guard comment.file == f.path, let range = comment.range, f.hunks.indices.contains(hunk), f.hunks[hunk].lines.indices.contains(line) else { return false }
        if let id = comment.hunkId, f.hunks[hunk].id != id { return false }
        let l = f.hunks[hunk].lines[line]
        let n = comment.side == "old" ? (l.kind == .add ? nil : l.old) : (l.kind == .del ? nil : l.new)
        return n == range.upperBound
    }
}

// MARK: - text

public enum DiffText {
    /// Scalar offset → index table for one line (count+1 entries), so the
    /// engine's Unicode-scalar spans become `AttributedString` ranges.
    public static func scalarIndices(_ text: String) -> [String.UnicodeScalarView.Index] {
        var out = Array(text.unicodeScalars.indices)
        out.append(text.unicodeScalars.endIndex)
        return out
    }

    /// The `[start, end)` scalar span clamped to the line; nil when empty.
    public static func clamp(_ count: Int, _ start: Int, _ end: Int) -> Range<Int>? {
        let s = min(max(start, 0), count), e = min(max(end, 0), count)
        return e > s ? s ..< e : nil
    }
}
