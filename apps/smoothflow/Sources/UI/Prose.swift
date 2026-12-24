import SwiftUI

/// Markdown an agent wrote, drawn natively. Parsed once per text; nothing in it
/// is ever fetched, so a picture shows as its description.
struct Prose: View {
    let blocks: [Block]

    init(_ text: String) { blocks = Self.blocks(of: text) }

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            ForEach(blocks) { b in
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.xs) {
                    if let marker = b.marker {
                        Text(marker)
                            .font(Theme.TextStyle.callout)
                            .foregroundStyle(Color(Theme.faint))
                            .monospacedDigit()
                    }
                    content(b)
                }
                .padding(.leading, CGFloat(b.indent) * Theme.Space.lg)
            }
        }
        .font(Theme.TextStyle.body)
        .foregroundStyle(Color(Theme.ink))
        .lineSpacing(2)
        .textSelection(.enabled)
        .environment(\.openURL, OpenURLAction { BrowserURL.isWeb($0) ? .systemAction : .discarded })
    }

    @ViewBuilder
    private func content(_ b: Block) -> some View {
        switch b.kind {
        case .text:
            Text(b.text).fixedSize(horizontal: false, vertical: true)
        case let .heading(level):
            Text(b.text)
                .font(level == 1 ? Theme.TextStyle.sectionTitle : level == 2 ? Theme.TextStyle.cardTitle : Theme.TextStyle.label)
                .foregroundStyle(Color(Theme.ink))
                .padding(.top, Theme.Space.xxs)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
        case .quote:
            Text(b.text)
                .foregroundStyle(Color(Theme.muted))
                .padding(.leading, Theme.Space.md)
                .padding(.vertical, 2)
                .overlay(alignment: .leading) {
                    Capsule().fill(Color(Theme.borderStrong)).frame(width: 2.5)
                }
                .fixedSize(horizontal: false, vertical: true)
        case .code:
            ScrollView(.horizontal, showsIndicators: false) {
                Text(b.text)
                    .font(Theme.mono(.callout))
                    .foregroundStyle(Color(Theme.ink))
                    .padding(.horizontal, Theme.Space.md)
                    .padding(.vertical, Theme.Space.sm)
                    .fixedSize()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(Theme.fieldGround), in: RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous).strokeBorder(Color(Theme.border), lineWidth: 1))
        case .rule:
            Rectangle().fill(Color(Theme.border)).frame(height: 1).padding(.vertical, Theme.Space.xxs)
        case let .table(rows):
            Grid(alignment: .topLeading, horizontalSpacing: Theme.Space.lg, verticalSpacing: Theme.Space.xs) {
                ForEach(rows.indices, id: \.self) { i in
                    GridRow {
                        ForEach(rows[i].indices, id: \.self) { j in
                            Text(rows[i][j])
                                .font(i == 0 ? Theme.TextStyle.label : Theme.TextStyle.callout)
                                .foregroundStyle(i == 0 ? Color(Theme.ink) : Color(Theme.muted))
                        }
                    }
                    if i == 0 { Rectangle().fill(Color(Theme.border)).frame(height: 1) }
                }
            }
            .padding(Theme.Space.sm)
            .background(Color(Theme.surface), in: RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous).strokeBorder(Color(Theme.border), lineWidth: 1))
        }
    }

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
    private static let kept: NSCache<NSString, Kept> = { let c = NSCache<NSString, Kept>(); c.countLimit = 500; return c }()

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
