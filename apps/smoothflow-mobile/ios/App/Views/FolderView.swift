import SwiftUI

/// One folder: what it is, where things stand, who works there, the files they
/// made, its projects and the tasks somebody has started.
struct FolderView: View {
    let client: FlowClient
    let root: String
    var onStarted: (HomeRoute) -> Void = { _ in }
    @State private var starts = false
    @State private var showsClosed = false
    @State private var showsOlder = false

    private var folder: Folder? { client.board.board?.folders().first { $0.root == root } }

    var body: some View {
        ScrollView {
            if let folder {
                content(folder)
                    .padding(.horizontal, FlowTheme.Space.lg)
                    .padding(.bottom, FlowTheme.Space.lg)
            } else {
                Text("This folder is not on your Mac's board any more.")
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .padding(FlowTheme.Space.lg)
            }
        }
        .accessibilityIdentifier("folder.page")
        .background(FlowTheme.ground.ignoresSafeArea())
        .navigationBarTitleDisplayMode(.inline)
        .sheet(isPresented: $starts) { StartSheet(client: client, root: root, onStarted: onStarted) }
        .task { await client.board.follow() }
        .task(id: root) { await client.board.follow(folder: root) }
    }

    @ViewBuilder
    private func content(_ folder: Folder) -> some View {
        let listed = folder.listedGoals()
        let older = folder.goals.filter { !listed.contains($0) }
        let work = folder.recentWork()
        let brief = client.board.folders[root]
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            VStack(alignment: .leading, spacing: 2) {
                Text(folder.name)
                    .font(FlowTheme.TextStyle.pageTitle)
                    .foregroundStyle(FlowTheme.ink)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("folder.title")
                if !folder.lastActive().isEmpty {
                    Text("Last worked in: \(folder.lastActive())")
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                }
                if let about = brief?.about, !about.isEmpty {
                    Text(about)
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.muted)
                        .padding(.top, FlowTheme.Space.xs)
                        .accessibilityIdentifier("folder.about")
                }
            }
            if let brief, brief.branch != nil || brief.site != nil { FolderChips(brief: brief) }
            Button("Start an agent here") { starts = true }
                .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                .accessibilityIdentifier("folder.start")

            if let stand = brief?.stands {
                title("Where things stand")
                StandCard(stand: stand)
            }
            if !folder.agents.isEmpty {
                title("Agents")
                ForEach(folder.agents) { AgentSummaryRow(agent: $0, board: client.board) }
            }
            let closed = client.board.board?.closedAgents().filter { $0.root == folder.root } ?? []
            if !closed.isEmpty {
                title("Closed agents")
                ForEach(closed.prefix(Board.closedListed)) { AgentSummaryRow(agent: $0, board: client.board) }
                if closed.count > Board.closedListed {
                    FoldLine(title: "Older closed agents", count: closed.count - Board.closedListed, isOpen: $showsClosed)
                    if showsClosed { ForEach(closed.dropFirst(Board.closedListed)) { AgentSummaryRow(agent: $0, board: client.board) } }
                }
            }
            if let files = brief?.files, !files.isEmpty {
                title("Files")
                FolderFiles(files: files, root: root, board: client.board)
            }
            if !listed.isEmpty {
                title("Projects")
                ForEach(listed) { goal($0) }
            }
            if !work.isEmpty {
                title("Started tasks")
                ForEach(work, id: \.id) { task($0) }
            }
            if let commits = brief?.commits, !commits.isEmpty {
                title("Recent commits")
                CommitList(commits: commits)
            }
            if !older.isEmpty {
                FoldLine(title: "Older projects", count: older.count, isOpen: $showsOlder)
                if showsOlder { ForEach(older) { goal($0) } }
            }
        }
    }

    private func title(_ text: String) -> some View {
        Text(text)
            .font(FlowTheme.TextStyle.sectionTitle)
            .foregroundStyle(FlowTheme.ink)
            .padding(.top, FlowTheme.Space.xs)
            .accessibilityAddTraits(.isHeader)
    }

    private func goal(_ project: Project) -> some View {
        NavigationLink(value: HomeRoute.project(root: project.root, id: project.card.id)) { ProjectSummaryCard(project: project) }
            .buttonStyle(.plain)
    }

    private func task(_ card: Board.Card) -> some View {
        let title = WorkName.of(card.title)
        return NavigationLink(value: HomeRoute.pearl(LoosePearl(root: root, id: card.id, title: title, isFinished: false))) {
            FlowSurfaceCard(padding: FlowTheme.Space.md) {
                HStack(spacing: FlowTheme.Space.sm) {
                    StateIndicator(kind: card.who?.isLive == true ? .on : .quiet)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title)
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.ink)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                        Text(card.who.flatMap { $0.isLive ? $0.name : nil } ?? "Nobody on this now")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                    }
                    Spacer(minLength: 0)
                }
            }
        }
        .buttonStyle(.plain)
    }
}
