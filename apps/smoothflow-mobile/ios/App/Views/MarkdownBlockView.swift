import SwiftUI

/// Markdown an agent wrote, drawn natively. Nothing in it is ever fetched.
struct MarkdownBlockView: View {
    let source: String
    var font: Font = FlowTheme.TextStyle.callout

    var body: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            ForEach(Markdown.blocks(of: source)) { block in
                HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                    if let marker = block.marker {
                        Text(marker)
                            .font(font.monospacedDigit())
                            .foregroundStyle(FlowTheme.muted)
                            .frame(minWidth: marker == "•" ? nil : 18, alignment: .trailing)
                            .accessibilityHidden(marker == "•")
                    }
                    content(block)
                }
                .padding(.leading, CGFloat(block.indent) * FlowTheme.Space.lg)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .environment(\.openURL, OpenURLAction { ["http", "https"].contains($0.scheme?.lowercased()) ? .systemAction : .discarded })
    }

    @ViewBuilder
    private func content(_ block: Markdown.Block) -> some View {
        switch block.kind {
        case .text:
            words(block.text)
        case let .heading(level):
            Text(block.text)
                .font(level == 1 ? .headline.weight(.bold) : .subheadline.weight(level == 2 ? .bold : .semibold))
                .foregroundStyle(FlowTheme.ink)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, FlowTheme.Space.xxs)
                .accessibilityAddTraits(.isHeader)
        case .quote:
            words(block.text)
                .foregroundStyle(FlowTheme.muted)
                .padding(.leading, FlowTheme.Space.md)
                .overlay(alignment: .leading) { Capsule().fill(FlowTheme.borderStrong).frame(width: 2.5) }
        case .code:
            ScrollView(.horizontal, showsIndicators: false) {
                Text(block.text)
                    .font(FlowTheme.mono)
                    .foregroundStyle(FlowTheme.ink)
                    .textSelection(.enabled)
                    .fixedSize()
                    .padding(FlowTheme.Space.sm + 2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .boxed(FlowTheme.fieldGround)
        case .rule:
            FlowHairline().padding(.vertical, FlowTheme.Space.xxs)
        case let .table(rows):
            ScrollView(.horizontal, showsIndicators: false) {
                Grid(alignment: .topLeading, horizontalSpacing: FlowTheme.Space.lg, verticalSpacing: FlowTheme.Space.xs) {
                    ForEach(rows.indices, id: \.self) { i in
                        GridRow {
                            ForEach(rows[i].indices, id: \.self) { j in
                                Text(rows[i][j])
                                    .font(i == 0 ? FlowTheme.TextStyle.label : FlowTheme.TextStyle.caption)
                                    .foregroundStyle(i == 0 ? FlowTheme.ink : FlowTheme.muted)
                                    // A long one wraps, and the rest stays in reach.
                                    .frame(maxWidth: 220, alignment: .leading)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                }
                .padding(FlowTheme.Space.sm + 2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .boxed(FlowTheme.surface)
        }
    }

    private func words(_ text: AttributedString) -> some View {
        Text(text)
            .font(font)
            .foregroundStyle(FlowTheme.ink)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private extension View {
    func boxed(_ ground: Color) -> some View {
        background(ground, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
    }
}
