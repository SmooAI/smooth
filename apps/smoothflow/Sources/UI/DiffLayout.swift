import AppKit

/// One row of the Diff viewer's main table. Rows are computed, never views:
/// the table is virtualized, so only what is on screen gets a cell.
enum DiffRow: Equatable {
    case banner(String)
    case fileHeader(file: Int)
    /// Why a file shows no lines, and whether "Show" fetches its hunks.
    case notice(file: Int, text: String, fetch: Bool)
    case hunkHeader(file: Int, hunk: Int)
    /// Unified mode: one line.
    case line(file: Int, hunk: Int, line: Int)
    /// Side-by-side mode: indexes into the hunk's lines for each column.
    case pair(file: Int, hunk: Int, left: Int?, right: Int?)
    /// A pending review comment, under the line it is about.
    case comment(file: Int, index: Int)

    var file: Int? {
        switch self {
        case .banner: nil
        case let .fileHeader(f), let .notice(f, _, _), let .hunkHeader(f, _), let .line(f, _, _), let .pair(f, _, _, _), let .comment(f, _): f
        }
    }

    var hunk: Int? {
        switch self {
        case let .hunkHeader(_, h), let .line(_, h, _), let .pair(_, h, _, _): h
        default: nil
        }
    }

    /// A row that j/k stop on.
    var isLine: Bool {
        switch self {
        case .line, .pair: true
        default: false
        }
    }
}

/// Pure layout of the Diff viewer (XCTested): which rows, in what order.
enum DiffLayout {
    /// Notice text for a collapsed or content-less file.
    static func noticeText(_ f: DiffFile, _ d: DiffRules.Display) -> String {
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

    /// The comment's anchor line in `file`: the last line of its range on its side.
    static func anchors(_ comment: DiffComment, in f: DiffFile, hunk: Int, line: Int) -> Bool {
        guard comment.file == f.path, let range = comment.range else { return false }
        if let id = comment.hunkId, f.hunks[hunk].id != id { return false }
        let l = f.hunks[hunk].lines[line]
        let n = comment.side == "old" ? l.old : l.new
        return n == range.upperBound
    }

    /// All rows. `collapsed[i]` is file i's effective state (rules +
    /// user toggles); files appear in tree order.
    static func rows(_ diff: DiffPayload, split: Bool, collapsed: [Bool], viewed: [Bool], comments: [DiffComment]) -> [DiffRow] {
        var out: [DiffRow] = []
        if let note = diff.note, !note.isEmpty { out.append(.banner(note)) }
        if diff.truncated {
            out.append(.banner("\(diff.filesOmitted) more file\(diff.filesOmitted == 1 ? "" : "s") not shown — the diff is too large to send whole."))
        }
        let order = DiffRules.fileOrder(diff.files.map(\.path))
        for fi in order {
            let f = diff.files[fi]
            out.append(.fileHeader(file: fi))
            // File-level comments (no range) sit under the header.
            for (ci, c) in comments.enumerated() where c.file == f.path && c.range == nil {
                out.append(.comment(file: fi, index: ci))
            }
            let rule = DiffRules.display(f, viewed: viewed.indices.contains(fi) && viewed[fi])
            let isCollapsed = collapsed.indices.contains(fi) ? collapsed[fi] : rule.collapsed
            if isCollapsed {
                out.append(.notice(file: fi, text: noticeText(f, rule), fetch: rule.fetch))
                continue
            }
            if f.hunks.isEmpty {
                // Expanded, but nothing inline: hunks still to fetch, or none exist.
                let text = rule.fetch ? "+\(f.added) −\(f.deleted) · loading…" : noticeText(f, DiffRules.Display(collapsed: true, reason: "no_content", fetch: false))
                out.append(.notice(file: fi, text: text, fetch: rule.fetch))
                continue
            }
            for (hi, h) in f.hunks.enumerated() {
                out.append(.hunkHeader(file: fi, hunk: hi))
                if split {
                    for r in DiffRules.sideBySide(h.lines.map(\.kind)) {
                        out.append(.pair(file: fi, hunk: hi, left: r.left, right: r.right))
                        for (ci, c) in comments.enumerated() {
                            let hit = [r.left, r.right].compactMap { $0 }.contains { anchors(c, in: f, hunk: hi, line: $0) }
                            if hit { out.append(.comment(file: fi, index: ci)) }
                        }
                    }
                } else {
                    for li in h.lines.indices {
                        out.append(.line(file: fi, hunk: hi, line: li))
                        for (ci, c) in comments.enumerated() where anchors(c, in: f, hunk: hi, line: li) {
                            out.append(.comment(file: fi, index: ci))
                        }
                    }
                }
                if h.truncated { out.append(.notice(file: fi, text: "Hunk truncated — the rest of it is too large to show", fetch: false)) }
            }
            if f.truncated, !f.hunks.contains(where: \.truncated) {
                out.append(.notice(file: fi, text: "File truncated — more changes than the viewer shows", fetch: false))
            }
        }
        return out
    }
}

/// Presence-harmonized diff palette (warm Mocha dark, warm alabaster Latte light).
enum DiffPalette {
    static func hex(_ v: UInt32, _ a: CGFloat = 1) -> NSColor {
        NSColor(srgbRed: CGFloat((v >> 16) & 0xff) / 255, green: CGFloat((v >> 8) & 0xff) / 255, blue: CGFloat(v & 0xff) / 255, alpha: a)
    }

