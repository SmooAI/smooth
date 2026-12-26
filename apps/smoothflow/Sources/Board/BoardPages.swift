import SwiftUI

/// What takes the whole center: the overview, the pearls, a folder, or the form
/// for a new project.
struct BoardPage: View {
    @MainActor
    @Observable
    final class Shown { var page: CenterViewController.Page? }

    let shown: Shown
    @ObservedObject var store: BoardStore
    let actions: BoardActions
    let form: NewProject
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
                        case .new: NewProjectPage(form: form, board: board, actions: actions)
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
        .safeAreaInset(edge: .bottom, spacing: 0) { if shown.page == .new, store.board != nil { StartBar(form: form, actions: actions) } }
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
                    NewProjectCard(action: actions.showNew)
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

private struct NewProjectCard: View {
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
                    Text("New project")
                        .font(Theme.TextStyle.cardTitle)
                        .foregroundStyle(Color(Theme.ink))
                }
                Text("Say what you want. An agent plans it and gets going.")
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

/// The form for a new project. Kept outside the view, so what was typed is still
/// there after a look at something else.
@MainActor
@Observable
final class NewProject {
    var title = ""
    var goal = ""
    var dir = UserDefaults.standard.string(forKey: folderKey) ?? ""
    var trust = false
    var team: Team?
    private(set) var teams: Teams?
    private(set) var problem: String?
    private(set) var isBusy = false
    /// Made, but its agent didn't start yet.
    private(set) var made: (root: String, id: String)?

    static let folderKey = "board.folder"

    var chosen: Team { team ?? teams?.templates.first { !$0.isMine && $0.missing.isEmpty }?.team ?? .alone }
    var canStart: Bool { !isBusy && teams != nil && ![title, goal, dir].contains { $0.trimmed.isEmpty } }

    func prepare(_ store: BoardStore) async {
        let board = store.board
        if dir.isEmpty { dir = board?.projects.first?.root ?? board?.repos.first?.root ?? "" }
        switch await store.teams(root: board?.repos.first?.root) {
        case let .success(t): teams = t
        case let .failure(said): problem = said.text
        }
    }

    func start(_ actions: BoardActions) async {
        isBusy = true
        problem = nil
        defer { isBusy = false }
        let folder = dir.trimmed
        var theirs = chosen
        theirs.dir = folder
        theirs.trust = trust
        // Trying again after a failed start must not make a second project, and
        // the team may be what has to change.
        if let made {
            guard await actions.act("team", BoardStore.TeamBody(root: made.root, id: made.id, team: theirs)) != nil else { return }
        } else {
            switch await actions.store.act("create", BoardStore.CreateBody(root: folder, title: title.trimmed, about: goal.trimmed, team: theirs)) {
            case let .success(a):
                guard let root = a.root, let id = a.id else { problem = "Can't read what th says. Update SmoothFlow or th."; return }
                made = (root, id)
                UserDefaults.standard.set(folder, forKey: Self.folderKey)
            case let .failure(said):
                problem = said.text
                return
            }
        }
        guard let place = made, await actions.act("start", BoardStore.StartBody(root: place.root, id: place.id, said: goal.trimmed)) != nil else { return }
        (title, goal, trust, team, made) = ("", "", false, nil, nil)
        actions.open(.project(root: place.root, id: place.id))
    }

    var isMade: Bool { made != nil }
}

/// Start, always in sight however long the form is.
struct StartBar: View {
    @Bindable var form: NewProject
    let actions: BoardActions

    var body: some View {
        HStack(spacing: Theme.Space.md) {
            PrimaryButton(title: form.isBusy ? "Starting…" : "Start", isEnabled: form.canStart) { Task { await form.start(actions) } }
                .controlSize(.large)
                .keyboardShortcut(.return, modifiers: .command)
                .accessibilityIdentifier("new.start")
            if let problem = form.problem {
                Text(problem)
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.danger))
                    .textSelection(.enabled)
                    .lineLimit(3)
            } else {
                Text(form.title.trimmed.isEmpty ? "Give it a name first." : "⌘↩")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
            }
        }
        .padding(.horizontal, Theme.Space.xxl)
        .padding(.vertical, Theme.Space.md)
        .frame(maxWidth: Theme.Chrome.pageMaxWidth, alignment: .leading)
        .frame(maxWidth: .infinity)
        .background(Color(Theme.panelGround))
        .overlay(alignment: .top) { PresenceDivider() }
    }
}

