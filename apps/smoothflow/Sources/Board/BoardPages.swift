import SwiftUI

/// What takes the whole center: the overview, or the form for a new project.
struct BoardPage: View {
    @MainActor
    @Observable
    final class Shown { var page: CenterViewController.Page? }

    let shown: Shown
    @ObservedObject var store: BoardStore
    let actions: BoardActions
    let form: NewProject

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                Group {
                    if let board = store.board {
                        if shown.page == .new { NewProjectPage(form: form, board: board, actions: actions) } else { HomePage(board: board, actions: actions) }
                    } else {
                        Text(store.problem ?? "Reading your projects…").foregroundStyle(.secondary)
                    }
                }
                .padding(28).frame(maxWidth: 980, alignment: .leading).frame(maxWidth: .infinity)
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) { if shown.page == .new, store.board != nil { StartBar(form: form, actions: actions) } }
        .overlay(alignment: .top) { NoticeBar(actions: actions).frame(maxWidth: 560) }
        .background(Color(nsColor: .windowBackgroundColor))
    }
}

struct HomePage: View {
    let board: Board
    let actions: BoardActions

    private let columns = [GridItem(.adaptive(minimum: 260), spacing: 14, alignment: .top)]

    var body: some View {
        let asks = board.asks
        let all = board.projects
        let open = all.filter { !$0.card.isDone }
        let busy = open.filter { !$0.crew.isEmpty }
        let finished = all.filter(\.card.isDone)
        VStack(alignment: .leading, spacing: 14) {
            Text(asks.isEmpty ? "Nothing needs you" : "\(counted(asks.count, "question")) \(asks.count == 1 ? "needs" : "need") you").font(.largeTitle.bold())
                .accessibilityIdentifier("home.title")
            Text(asks.isEmpty ? "When an agent has a question, it shows up here." : "Everything else is running on its own.").foregroundStyle(.secondary)
            ForEach(asks) { QuestionCard(ask: $0, actions: actions, isListed: true) }

            Text(busy.isEmpty ? "Projects" : "Projects in progress").font(.title2.bold()).padding(.top, 10)
            if all.isEmpty { Text("A project is a goal that agents plan, split up and work on together.").foregroundStyle(.secondary) }
            LazyVGrid(columns: columns, alignment: .leading, spacing: 14) {
                ForEach(busy.isEmpty ? Array(open.prefix(6)) : busy) { p in
                    card(id: p.card.id) { actions.open(p.place) } content: {
                        Text(p.title).font(.headline)
                        if p.card.total > 0 { ProgressView(value: Double(p.card.done), total: Double(p.card.total)).tint(Color(Theme.teal)).accessibilityHidden(true) }
                        Text("\(p.card.tasksDone) · \(p.repo)").font(.caption).foregroundStyle(.secondary)
                        Text(p.crew.isEmpty ? "Nobody is on it" : p.crew.map { "\($0.name) on \($0.harnessName)" }.joined(separator: ", ")).font(.caption).foregroundStyle(.secondary)
                    }
                }
                card(id: "new", action: actions.showNew) {
                    Text("+ New project").font(.headline)
                    Text("Say what you want. An agent plans it and gets going.").font(.caption).foregroundStyle(.secondary)
                }
            }
            if !finished.isEmpty {
                Text("Finished this week").font(.title2.bold()).padding(.top, 10)
                LazyVGrid(columns: columns, alignment: .leading, spacing: 14) {
                    ForEach(finished) { p in
                        card(id: p.card.id) { actions.open(p.place) } content: {
                            HStack(alignment: .firstTextBaseline, spacing: 4) { StateGlyph(.done); Text(p.title).font(.headline) }
                            Text("\(p.card.ago) ago · \(p.repo)").font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
    }

    private func card(id: String, action: @escaping () -> Void, @ViewBuilder content: () -> some View) -> some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 8, content: content).multilineTextAlignment(.leading).modifier(CardLook())
        }
        .buttonStyle(.plain).accessibilityIdentifier("home.card.\(id)")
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
        HStack(spacing: 12) {
            PrimaryButton(title: form.isBusy ? "Starting…" : "Start", isEnabled: form.canStart) { Task { await form.start(actions) } }
                .controlSize(.large).keyboardShortcut(.return, modifiers: .command).accessibilityIdentifier("new.start")
            if let problem = form.problem {
                Text(problem).foregroundStyle(.red).textSelection(.enabled).lineLimit(3)
            } else {
                Text(form.title.trimmed.isEmpty ? "Give it a name first." : "⌘↩").foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 28).padding(.vertical, 12).frame(maxWidth: 980, alignment: .leading).frame(maxWidth: .infinity)
        .background(.bar)
        .overlay(alignment: .top) { Divider() }
    }
}

struct NewProjectPage: View {
    @Bindable var form: NewProject
    let board: Board
    let actions: BoardActions
    @FocusState private var isNaming: Bool
    @State private var isChoosing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("New project").font(.largeTitle.bold()).accessibilityIdentifier("new.title")
            Text("An agent plans it, splits it into tasks, gets others to help, and asks you when it needs a decision.").foregroundStyle(.secondary)

            Text("Project name").font(.headline)
            TextField("Project name", text: $form.title, prompt: Text("")).focused($isNaming).disabled(form.isMade).accessibilityIdentifier("new.name")
            Text("What should it achieve?").font(.headline)
            TextEditor(text: $form.goal).font(.body).frame(height: 110).scrollContentBackground(.hidden).padding(6)
                .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 7))
                .overlay(RoundedRectangle(cornerRadius: 7).stroke(.quaternary))
                .accessibilityIdentifier("new.goal")
            Text("Where").font(.headline)
            FolderFields(dir: $form.dir, trust: $form.trust, known: board.repos.map(\.root), isFixed: form.isMade)

            Text("Who works on it").font(.title2.bold()).padding(.top, 10)
            Text("The leader gives helpers work when it needs them. Picking them here is your permission for that; a helper costs nothing until then.")
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            if let teams = form.teams {
                TemplateGrid(teams: teams, picked: form.chosen) { form.team = $0 }
                DisclosureGroup(isExpanded: $isChoosing) {
                    TeamFields(team: Binding { form.chosen } set: { form.team = $0 }, teams: teams).padding(.top, 8).frame(maxWidth: 460, alignment: .leading).frame(maxWidth: .infinity, alignment: .leading)
                } label: {
                    Button("Choose the harness and model of each agent") { isChoosing.toggle() }.buttonStyle(.plain).accessibilityIdentifier("new.choose")
                }
            } else if form.problem == nil {
                Text("Asking which models there are…").foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: 760, alignment: .leading)
        .onAppear { isNaming = true }
        .task { await form.prepare(actions.store) }
    }
}
