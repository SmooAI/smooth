import SwiftUI

/// Lightweight block-level Markdown renderer (zero external dependencies) for
/// project/agent chat messages and docs. Supports headings, fenced code blocks,
/// ordered/unordered lists, and inline bold/italic/code/links via AttributedString.
struct MarkdownBlockView: View {
    let source: String
    var font: Font = FlowTheme.TextStyle.callout

    var body: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            ForEach(Array(Self.parse(source).enumerated()), id: \.offset) { _, block in
                switch block {
                case let .heading(level, text):
                    inlineText(text)
                        .font(headingFont(level))
                        .foregroundStyle(FlowTheme.ink)
                        .padding(.top, level == 1 ? FlowTheme.Space.xs : 2)
                case let .paragraph(text):
                    inlineText(text)
                        .font(font)
                        .foregroundStyle(FlowTheme.ink)
                        .fixedSize(horizontal: false, vertical: true)
                case let .bullet(text):
                    HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                        Text("•")
                            .font(font)
                            .foregroundStyle(FlowTheme.muted)
                            .accessibilityHidden(true)
                        inlineText(text)
                            .font(font)
                            .foregroundStyle(FlowTheme.ink)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                case let .numbered(number, text):
                    HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                        Text("\(number).")
                            .font(font.monospacedDigit())
                            .foregroundStyle(FlowTheme.muted)
                            .frame(minWidth: 18, alignment: .trailing)
                        inlineText(text)
                            .font(font)
                            .foregroundStyle(FlowTheme.ink)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                case let .code(code):
                    ScrollView(.horizontal, showsIndicators: false) {
                        Text(code)
                            .font(FlowTheme.mono)
                            .foregroundStyle(FlowTheme.ink)
                            .textSelection(.enabled)
                            .padding(FlowTheme.Space.sm + 2)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func headingFont(_ level: Int) -> Font {
        switch level {
        case 1: .headline.weight(.bold)
        case 2: .subheadline.weight(.bold)
        default: .subheadline.weight(.semibold)
        }
    }

    private func inlineText(_ text: String) -> Text {
        if let parsed = try? AttributedString(
            markdown: text,
            options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        ) {
            return Text(parsed)
        }
        return Text(text)
    }

    private enum Block {
        case heading(Int, String)
        case paragraph(String)
        case bullet(String)
        case numbered(String, String)
        case code(String)
    }

    private static func parse(_ input: String) -> [Block] {
        let lines = input.replacingOccurrences(of: "\r\n", with: "\n").split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        var blocks: [Block] = []
        var paragraphLines: [String] = []
        var inCode = false
        var codeLines: [String] = []

        func flushParagraph() {
            let joined = paragraphLines.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
            if !joined.isEmpty { blocks.append(.paragraph(joined)) }
            paragraphLines.removeAll()
        }

        for raw in lines {
            let trimmed = raw.trimmingCharacters(in: .whitespaces)
            if trimmed.hasPrefix("```") {
                if inCode {
                    blocks.append(.code(codeLines.joined(separator: "\n")))
                    codeLines.removeAll()
                    inCode = false
                } else {
                    flushParagraph()
                    inCode = true
                }
                continue
            }
            if inCode {
                codeLines.append(raw)
                continue
            }
            if trimmed.isEmpty {
                flushParagraph()
                continue
            }
            if let heading = parseHeading(trimmed) {
                flushParagraph()
                blocks.append(heading)
            } else if trimmed.hasPrefix("- ") || trimmed.hasPrefix("* ") {
                flushParagraph()
                blocks.append(.bullet(String(trimmed.dropFirst(2))))
            } else if let numbered = parseNumbered(trimmed) {
                flushParagraph()
                blocks.append(numbered)
            } else {
                paragraphLines.append(raw)
            }
        }

        if inCode && !codeLines.isEmpty {
            blocks.append(.code(codeLines.joined(separator: "\n")))
        }
        flushParagraph()
        return blocks
    }

    private static func parseHeading(_ line: String) -> Block? {
        var level = 0
        for ch in line {
            if ch == "#" { level += 1 } else { break }
        }
        guard (1 ... 3).contains(level), line.dropFirst(level).hasPrefix(" ") else { return nil }
        return .heading(level, String(line.dropFirst(level + 1)).trimmingCharacters(in: .whitespaces))
    }

    private static func parseNumbered(_ line: String) -> Block? {
        guard let dot = line.firstIndex(of: ".") else { return nil }
        let prefix = line[..<dot]
        guard !prefix.isEmpty, prefix.allSatisfy(\.isNumber) else { return nil }
        let after = line.index(after: dot)
        guard after < line.endIndex, line[after] == " " else { return nil }
        let rest = String(line[line.index(after: after)...])
        return .numbered(String(prefix), rest)
    }
}
