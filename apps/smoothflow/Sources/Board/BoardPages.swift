import SwiftUI

/// What takes the whole center: the overview, the pearls, a folder, or the page
/// where something new starts.
struct BoardPage: View {
    @MainActor
    @Observable
    final class Shown { var page: CenterViewController.Page? }

    let shown: Shown
    @ObservedObject var store: BoardStore
    let actions: BoardActions
    var leave: () -> Void = {}

    var body: some View {
        if shown.page == .pearls { PearlsPage(store: store, actions: actions, leave: leave) } else { page }
    }

    private var page: some View {
        VStack(spacing: 0) {
            ScrollView {
                Group {
                    if let board = store.board {
                        switch shown.page {
                        case .new: StartPage(form: actions.form, board: board, actions: actions)
                        case let .folder(root): FolderPage(root: root, board: board, actions: actions).id(root)
                        default: HomePage(board: board, actions: actions)
                        }
                    } else {
                        Text(store.problem ?? "Reading your projects…")
                            .font(Theme.TextStyle.callout)
                            .foregroundStyle(Color(Theme.muted))
                    }
                }
                .padding(.horizontal, Theme.Space.xxl)
                .padding(.vertical, Theme.Space.xl + Theme.Space.xxs)
                .frame(maxWidth: Theme.Chrome.pageMaxWidth, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) { if shown.page == .new, store.board != nil { StartBar(form: actions.form, actions: actions) } }
        .overlay(alignment: .top) { NoticeBar(actions: actions).frame(maxWidth: 560) }
        .background(Color(Theme.ground))
    }
}

struct HomePage: View {
    let board: Board
    let actions: BoardActions

    private let columns = [GridItem(.adaptive(minimum: 270, maximum: 420), spacing: Theme.Space.md, alignment: .top)]

    var body: some View {
        let asks = board.asks
        let all = board.projects
        let open = all.filter { !$0.card.isDone }
        let busy = open.filter { !$0.crew.isEmpty }
        let finished = all.filter(\.card.isDone)
        let shownProjects = busy.isEmpty ? Array(open.filter { Folder.isRecent($0.card.activeAt ?? 0, now: .now) }.prefix(6)) : busy
        let workingAgents = board.agents.filter(\.isWorking).count

        VStack(alignment: .leading, spacing: Theme.Space.xl) {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.md) {
                    Text(asks.isEmpty ? "Nothing needs you" : "\(counted(asks.count, "question")) \(asks.count == 1 ? "needs" : "need") you")
                        .font(Theme.TextStyle.pageTitle)
                        .foregroundStyle(Color(Theme.ink))
                        .accessibilityIdentifier("home.title")
                    Spacer()
                    if workingAgents > 0 {
                        HStack(spacing: Theme.Space.xs) {
                            StateIndicator(kind: .on)
                            Text("\(counted(workingAgents, "agent")) working")
                                .font(Theme.TextStyle.caption.weight(.medium))
                                .foregroundStyle(Color(Theme.muted))
                                .monospacedDigit()
                        }
                        .padding(.horizontal, Theme.Space.md)
                        .padding(.vertical, Theme.Space.xs)
                        .background(Color(Theme.surface), in: Capsule())
                        .overlay(Capsule().strokeBorder(Color(Theme.border), lineWidth: 1))
                    }
                }
                Text(asks.isEmpty ? "When an agent has a question, it shows up here." : "Everything else is running on its own.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
            }

            if !asks.isEmpty {
                VStack(alignment: .leading, spacing: Theme.Space.md) {
                    ForEach(asks) { QuestionCard(ask: $0, actions: actions, isListed: true) }
                }
                .frame(maxWidth: Theme.Chrome.formMaxWidth, alignment: .leading)
            }

            VStack(alignment: .leading, spacing: Theme.Space.md) {
                sectionHeading(busy.isEmpty ? "Projects" : "Projects in progress", count: shownProjects.count)
                if shownProjects.isEmpty {
                    Text("A project is a goal that agents plan, split up and work on together.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                }
                LazyVGrid(columns: columns, alignment: .leading, spacing: Theme.Space.md) {
                    ForEach(shownProjects) { p in
                        card(id: p.card.id, accentAmber: p.needsYou) { actions.open(p.place) } content: {
                            HStack(alignment: .top, spacing: Theme.Space.sm) {
                                StateGlyph(p.needsYou ? .ask : p.isWorking ? .on : .quiet)
                                    .padding(.top, 3)
                                Text(p.title)
                                    .font(Theme.TextStyle.cardTitle)
                                    .foregroundStyle(Color(Theme.ink))
                                    .lineLimit(2)
                                Spacer(minLength: Theme.Space.xs)
                                Text(p.repo)
                                    .font(Theme.TextStyle.micro)
                                    .foregroundStyle(Color(Theme.muted))
                                    .padding(.horizontal, Theme.Space.sm)
                                    .padding(.vertical, 2)
                                    .background(Color(Theme.surfaceElevated), in: Capsule())
                            }
                            if p.card.total > 0 {
                                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                                    ProgressBar(done: p.card.done, total: p.card.total, isAsking: p.needsYou)
                                    Text(p.card.tasksDone)
                                        .font(Theme.TextStyle.caption)
                                        .monospacedDigit()
                                        .foregroundStyle(Color(Theme.muted))
                                }
                            } else {
                                Text(p.card.tasksDone)
                                    .font(Theme.TextStyle.caption)
                                    .foregroundStyle(Color(Theme.muted))
                            }
                            Spacer(minLength: Theme.Space.xxs)
                            Text(p.crew.isEmpty ? "Nobody is on it" : p.crew.map { "\($0.name) on \($0.harnessName)" }.joined(separator: " · "))
                                .font(Theme.TextStyle.caption)
                                .foregroundStyle(Color(Theme.faint))
                                .lineLimit(2)
                        }
                    }
                    StartCard { actions.showNew(nil) }
                }
            }

            let closed = board.closedAgents().prefix(Board.closedListed)
            if !closed.isEmpty {
                VStack(alignment: .leading, spacing: Theme.Space.md) {
                    sectionHeading("Pick up where you left off", count: 0)
                    VStack(spacing: Theme.Space.sm) {
                        ForEach(closed) { AgentRow(agent: $0, folder: folder(of: $0), actions: actions) }
                    }
                }
            }

            if !finished.isEmpty {
                VStack(alignment: .leading, spacing: Theme.Space.md) {
                    sectionHeading("Finished this week", count: finished.count)
                    LazyVGrid(columns: columns, alignment: .leading, spacing: Theme.Space.md) {
                        ForEach(finished) { p in
                            card(id: p.card.id) { actions.open(p.place) } content: {
                                HStack(alignment: .top, spacing: Theme.Space.sm) {
                                    StateGlyph(.done)
                                        .padding(.top, 3)
                                    Text(p.title)
                                        .font(Theme.TextStyle.cardTitle)
                                        .foregroundStyle(Color(Theme.ink))
                                        .lineLimit(2)
                                    Spacer(minLength: Theme.Space.xs)
                                    Text(p.repo)
                                        .font(Theme.TextStyle.micro)
                                        .foregroundStyle(Color(Theme.faint))
                                        .padding(.horizontal, Theme.Space.sm)
                                        .padding(.vertical, 2)
                                        .background(Color(Theme.surfaceElevated), in: Capsule())
                                }
                                Spacer(minLength: Theme.Space.xs)
                                Text("\(p.card.ago) ago")
                                    .font(Theme.TextStyle.caption)
                                    .foregroundStyle(Color(Theme.faint))
                            }
                        }
                    }
                }
            }
        }
    }

    private func folder(of a: Agent) -> String? { board.repos.first { $0.root == a.root }?.project }

    private func sectionHeading(_ title: String, count: Int) -> some View {
        HStack(spacing: Theme.Space.sm) {
            Text(title)
                .font(Theme.TextStyle.sectionTitle)
                .foregroundStyle(Color(Theme.ink))
            if count > 0 {
                Text("\(count)")
                    .font(Theme.TextStyle.micro.weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(Color(Theme.muted))
                    .padding(.horizontal, Theme.Space.sm)
                    .padding(.vertical, 2)
                    .background(Color(Theme.surfaceElevated), in: Capsule())
            }
        }
    }

    private func card(id: String, accentAmber: Bool = false, action: @escaping () -> Void, @ViewBuilder content: () -> some View) -> some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: Theme.Space.sm, content: content)
                .multilineTextAlignment(.leading)
                .frame(minHeight: Theme.Chrome.cardMinHeight, alignment: .topLeading)
                .modifier(CardLook(accentAmber: accentAmber))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("home.card.\(id)")
    }
}

/// An agent and what it is or was on. One that has closed has a button to go on.
struct AgentRow: View {
    let agent: Agent
    let folder: String?
    let actions: BoardActions

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        HStack(spacing: Theme.Space.md) {
            Button { actions.open(.agent(agent.name)) } label: {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: Theme.Space.sm) {
                        if agent.isLive { StateGlyph(agent) }
                        Text(agent.name)
                            .font(Theme.TextStyle.cardTitle)
                            .foregroundStyle(Color(Theme.ink))
                        Text([folder, agent.harnessName, agent.doing].compactMap { $0 }.joined(separator: " · "))
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.faint))
                    }
                    if !agent.summary.isEmpty {
                        Text(agent.summary)
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.muted))
                    }
                }
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("home.closed.\(agent.name)")
            if !agent.isLive { ResumeButton(agent: agent, actions: actions).buttonStyle(PresenceSecondaryButtonStyle()) }
        }
        .padding(Theme.Space.md)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }
}

