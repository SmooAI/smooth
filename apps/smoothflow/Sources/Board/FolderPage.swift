import QuickLook
import SwiftUI

/// One folder in the center: what it is, where things stand, who works there, the
/// files they made, its projects and commits. Nobody fills it in.
struct FolderPage: View {
    let root: String
    let board: Board
    let actions: BoardActions

    @State private var showsClosed = false

    private let columns = [GridItem(.adaptive(minimum: 270, maximum: 420), spacing: Theme.Space.md, alignment: .top)]

    var body: some View {
        let brief = actions.store.stories.folders[root]
        let folder = board.folders().first { $0.root == root }
        let closed = board.closedAgents().filter { $0.root == root }
        let projects = folder?.listedGoals() ?? []
        VStack(alignment: .leading, spacing: Theme.Space.xl) {
            VStack(alignment: .leading, spacing: Theme.Space.sm) {
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.md) {
                    Text(folder?.name ?? (root as NSString).lastPathComponent)
                        .font(Theme.TextStyle.pageTitle)
                        .foregroundStyle(Color(Theme.ink))
                        .accessibilityIdentifier("folder.title")
                    Spacer()
                    Button("Open a terminal here") { actions.openShell(root) }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .accessibilityIdentifier("folder.shell")
                    Button("Start an agent here") { actions.showNew(root) }
                        .buttonStyle(PresencePrimaryButtonStyle())
                        .accessibilityIdentifier("folder.start")
                }
                if let about = brief?.about, !about.isEmpty {
                    Text(about)
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }
                chips(brief)
            }

            if let stand = brief?.stands {
                section("Where things stand") { StandCard(stand: stand).frame(maxWidth: Theme.Chrome.formMaxWidth, alignment: .leading) }
            }
            if let agents = folder?.agents, !agents.isEmpty {
                section("Agents") { VStack(spacing: Theme.Space.sm) { ForEach(agents) { AgentRow(agent: $0, folder: nil, actions: actions) } } }
            }
            if !closed.isEmpty {
                section("Closed agents") {
                    VStack(alignment: .leading, spacing: Theme.Space.sm) {
                        ForEach(showsClosed ? closed : Array(closed.prefix(Board.closedListed))) { AgentRow(agent: $0, folder: nil, actions: actions) }
                        if closed.count > Board.closedListed, !showsClosed {
                            Button("Show all \(closed.count) closed agents") { showsClosed = true }
                                .buttonStyle(.plain)
                                .font(Theme.TextStyle.label)
                                .foregroundStyle(Color(Theme.ink))
                        }
                    }
                }
            }
            if let files = brief?.files, !files.isEmpty {
                section("Files") { FolderFiles(files: files) }
            }
            if !projects.isEmpty {
                section("Projects") {
                    LazyVGrid(columns: columns, alignment: .leading, spacing: Theme.Space.md) {
                        ForEach(projects) { p in
                            Button { actions.open(p.place) } label: {
                                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                                    HStack(alignment: .top, spacing: Theme.Space.sm) {
                                        StateGlyph(p.needsYou ? .ask : p.isWorking ? .on : .quiet).padding(.top, 3)
                                        Text(p.title)
                                            .font(Theme.TextStyle.cardTitle)
                                            .foregroundStyle(Color(Theme.ink))
                                            .lineLimit(2)
                                    }
                                    Text(p.card.tasksDone)
                                        .font(Theme.TextStyle.caption)
                                        .foregroundStyle(Color(Theme.muted))
                                }
                                .multilineTextAlignment(.leading)
                                .modifier(CardLook(accentAmber: p.needsYou))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            if let commits = brief?.commits, !commits.isEmpty {
                section("Recent commits") { CommitList(commits: commits) }
            }
            if brief == nil {
                Text("Reading what is here…")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
            }
        }
        .task(id: root) { await actions.store.follow(folder: root) }
    }

    private func section(_ title: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            Text(title)
                .font(Theme.TextStyle.sectionTitle)
                .foregroundStyle(Color(Theme.ink))
                .accessibilityAddTraits(.isHeader)
            content()
        }
    }

    private func chips(_ brief: FolderBrief?) -> some View {
        HStack(spacing: Theme.Space.sm) {
            Button { NSWorkspace.shared.open(URL(fileURLWithPath: root)) } label: {
                chip("folder", (root as NSString).abbreviatingWithTildeInPath, isLink: true)
            }
            .buttonStyle(.plain)
            .help("Open it in the Finder")
            if let branch = brief?.branch { chip("arrow.triangle.branch", branch) }
            if let changes = brief?.changes { chip("pencil", changes) }
            if let pull = brief?.pull, let url = brief?.pullSite {
                Link(destination: url) { chip("arrow.triangle.pull", pull.label, isLink: true) }.help(pull.title)
            }
            if let url = brief?.site, let name = brief?.siteName {
                Link(destination: url) { chip("link", name, isLink: true) }.help(url.absoluteString)
            }
        }
    }

    private func chip(_ symbol: String, _ text: String, isLink: Bool = false) -> some View {
        HStack(spacing: Theme.Space.xxs) {
            Image(systemName: symbol)
                .imageScale(.small)
                .foregroundStyle(Color(Theme.muted))
                .accessibilityHidden(true)
            Text(text)
                .foregroundStyle(Color(Theme.ink))
                .underline(isLink)
                .truncationMode(.middle)
        }
        .font(Theme.TextStyle.caption)
        .lineLimit(1)
        .padding(.horizontal, Theme.Space.sm + 2)
        .padding(.vertical, Theme.Space.xxs)
        .background(Color(Theme.surface), in: Capsule())
        .overlay(Capsule().strokeBorder(Color(Theme.border), lineWidth: 1))
        .contentShape(Capsule())
    }
}

private struct StandCard: View {
    let stand: FolderBrief.Stand

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            Prose(stand.text)
            if let next = stand.next, !next.isEmpty {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Next")
                        .font(Theme.TextStyle.label)
                        .foregroundStyle(Color(Theme.muted))
                    Prose(next)
                }
            }
            Text(stand.source)
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.faint))
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(Theme.Space.lg)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }
}