    private static func dynamic(dark: UInt32, light: UInt32, darkAlpha: CGFloat = 1, lightAlpha: CGFloat = 1) -> NSColor {
        NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            return hex(isDark ? dark : light, isDark ? darkAlpha : lightAlpha)
        }
    }

    static let base = Theme.ground
    static let mantle = Theme.sidebarGround
    static let crust = dynamic(dark: 0x131110, light: 0xE7E2D8)
    static let surface0 = Theme.surface
    static let surface1 = Theme.surfaceElevated
    static let overlay0 = Theme.faint
    static let overlay2 = Theme.muted
    static let subtext = Theme.muted
    static let text = Theme.ink

    static let green = dynamic(dark: 0x7FD69E, light: 0x1D7A4C)
    static let red = dynamic(dark: 0xEE7F8E, light: 0xB83232)
    static let mauve = dynamic(dark: 0xCBA6F7, light: 0x7C3AED)
    static let peach = dynamic(dark: 0xF5AE7E, light: 0xB8561A)
    static let yellow = dynamic(dark: 0xF3D998, light: 0x9A6008)
    static let blue = dynamic(dark: 0x89B4FA, light: 0x2353B5)
    static let sky = dynamic(dark: 0x83CFE0, light: 0x0D7A7E)
    static let lavender = dynamic(dark: 0xB4BEFE, light: 0x4F46B5)
    static let pink = dynamic(dark: 0xF2B5DF, light: 0xA83279)
    static let rosewater = dynamic(dark: 0xF5DDD5, light: 0x9E4739)
    static let teal = Theme.online

    static let addLine = dynamic(dark: 0x52C17A, light: 0x1C8A4B, darkAlpha: 0.11, lightAlpha: 0.10)
    static let delLine = dynamic(dark: 0xE05A5A, light: 0xC43434, darkAlpha: 0.11, lightAlpha: 0.09)
    static let addWord = dynamic(dark: 0x52C17A, light: 0x1C8A4B, darkAlpha: 0.30, lightAlpha: 0.24)
    static let delWord = dynamic(dark: 0xE05A5A, light: 0xC43434, darkAlpha: 0.30, lightAlpha: 0.22)
    static let cursor = dynamic(dark: 0xF5EFE6, light: 0x1F1B18, darkAlpha: 0.08, lightAlpha: 0.065)
    static let selected = dynamic(dark: 0xF5EFE6, light: 0x1F1B18, darkAlpha: 0.05, lightAlpha: 0.04)

    /// The color for a token kind name, nil for plain text.
    static func color(forToken name: String) -> NSColor? {
        switch name {
        case "keyword": mauve
        case "string": green
        case "comment": overlay2
        case "number", "constant": peach
        case "function": blue
        case "type": yellow
        case "variable": text
        case "property": lavender
        case "operator": sky
        case "punctuation": overlay2
        case "tag": blue
        case "attribute": yellow
        case "macro": rosewater
        case "escape": pink
        case "heading": red
        case "link": rosewater
        default: nil
        }
    }

    static func badgeColor(_ status: String) -> NSColor {
        switch status {
        case "added": green
        case "deleted": red
        case "renamed", "copied": blue
        case "mode_changed": overlay2
        default: peach
        }
    }
}

/// Attributed text for one diff line: syntax colors from the engine's spans,
/// word-level backgrounds from its word spans. Pure apart from fonts.
enum DiffStyler {
    static func line(_ l: DiffLine, legend: [String], font: NSFont) -> NSAttributedString {
        let s = NSMutableAttributedString(string: l.text, attributes: [.font: font, .foregroundColor: DiffPalette.text])
        let offsets = DiffText.utf16Offsets(l.text)
        for span in l.syntax where span.count == 3 {
            guard legend.indices.contains(span[2]), let color = DiffPalette.color(forToken: legend[span[2]]),
                  let r = DiffText.nsRange(offsets, span[0], span[1]) else { continue }
            s.addAttribute(.foregroundColor, value: color, range: r)
        }
        let wordBg = l.kind == .add ? DiffPalette.addWord : DiffPalette.delWord
        for span in l.words where span.count == 2 {
            guard l.kind != .ctx, let r = DiffText.nsRange(offsets, span[0], span[1]) else { continue }
            s.addAttribute(.backgroundColor, value: wordBg, range: r)
        }
        if l.truncated {
            s.append(NSAttributedString(string: " …", attributes: [.font: font, .foregroundColor: DiffPalette.overlay0]))
        }
        if l.noEol {
            s.append(NSAttributedString(string: " ⏎̸", attributes: [.font: font, .foregroundColor: DiffPalette.red]))
        }
        return s
    }
}