private struct ProgressBar: View {
    let done: Int
    let total: Int
    var isAsking = false

    var body: some View {
        let ratio = total > 0 ? min(1, max(0, CGFloat(done) / CGFloat(total))) : 0
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(Color(Theme.selection))
                if ratio > 0 {
                    Capsule()
                        .fill(Color(isAsking ? Theme.amber : Theme.online))
                        .frame(width: max(4, geo.size.width * ratio))
                }
            }
        }
        .frame(height: 4)
        .accessibilityHidden(true)
    }
}

private struct StartCard: View {
    let action: () -> Void
    @State private var isOver = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        Button(action: action) {
            VStack(alignment: .leading, spacing: Theme.Space.sm) {
                HStack(spacing: Theme.Space.sm) {
                    Image(systemName: "plus")
                        .font(Theme.TextStyle.caption.weight(.semibold))
                        .foregroundStyle(Color(Theme.ink))
                        .frame(width: 22, height: 22)
                        .background(Color(Theme.surfaceElevated), in: RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous))
                    Text("Start something new")
                        .font(Theme.TextStyle.cardTitle)
                        .foregroundStyle(Color(Theme.ink))
                }
                Text("Say what you want. An agent gets going right away.")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(Theme.Space.lg)
            .frame(maxWidth: .infinity, minHeight: Theme.Chrome.cardMinHeight, maxHeight: .infinity, alignment: .topLeading)
            .background(Color(isOver ? Theme.surface : Theme.panelGround), in: shape)
            .overlay(shape.strokeBorder(Color(isOver ? Theme.borderFocused : Theme.borderStrong), style: StrokeStyle(lineWidth: 1, dash: [5, 4])))
            .contentShape(shape)
            .onHover { isOver = $0 }
            .animation(Theme.transition(reduceMotion: reduceMotion), value: isOver)
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("home.card.new")
    }
}