struct NewProjectPage: View {
    @Bindable var form: NewProject
    let board: Board
    let actions: BoardActions
    @FocusState private var isNaming: Bool
    @FocusState private var isWritingGoal: Bool
    @State private var isChoosing = false

    var body: some View {
        let fieldShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.xl) {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Text("New project")
                    .font(Theme.TextStyle.pageTitle)
                    .foregroundStyle(Color(Theme.ink))
                    .accessibilityIdentifier("new.title")
                Text("An agent plans it, splits it into tasks, gets others to help, and asks you when it needs a decision.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
            }

            VStack(alignment: .leading, spacing: Theme.Space.lg) {
                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text("Project name")
                        .font(Theme.TextStyle.label.weight(.semibold))
                        .foregroundStyle(Color(Theme.ink))
                    TextField("Project name", text: $form.title, prompt: Text("e.g. Faster login").foregroundStyle(Color(Theme.faint)))
                        .textFieldStyle(.plain)
                        .font(Theme.TextStyle.body)
                        .foregroundStyle(Color(Theme.ink))
                        .padding(.horizontal, Theme.Space.md)
                        .padding(.vertical, Theme.Space.sm + 1)
                        .background(Color(Theme.fieldGround), in: fieldShape)
                        .overlay(fieldShape.strokeBorder(Color(isNaming ? Theme.borderFocused : Theme.borderStrong), lineWidth: 1))
                        .focused($isNaming)
                        .disabled(form.isMade)
                        .accessibilityIdentifier("new.name")
                }

                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text("What should it achieve?")
                        .font(Theme.TextStyle.label.weight(.semibold))
                        .foregroundStyle(Color(Theme.ink))
                    ZStack(alignment: .topLeading) {
                        if form.goal.isEmpty {
                            Text("Describe the outcome, constraints, or what done looks like…")
                                .font(Theme.TextStyle.body)
                                .foregroundStyle(Color(Theme.faint))
                                .padding(.horizontal, Theme.Space.md + 3)
                                .padding(.vertical, Theme.Space.sm + 2)
                                .allowsHitTesting(false)
                        }
                        TextEditor(text: $form.goal)
                            .font(Theme.TextStyle.body)
                            .foregroundStyle(Color(Theme.ink))
                            .focused($isWritingGoal)
                            .scrollContentBackground(.hidden)
                            .padding(.horizontal, Theme.Space.sm)
                            .padding(.vertical, Theme.Space.xs)
                            .accessibilityIdentifier("new.goal")
                    }
                    .frame(height: 116)
                    .background(Color(Theme.fieldGround), in: fieldShape)
                    .overlay(fieldShape.strokeBorder(Color(isWritingGoal ? Theme.borderFocused : Theme.borderStrong), lineWidth: 1))
                }

                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text("Where")
                        .font(Theme.TextStyle.label.weight(.semibold))
                        .foregroundStyle(Color(Theme.ink))
                    FolderFields(dir: $form.dir, trust: $form.trust, known: board.repos.map(\.root), isFixed: form.isMade)
                }
            }
            .padding(Theme.Space.lg)
            .background(Color(Theme.surface), in: RoundedRectangle(cornerRadius: Theme.Radius.xl, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.xl, style: .continuous).strokeBorder(Color(Theme.border), lineWidth: 1))

            VStack(alignment: .leading, spacing: Theme.Space.md) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text("Who works on it")
                        .font(Theme.TextStyle.sectionTitle)
                        .foregroundStyle(Color(Theme.ink))
                    Text("The leader gives helpers work when it needs them. Picking them here is your permission for that; a helper costs nothing until then.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }

                if let teams = form.teams {
                    TemplateGrid(teams: teams, picked: form.chosen) { form.team = $0 }
                    DisclosureGroup(isExpanded: $isChoosing) {
                        TeamFields(team: Binding { form.chosen } set: { form.team = $0 }, teams: teams)
                            .padding(.top, Theme.Space.md)
                            .frame(maxWidth: 500, alignment: .leading)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } label: {
                        Button("Choose the harness and model of each agent") { isChoosing.toggle() }
                            .buttonStyle(.plain)
                            .font(Theme.TextStyle.label)
                            .foregroundStyle(Color(Theme.muted))
                            .accessibilityIdentifier("new.choose")
                    }
                    .padding(.top, Theme.Space.xxs)
                } else if form.problem == nil {
                    Text("Asking which models there are…")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                }
            }
        }
        .frame(maxWidth: Theme.Chrome.formMaxWidth, alignment: .leading)
        .onAppear { isNaming = true }
        .task { await form.prepare(actions.store) }
    }
}
