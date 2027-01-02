import Foundation

/// Markdown an agent wrote, as blocks for the Mac's and the phone's views to draw.
enum Markdown {
    struct Block: Identifiable, Equatable {
        enum Kind: Equatable {
            case text, quote, code, rule
            case heading(Int)
            case table([[AttributedString]])
        }
        var id: Int
        var kind: Kind
        var text: AttributedString
        var indent = 0
        /// The bullet or number, on the first line of an item only.
        var marker: String?
    }

    private final class Kept { let blocks: [Block]; init(_ b: [Block]) { blocks = b } }
    // Safe from any thread, which its type does not say.
    private nonisolated(unsafe) static let kept: NSCache<NSString, Kept> = { let c = NSCache<NSString, Kept>(); c.countLimit = 500; return c }()

    static func blocks(of text: String) -> [Block] {
        if let k = kept.object(forKey: text as NSString) { return k.blocks }
        let b = parse(text)
        kept.setObject(Kept(b), forKey: text as NSString)
        return b
    }

    static func parse(_ text: String) -> [Block] {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .full, failurePolicy: .returnPartiallyParsedIfPossible)
        guard let all = try? AttributedString(markdown: text, options: options) else { return [Block(id: 0, kind: .text, text: AttributedString(text))] }
        var out: [Block] = []
        var seenItems = Set<Int>()
        // The table being read, and its rows by where they start.
        var table: (id: Int, rows: [[AttributedString]], row: Int)?
        func closeTable() {
            guard let t = table else { return }
            out.append(Block(id: out.count, kind: .table(t.rows), text: AttributedString()))
            table = nil
        }
        for (intent, range) in all.runs[\.presentationIntent] {
            var piece = AttributedString(all[range])
            piece.presentationIntent = nil
            // Innermost first.
            let parts = intent?.components ?? []
            if let t = parts.first(where: { if case .table = $0.kind { true } else { false } }) {
                let row = parts.first { if case .tableRow = $0.kind { true } else if case .tableHeaderRow = $0.kind { true } else { false } }?.identity ?? 0
                if table?.id != t.identity { closeTable(); table = (t.identity, [], -1) }
                if table!.row != row { table!.rows.append([]); table!.row = row }
                table!.rows[table!.rows.count - 1].append(piece)
                continue
            }
            closeTable()
            var b = Block(id: out.count, kind: .text, text: piece)
            var item: (identity: Int, ordinal: Int)?
            for part in parts {
                switch part.kind {
                case let .header(level): b.kind = .heading(level)
                case .codeBlock:
                    b.kind = .code
                    while b.text.characters.last == "\n" { b.text.characters.removeLast() }
                case .blockQuote: if b.kind == .text { b.kind = .quote }
                case .thematicBreak: b.kind = .rule
                case let .listItem(ordinal): if item == nil { item = (part.identity, ordinal) }
                case .orderedList, .unorderedList:
                    // The innermost list says what the marker is.
                    if b.indent == 0, let item, seenItems.insert(item.identity).inserted {
                        b.marker = part.kind == .orderedList ? "\(item.ordinal)." : "•"
                    }
                    b.indent += 1
                default: break
                }
            }
            b.indent = max(0, b.indent - 1)
            out.append(b)
        }
        closeTable()
        return out
    }
}