/// The files made in a folder. Markdown opens in place, the rest in Quick Look.
private struct FolderFiles: View {
    let files: [FolderBrief.File]
    @State private var showsAll = false
    @State private var quick: URL?
    @State private var opened: (path: String, text: String)?

    private static let listed = 6
    /// Far more than anybody reads here, and still quick to lay out.
    private static let read = 200_000

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            let shown = showsAll ? files : Array(files.prefix(Self.listed))
            ForEach(shown) { file in
                if file != shown.first { PresenceDivider() }
                row(file)
                if let opened, opened.path == file.path {
                    Prose(opened.text)
                        .padding(.horizontal, Theme.Space.lg + 28)
                        .padding(.vertical, Theme.Space.md)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            if files.count > Self.listed, !showsAll {
                PresenceDivider()
                Button("Show all \(files.count) files") { showsAll = true }
                    .buttonStyle(.plain)
                    .font(Theme.TextStyle.label)
                    .foregroundStyle(Color(Theme.ink))
                    .padding(Theme.Space.md)
            }
        }
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
        .quickLookPreview($quick)
    }

    private func row(_ file: FolderBrief.File) -> some View {
        let url = URL(fileURLWithPath: file.path)
        return Button { show(file) } label: {
            HStack(spacing: Theme.Space.md) {
                Image(systemName: file.symbol)
                    .foregroundStyle(Color(Theme.muted))
                    .frame(width: 20)
                    .accessibilityHidden(true)
                Text(file.title)
                    .font(Theme.TextStyle.body)
                    .foregroundStyle(Color(Theme.ink))
                    .layoutPriority(1)
                Spacer(minLength: Theme.Space.sm)
                Text(file.source)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.faint))
                    .truncationMode(.head)
            }
            .lineLimit(1)
            .padding(.horizontal, Theme.Space.lg)
            .padding(.vertical, Theme.Space.sm)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu {
            Button("Open") { NSWorkspace.shared.open(url) }
            Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
        }
        .help(file.path)
        .accessibilityIdentifier("folder.file.\(file.title)")
    }

    private func show(_ file: FolderBrief.File) {
        if opened?.path == file.path { return opened = nil }
        guard file.isMarkdown, let text = try? String(contentsOfFile: file.path, encoding: .utf8) else { return quick = URL(fileURLWithPath: file.path) }
        opened = (file.path, text.count > Self.read ? text.prefix(Self.read) + "\n\n…" : text)
    }
}

private struct CommitList: View {
    let commits: [FolderBrief.Commit]

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            ForEach(Array(commits.enumerated()), id: \.offset) { _, commit in
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.md) {
                    Text(commit.title)
                        .font(Theme.TextStyle.body)
                        .foregroundStyle(Color(Theme.ink))
                    Spacer(minLength: Theme.Space.sm)
                    Text(commit.source)
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.faint))
                        .fixedSize()
                }
                .lineLimit(1)
            }
        }
    }
}
