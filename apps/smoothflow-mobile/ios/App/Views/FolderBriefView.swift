import QuickLook
import SwiftUI

/// Branch, changes, pull request and repository, as far as there are any.
struct FolderChips: View {
    let brief: FolderBrief

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.sm) {
                if let branch = brief.branch { chip("arrow.triangle.branch", branch) }
                if let changes = brief.changes { chip("pencil", changes) }
                if let pull = brief.pull, let url = brief.pullSite {
                    Link(destination: url) { chip("arrow.triangle.pull", pull.label, isLink: true) }
                        .accessibilityLabel("Pull request \(pull.label), \(pull.title)")
                        .accessibilityIdentifier("folder.pull")
                }
                if let url = brief.site, let name = brief.siteName {
                    Link(destination: url) { chip("link", name, isLink: true) }
                }
            }
        }
        .scrollClipDisabled()
    }

    private func chip(_ symbol: String, _ text: String, isLink: Bool = false) -> some View {
        HStack(spacing: FlowTheme.Space.xs) {
            Image(systemName: symbol)
                .imageScale(.small)
                .foregroundStyle(FlowTheme.muted)
                .accessibilityHidden(true)
            Text(text)
                .foregroundStyle(FlowTheme.ink)
                .underline(isLink)
        }
        .font(FlowTheme.TextStyle.caption)
        .lineLimit(1)
        .padding(.horizontal, FlowTheme.Space.md)
        .frame(minHeight: 32)
        .background(FlowTheme.surface, in: Capsule())
        .overlay(Capsule().strokeBorder(FlowTheme.border, lineWidth: 1))
        .frame(minHeight: isLink ? FlowTheme.touchTarget : nil)
        .contentShape(Rectangle())
    }
}

struct StandCard: View {
    let stand: FolderBrief.Stand

    var body: some View {
        FlowSurfaceCard {
            VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                MarkdownBlockView(source: stand.text)
                if let next = stand.next, !next.isEmpty {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Next")
                            .font(FlowTheme.TextStyle.label)
                            .foregroundStyle(FlowTheme.muted)
                        MarkdownBlockView(source: next)
                    }
                }
                Text(stand.source)
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.muted)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("folder.stands")
    }
}

/// The files made in a folder. A tap brings one over from the Mac and shows it.
struct FolderFiles: View {
    let files: [FolderBrief.File]
    let root: String
    let board: BoardStore
    @State private var fetching: String?
    @State private var refusal: String?
    @State private var showsAll = false
    @State private var quick: URL?
    @State private var text: TextFile?

    private struct TextFile: Identifiable {
        var id: String
        var title, content: String
    }

    private static let listed = 5

    var body: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            if let refusal {
                FlowInlineError(message: refusal) { self.refusal = nil }
            }
            FlowSurfaceCard(padding: 0) {
                VStack(spacing: 0) {
                    let shown = showsAll ? files : Array(files.prefix(Self.listed))
                    ForEach(shown) { file in
                        if file != shown.first { FlowHairline() }
                        row(file)
                    }
                }
            }
            if files.count > Self.listed, !showsAll {
                Button("Show all \(files.count) files") { showsAll = true }
                    .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("folder.files.all")
            }
        }
        .quickLookPreview($quick)
        .onChange(of: quick) { old, now in
            // A copy of the Mac's file stays no longer than it is looked at.
            if let old, now != old { try? FileManager.default.removeItem(at: old.deletingLastPathComponent()) }
        }
        .sheet(item: $text) { file in
            NavigationStack {
                ScrollView {
                    MarkdownBlockView(source: file.content)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(FlowTheme.Space.lg)
                }
                .background(FlowTheme.ground.ignoresSafeArea())
                .navigationTitle(file.title)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) { ShareLink(item: file.content) }
                    ToolbarItem(placement: .confirmationAction) { Button("Done") { text = nil } }
                }
            }
        }
    }

    private func row(_ file: FolderBrief.File) -> some View {
        Button { Task { await open(file) } } label: {
            HStack(spacing: FlowTheme.Space.md) {
                Image(systemName: file.symbol)
                    .foregroundStyle(FlowTheme.muted)
                    .frame(width: 24)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.title)
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.ink)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text(file.source)
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                        .lineLimit(1)
                        .truncationMode(.head)
                }
                Spacer(minLength: 0)
                if fetching == file.path { ProgressView() }
            }
            .padding(.horizontal, FlowTheme.Space.md)
            .padding(.vertical, FlowTheme.Space.sm)
            .frame(minHeight: FlowTheme.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(fetching != nil)
        .accessibilityIdentifier("folder.file.\(file.title)")
    }

    private func open(_ file: FolderBrief.File) async {
        fetching = file.path
        defer { fetching = nil }
        refusal = nil
        switch await board.file(file.path, in: root) {
        case let .failure(said): refusal = said.text
        case let .success(data):
            if file.isMarkdown { return text = TextFile(id: file.path, title: file.title, content: String(decoding: data, as: UTF8.self)) }
            do {
                let dir = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                let copy = dir.appending(path: file.title)
                try data.write(to: copy, options: .completeFileProtection)
                quick = copy
            } catch {
                refusal = "Couldn't open \(file.title): \(error.localizedDescription)"
            }
        }
    }
}

struct CommitList: View {
    let commits: [FolderBrief.Commit]

    var body: some View {
        FlowSurfaceCard {
            VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                ForEach(Array(commits.enumerated()), id: \.offset) { _, commit in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(commit.title)
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.ink)
                            .lineLimit(2)
                        Text(commit.source)
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}
