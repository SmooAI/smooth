import SwiftUI

/// The panel beside the terminals: what a project or an agent was told, does and
/// has changed.
struct BoardPanel: View {
    /// What it is about. A class, so the view and its state stay when it changes.
    @MainActor
    @Observable
    final class Subject { var place: BoardPlace? }

    let subject: Subject
    @ObservedObject var store: BoardStore
    let actions: BoardActions

    var body: some View {
        VStack(spacing: 0) {
            if let place = subject.place { page(place).id(place) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .overlay(alignment: .top) { NoticeBar(actions: actions) }
    }

    @ViewBuilder
    private func page(_ place: BoardPlace) -> some View {
        if let board = store.board {
            switch place {
            case .project:
                if let p = board.projects.first(where: { $0.place == place }) {
                    ProjectPanel(project: p, board: board, actions: actions)
                } else {
                    gone("This project finished more than a week ago, or is gone.")
                }
            case let .agent(name):
                if let who = board.agent(name) { AgentPanel(job: board.job(of: who), board: board, actions: actions) } else { gone("\(name) isn't running.") }
            }
        } else {
            gone(store.problem ?? "Reading your projects…")
        }
    }

    private func gone(_ what: String) -> some View {
        Text(what).foregroundStyle(.secondary).multilineTextAlignment(.center).padding(24).frame(maxHeight: .infinity)
    }
}

private enum PanelTab: String { case chat = "Chat", tasks = "Tasks", task = "Task", team = "Team", docs = "Docs", changes = "Changes" }

private struct Tabs<Content: View>: View {
    let all: [PanelTab]
    @ViewBuilder let content: (PanelTab) -> Content
    @AppStorage("board.tab") private var picked = PanelTab.chat

    var body: some View {
        // An agent has a task where a project has tasks.
        let shown = all.contains(picked) ? picked : picked == .task || picked == .tasks ? all[1] : .chat
        HStack(spacing: 16) {
            ForEach(all, id: \.self) { tab in
                Button { picked = tab } label: {
                    Text(tab.rawValue).font(.callout).fontWeight(tab == shown ? .semibold : nil).foregroundStyle(tab == shown ? .primary : .secondary)
                        .padding(.vertical, 6)
                        .overlay(alignment: .bottom) { if tab == shown { Rectangle().fill(Color(Theme.teal)).frame(height: 2) } }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("panel.tab.\(tab.rawValue)").accessibilityAddTraits(tab == shown ? .isSelected : [])
            }
        }
        .padding(.horizontal, 12).frame(maxWidth: .infinity, alignment: .leading)
        Divider()
        content(shown).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

/// A list that scrolls, for every tab but the chat.
private struct Page<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        ScrollView { LazyVStack(alignment: .leading, spacing: 12) { content }.padding(12).frame(maxWidth: .infinity, alignment: .leading) }
    }
}

private func none(_ text: String) -> some View { Text(text).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }

struct ProjectPanel: View {
    let project: Project
    let board: Board
    let actions: BoardActions

    private var key: Stories.Key { .init(root: project.root, id: project.card.id) }

    var body: some View {
        let card = project.card
        let story = actions.store.stories.known[key]
        VStack(alignment: .leading, spacing: 2) {
            ProjectName(project: project, actions: actions)
            Text([card.references, project.repo, card.tasksDone, card.isDone ? "finished" : lead.map { "led by \($0)" } ?? "nobody is on it"].joined(separator: " · "))
                .font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .task { await actions.store.follow(key) }
        Tabs(all: [.chat, .tasks, .team, .docs, .changes]) { tab in
            switch tab {
            case .tasks, .task: TasksPage(project: project, board: board, story: story, actions: actions)
            case .team: Page { TeamPage(project: project, story: story, lead: lead, actions: actions) }
            case .docs: DocsPage(story: story)
            case .changes: ChangesPage(story: story)
            case .chat: chat(story)
            }
        }
    }

    /// The leader, while it runs.
    private var lead: String? { project.crew.first { $0.name == project.lead }?.name }

    private func chat(_ story: Story?) -> some View {
        VStack(spacing: 0) {
            StoryLog(about: story?.about ?? "", lines: story?.lines) {
                if story == nil, let problem = actions.store.stories.problem { none(problem) }
                ForEach(board.asks.filter { $0.project?.id == project.card.id }) { QuestionCard(ask: $0, actions: actions, reread: [key]) }
            }
            Divider()
            Composer(crew: project.crew, actions: actions, draftId: "to:\(project.card.id)", start: "Tell a new leader how to go on", own: story?.team?.lead.runsOn,
                     send: { to, said in
                         await actions.act("send", BoardStore.SendBody(root: project.root, to: to, body: said, about: project.card.id), then: [key]) != nil
                     },
                     begin: { said, on in
                         await actions.act("start", BoardStore.StartBody(root: project.root, id: project.card.id, said: said, on: on), then: [key]) != nil
                     })
                     .padding(12)
        }
    }
}

/// What a project is called. A click changes it.
private struct ProjectName: View {
    let project: Project
    let actions: BoardActions
    @State private var typed: String?
    @FocusState private var isTyping: Bool

    var body: some View {
        if typed == nil {
            Button { typed = project.title } label: {
                Text(project.title).font(.headline).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
            }
            .buttonStyle(.plain).help("Rename").accessibilityIdentifier("panel.name")
        } else {
            TextField("Name of the project", text: Binding { typed ?? "" } set: { typed = $0 })
                .font(.headline).focused($isTyping).onAppear { isTyping = true }
                .onSubmit(save).onExitCommand { typed = nil }
                .onChange(of: isTyping) { _, now in if !now { typed = nil } }
                .accessibilityIdentifier("panel.name.field")
        }
    }

    private func save() {
        guard case let .project(root, id) = project.place, let name = typed?.trimmed, !name.isEmpty, name != project.title else { return typed = nil }
        Task { if await actions.act("rename", BoardStore.RenameBody(root: root, id: id, name: name)) != nil { typed = nil } }
    }
}

struct AgentPanel: View {
    let job: Job
    let board: Board
    let actions: BoardActions

    /// Messages are not kept by repo, so any of them can answer.
    private var root: String? { job.root ?? board.repos.first?.root }
    private var said: Stories.Key? { root.map { .init(root: $0, id: job.who.name) } }
    private var work: Stories.Key? { job.about.flatMap { about in root.map { .init(root: $0, id: about.id) } } }

    var body: some View {
        let who = job.who
        let story = said.flatMap { actions.store.stories.known[$0] }
        let done = work.flatMap { actions.store.stories.known[$0] }
        let leads = board.projects.first { $0.card.id == job.card?.id && $0.root == job.root }
        VStack(alignment: .leading, spacing: 2) {
            Text(who.name).font(.headline).accessibilityIdentifier("panel.name")
            HStack(spacing: 4) {
                Text("\(who.harnessName) · \(who.doing)" + (job.project == nil ? "" : leads == nil ? " · on" : " · leads")).foregroundStyle(.secondary)
                if let p = job.project, let root = job.root {
                    Button(WorkName.of(p.title)) { actions.open(.project(root: root, id: p.id)) }.buttonStyle(.plain).foregroundStyle(Color(Theme.teal)).lineLimit(1)
                }
            }
            .font(.caption)
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .task(id: said) { await actions.store.follow(said) }
        .task(id: work) { await actions.store.follow(work) }
        Tabs(all: [.chat, leads == nil ? .task : .tasks, .docs, .changes]) { tab in
            switch tab {
            case .tasks where leads != nil: TasksPage(project: leads!, board: board, story: done, actions: actions)
            case .task, .tasks, .team: task(done)
            case .docs: DocsPage(story: done)
            case .changes: ChangesPage(story: done)
            case .chat: chat(story)
            }
        }
    }

    private func chat(_ story: Story?) -> some View {
        VStack(spacing: 0) {
            StoryLog(about: "", lines: story?.lines) {
                if story == nil, let problem = actions.store.stories.problem { none(problem) }
                if !job.who.summary.isEmpty { none(job.who.summary) }
                if job.who.needsYou { QuestionCard(ask: job, actions: actions, reread: [said, work]) }
            }
            Divider()
            Composer(crew: [job.who], actions: actions, draftId: "to:\(job.who.name)") { to, text in
                guard let root else { return false }
                return await actions.act("send", BoardStore.SendBody(root: root, to: to, body: text, about: job.card?.id), then: [said, work]) != nil
            }
            .padding(12)
        }
    }

    /// One agent's task: what it is, and what has happened on it.
    @ViewBuilder
    private func task(_ story: Story?) -> some View {
        if let card = job.card {
            VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(WorkName.of(card.title)).font(.headline).fixedSize(horizontal: false, vertical: true)
                    Text(card.references).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
                }
                .padding([.horizontal, .top], 12)
                StoryLog(about: story?.about ?? "", lines: story?.events) {}
            }
        } else {
            none("It has no task on the board right now.").padding(12)
        }
    }
}

struct TasksPage: View {
    let project: Project
    let board: Board
    let story: Story?
    let actions: BoardActions
    @State private var starting: String?

    struct Row: Identifiable, Equatable {
        var task: Story.Task
        var card: Board.Card?
        var who: Agent?
        var state: StateGlyph.State
        var id: String { task.id }
    }

    /// What needs somebody first, what is done last.
    static func rows(_ tasks: [Story.Task], cards: [Board.Card]) -> [Row] {
        tasks.map { t in
            let card = cards.first { $0.id == t.id }
            let who = card?.who.flatMap { $0.isLive ? $0 : nil }
            return Row(task: t, card: card, who: who, state: t.isDone ? .done : who == nil ? .quiet : who!.needsYou ? .ask : .on)
        }
        .enumerated().sorted { ($0.element.state.rawValue, $0.offset) < ($1.element.state.rawValue, $1.offset) }.map(\.element)
    }

    var body: some View {
        Page {
            let rows = Self.rows(story?.tasks ?? [], cards: board.repos.first { $0.root == project.root }?.cards ?? [])
            if story == nil { none(actions.store.stories.problem ?? "Reading…") }
            if story != nil, rows.isEmpty { none("No tasks yet. The agent that leads the project makes them.") }
            ForEach(rows) { r in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    StateGlyph(r.state)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(WorkName.of(r.task.title)).strikethrough(r.task.isDone).foregroundStyle(r.task.isDone ? .secondary : .primary)
                            .fixedSize(horizontal: false, vertical: true).help("\(r.task.title) · \(r.id)")
                        note(r)
                        if r.state == .quiet, let card = r.card, card.waitsFor.isEmpty { starter(r) }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func note(_ r: Row) -> some View {
        if let who = r.who, !r.task.isDone {
            HStack(spacing: 4) {
                Button(who.name) { actions.open(.agent(who.name)) }.buttonStyle(.plain).foregroundStyle(Color(Theme.teal))
                Text("on \(who.harnessName)" + (who.needsYou ? " · waiting for you" : who.summary.isEmpty ? "" : " · \(who.summary)")).foregroundStyle(.secondary)
            }
            .font(.caption)
        } else {
            Text(r.task.isDone ? "Done" : r.card?.waitsFor.isEmpty == false ? "Waits for another task" : "Nobody is on it").font(.caption).foregroundStyle(.secondary)
        }
    }

    @ViewBuilder
    private func starter(_ r: Row) -> some View {
        if starting == r.id {
            Composer(crew: [], actions: actions, draftId: "start:\(r.id)", start: "Anything it should know? Or just: go", begin: { said, on in
                let key = Stories.Key(root: project.root, id: project.card.id)
                return await actions.act("start", BoardStore.StartBody(root: project.root, id: r.id, said: said, on: on), then: [key]) != nil
            })
        } else {
            Button("Put an agent on it") { starting = r.id }.controlSize(.small)
        }
    }
}

private struct DocsPage: View {
    let story: Story?
    @State private var toggled: Set<String> = []

    var body: some View {
        Page {
            let docs = story?.docs ?? []
            if docs.isEmpty { none(story == nil ? "Reading…" : "Plans and notes the agents share show up here.") }
            ForEach(docs) { d in
                // One document is open, several are a list to pick from.
                let isOpen = Binding { (docs.count == 1) != toggled.contains(d.id) } set: { _ in toggled.formSymmetricDifference([d.id]) }
                DisclosureGroup(isExpanded: isOpen) {
                    Prose(d.content).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading)
                } label: {
                    HStack { Text(d.name).fontWeight(.medium); Text(d.by).font(.caption).foregroundStyle(.secondary) }
                }
            }
        }
    }
}

private struct ChangesPage: View {
    let story: Story?

    var body: some View {
        Page {
            let changes = story?.changes ?? []
            if changes.isEmpty { none(story == nil ? "Reading…" : "Files changed on the branch for this work show up here.") }
            ForEach(changes) { c in
                Text(c.branch).font(Theme.mono(.callout)).bold().textSelection(.enabled)
                ForEach(c.files, id: \.path) { f in
                    HStack(spacing: 8) {
                        Text(f.path).lineLimit(1).truncationMode(.head).help(f.path)
                        Spacer(minLength: 4)
                        Text("+\(f.added)").foregroundStyle(.green)
                        Text("−\(f.removed)").foregroundStyle(.red)
                    }
                    .font(Theme.mono(.caption)).textSelection(.enabled)
                }
            }
        }
    }
}
