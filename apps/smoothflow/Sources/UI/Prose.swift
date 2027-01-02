import SwiftUI

/// Markdown an agent wrote, drawn natively. Parsed once per text; nothing in it
/// is ever fetched, so a picture shows as its description.
struct Prose: View {
    let blocks: [Block]

    init(_ text: String) { blocks = Markdown.blocks(of: text) }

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

    typealias Block = Markdown.Block
}
