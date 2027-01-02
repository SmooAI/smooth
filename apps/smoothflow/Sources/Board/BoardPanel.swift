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
        .background(Color(Theme.panelGround))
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
                if let who = board.known(name) { AgentPanel(job: board.job(of: who), board: board, actions: actions) } else { gone("\(name) isn't running.") }
            }
        } else {
            gone(store.problem ?? "Reading your projects…")
        }
    }

    private func gone(_ what: String) -> some View {
        Text(what)
            .font(Theme.TextStyle.callout)
            .foregroundStyle(Color(Theme.muted))
            .multilineTextAlignment(.center)
            .padding(Theme.Space.xl)
            .frame(maxHeight: .infinity)
    }
}

enum PanelTab: String {
    /// `messages` is only what was sent with `th msg`; an agent's whole conversation is its `chat`.
    case chat = "Chat", messages = "Messages", tasks = "Tasks", task = "Task", team = "Team", docs = "Docs", changes = "Changes"

    /// The tabs to show and the one that is open. `all`: those with something in
    /// them. While that is still being read, the one picked last stays.
    static func choose(_ picked: PanelTab, of all: [PanelTab], isReading: Bool) -> (all: [PanelTab], shown: PanelTab) {
        // An agent has a task where a project has tasks.
        let wanted = picked == .task || picked == .tasks ? all.first { $0 == .task || $0 == .tasks } ?? all[0] : picked
        guard !all.contains(wanted) else { return (all, wanted) }
        // A project has no conversation, however long it is read.
        return isReading && wanted != .chat ? (all + [wanted], wanted) : (all, all[0])
    }
}

private struct Tabs<Content: View>: View {
    /// Those with something in them.
    let all: [PanelTab]
    var isReading = false
    @ViewBuilder let content: (PanelTab) -> Content
    @AppStorage("board.tab") private var picked = PanelTab.chat

    var body: some View {
        let (all, shown) = PanelTab.choose(picked, of: all, isReading: isReading)
        if all.count > 1 {
            HStack(spacing: Theme.Space.lg) {
                ForEach(all, id: \.self) { tab in
                    PanelTabButton(title: tab.rawValue, isSelected: tab == shown) { picked = tab }
                        .accessibilityIdentifier("panel.tab.\(tab.rawValue)")
                        .accessibilityAddTraits(tab == shown ? .isSelected : [])
                }
            }
            .padding(.horizontal, Theme.Space.lg)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        PresenceDivider()
        content(shown).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

private struct PanelTabButton: View {
    let title: String
    let isSelected: Bool
    let action: () -> Void
    @State private var isHovered = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(isSelected ? Theme.TextStyle.label.weight(.semibold) : Theme.TextStyle.label)
                .foregroundStyle(Color(isSelected || isHovered ? Theme.ink : Theme.muted))
                .padding(.vertical, Theme.Space.sm)
                .overlay(alignment: .bottom) {
                    if isSelected {
                        Capsule()
                            .fill(Color(Theme.ink))
                            .frame(height: 2)
                    }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .animation(Theme.transition(reduceMotion: reduceMotion), value: isHovered)
    }
}

/// A list that scrolls, for every tab but the chat.
private struct Page<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        ScrollView {
            // Not lazy, for the reason in FleetSidebar: these cards grow in place.
            VStack(alignment: .leading, spacing: Theme.Space.md) { content }
                .padding(Theme.Space.lg)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private func none(_ text: String) -> some View {
    Text(text)
        .font(Theme.TextStyle.callout)
        .foregroundStyle(Color(Theme.muted))
        .fixedSize(horizontal: false, vertical: true)
}

struct ProjectPanel: View {
    let project: Project
    let board: Board
    let actions: BoardActions

    private var key: Stories.Key { .init(root: project.root, id: project.card.id) }

    var body: some View {
        let card = project.card
        let story = actions.store.stories.known[key]
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            HStack(alignment: .top, spacing: Theme.Space.sm) {
                StateGlyph(project.needsYou ? .ask : project.isWorking ? .on : .quiet)
                    .padding(.top, 4)
                ProjectName(project: project, actions: actions)
            }
            FolderLink(name: project.repo, root: project.root, actions: actions)
            Text([card.references, card.tasksDone, card.isDone ? "finished" : lead.map { "led by \($0)" } ?? "nobody is on it"].joined(separator: " · "))
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.muted))
                .textSelection(.enabled)
        }
        .padding(.horizontal, Theme.Space.lg)
        .padding(.top, Theme.Space.lg)
        .padding(.bottom, Theme.Space.sm)
        .frame(maxWidth: .infinity, alignment: .leading)
        .task { await actions.store.follow(key) }
        let tabs: [(PanelTab, Bool)] = [
            (.messages, true), (.tasks, (story?.tasks.count ?? card.total) > 0), (.team, true),
            (.docs, story?.docs.isEmpty == false), (.changes, story?.changes.isEmpty == false),
        ]
        Tabs(all: tabs.filter(\.1).map(\.0), isReading: story == nil) { tab in
            switch tab {
            case .tasks, .task: TasksPage(project: project, board: board, story: story, actions: actions)
            case .team: Page { TeamPage(project: project, story: story, lead: lead, actions: actions) }
            case .docs: DocsPage(docs: story?.docs)
            case .changes: ChangesPage(story: story)
            case .chat, .messages: messages(story)
            }
        }
    }

    /// The leader, while it runs.
    private var lead: String? { project.crew.first { $0.name == project.lead }?.name }

    private func messages(_ story: Story?) -> some View {
        VStack(spacing: 0) {
            StoryLog(about: story?.about ?? "", lines: story?.lines) {
                if story == nil, let problem = actions.store.stories.problem { none(problem) }
                ForEach(board.asks.filter { $0.project?.id == project.card.id }) { QuestionCard(ask: $0, actions: actions, reread: [key]) }
            }
            PresenceDivider()
            Composer(crew: project.crew, actions: actions, draftId: "to:\(project.card.id)", start: "Tell a new leader how to go on", own: story?.team?.lead.runsOn,
                     send: { to, said in
                         await actions.act("send", BoardStore.SendBody(root: project.root, to: to, body: said, about: project.card.id), then: [key]) != nil
                     },
                     begin: { said, on in
                         await actions.act("start", BoardStore.StartBody(root: project.root, id: project.card.id, said: said, on: on), then: [key]) != nil
                     })
                     .padding(Theme.Space.md)
        }
    }
}

/// To the page of the folder something is in.
private struct FolderLink: View {
    let name, root: String
    let actions: BoardActions

    var body: some View {
        Button { actions.showFolder(root) } label: {
            Label(name, systemImage: "folder")
                .font(Theme.TextStyle.caption.weight(.medium))
                .foregroundStyle(Color(Theme.ink))
                .underline()
        }
        .buttonStyle(.plain)
        .help("Everything in \(root)")
        .accessibilityIdentifier("panel.folder")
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
                Text(project.title)
                    .font(Theme.TextStyle.panelTitle)
                    .foregroundStyle(Color(Theme.ink))
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .buttonStyle(.plain)
            .help("Rename")
            .accessibilityIdentifier("panel.name")
        } else {
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous)
            TextField("Name of the project", text: Binding { typed ?? "" } set: { typed = $0 })
                .textFieldStyle(.plain)
                .font(Theme.TextStyle.panelTitle)
                .foregroundStyle(Color(Theme.ink))
                .padding(.horizontal, Theme.Space.sm)
                .padding(.vertical, Theme.Space.xxs)
                .background(Color(Theme.fieldGround), in: shape)
                .overlay(shape.strokeBorder(Color(Theme.borderFocused), lineWidth: 1))
                .focused($isTyping)
                .onAppear { isTyping = true }
                .onSubmit(save)
                .onExitCommand { typed = nil }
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
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            HStack(spacing: Theme.Space.sm) {
                StateGlyph(who)
                Text(who.name)
                    .font(Theme.TextStyle.panelTitle)
                    .foregroundStyle(Color(Theme.ink))
                    .accessibilityIdentifier("panel.name")
            }
            if let place = board.repos.first(where: { $0.root == who.root }) { FolderLink(name: place.project, root: place.root, actions: actions) }
            HStack(spacing: Theme.Space.xxs) {
                Text("\(who.runsOn) · \(who.doing)" + (job.project == nil ? "" : leads == nil ? " · on" : " · leads"))
                    .foregroundStyle(Color(who.needsYou ? Theme.amber : Theme.muted))
                if let p = job.project, let root = job.root {
                    Button(WorkName.of(p.title)) { actions.open(.project(root: root, id: p.id)) }
                        .buttonStyle(.plain)
                        .font(Theme.TextStyle.caption.weight(.medium))
                        .foregroundStyle(Color(Theme.ink))
                        .underline()
                        .lineLimit(1)
                }
            }
            .font(Theme.TextStyle.caption)
        }
        .padding(.horizontal, Theme.Space.lg)
        .padding(.top, Theme.Space.lg)
        .padding(.bottom, Theme.Space.sm)
        .frame(maxWidth: .infinity, alignment: .leading)
        .task(id: said) { await actions.store.follow(said) }
        .task(id: work) { await actions.store.follow(work) }
        let docs = Story.docs(of: done, and: story)
        // Without a pearl, what it changed where it works.
        let changes = work == nil ? story : done
        let tabs: [(PanelTab, Bool)] = [
            (.chat, true), (.messages, story?.lines.isEmpty == false),
            (leads == nil ? .task : .tasks, leads.map { (done?.tasks.count ?? $0.card.total) > 0 } ?? (job.card != nil || story?.tasks.isEmpty == false)),
            (.docs, !docs.isEmpty), (.changes, changes?.changes.isEmpty == false),
        ]
        Tabs(all: tabs.filter(\.1).map(\.0), isReading: story == nil || work != nil && done == nil) { tab in
            switch tab {
            case .tasks where leads != nil: TasksPage(project: leads!, board: board, story: done, actions: actions)
            case .task, .tasks, .team: task(done, steps: story?.tasks ?? [])
            case .docs: DocsPage(docs: done == nil && story == nil ? nil : docs)
            case .changes: ChangesPage(story: changes)
            case .messages: messages(story)
            case .chat: TalkPage(talking: actions.store.talking(with: who.name), job: job, actions: actions, reread: [said, work])
            }
        }
    }

    private func messages(_ story: Story?) -> some View {
        VStack(spacing: 0) {
            StoryLog(about: "", lines: story?.lines) {
                if story == nil, let problem = actions.store.stories.problem { none(problem) }
                if !job.who.summary.isEmpty { none(job.who.summary) }
                if job.who.needsYou { QuestionCard(ask: job, actions: actions, reread: [said, work]) }
            }
            PresenceDivider()
            if job.who.isLive {
                Composer(crew: [job.who], actions: actions, draftId: "to:\(job.who.name)", send: { to, text in
                    guard let root else { return false }
                    return await actions.act("send", BoardStore.SendBody(root: root, to: to, body: text, about: job.card?.id), then: [said, work]) != nil
                })
                .padding(Theme.Space.md)
            } else {
                ResumeButton(agent: job.who, actions: actions)
                    .buttonStyle(PresencePrimaryButtonStyle())
                    .padding(Theme.Space.md)
            }
        }
    }

    /// One agent's task: what it is, and what has happened on it.
    @ViewBuilder
    private func task(_ story: Story?, steps: [Story.Task]) -> some View {
        if let card = job.card {
            VStack(alignment: .leading, spacing: 0) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text(WorkName.of(card.title))
                        .font(Theme.TextStyle.cardTitle)
                        .foregroundStyle(Color(Theme.ink))
                        .fixedSize(horizontal: false, vertical: true)
                    Text(card.references)
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .textSelection(.enabled)
                }
                .padding(.horizontal, Theme.Space.lg)
                .padding(.vertical, Theme.Space.md)
                PresenceDivider()
                StoryLog(about: story?.about ?? "", lines: story?.events) { self.steps(steps) }
            }
        } else if steps.isEmpty {
            none("It isn't on a pearl, and hasn't written down any steps. Ask for either in the chat.").padding(Theme.Space.lg)
        } else {
            Page { self.steps(steps) }
        }
    }

    /// The list it keeps for itself.
    private func steps(_ steps: [Story.Task]) -> some View {
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            ForEach(steps) { s in
                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.sm) {
                    Image(systemName: s.isDone ? "checkmark.circle.fill" : "circle")
                        .foregroundStyle(Color(s.isDone ? Theme.online : Theme.faint))
                        .accessibilityLabel(s.isDone ? "Done" : "To do")
                    Text(s.title)
                        .font(Theme.TextStyle.body)
                        .foregroundStyle(Color(s.isDone ? Theme.muted : Theme.ink))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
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
                let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
                let isAsking = r.state == .ask
                HStack(alignment: .top, spacing: Theme.Space.sm) {
                    StateGlyph(r.state)
                        .padding(.top, 3)
                    VStack(alignment: .leading, spacing: Theme.Space.xs) {
                        Text(WorkName.of(r.task.title))
                            .font(Theme.TextStyle.body.weight(r.task.isDone ? .regular : .medium))
                            .strikethrough(r.task.isDone)
                            .foregroundStyle(Color(r.task.isDone ? Theme.muted : Theme.ink))
                            .fixedSize(horizontal: false, vertical: true)
                            .help("\(r.task.title) · \(r.id)")
                        note(r)
                        if r.state == .quiet, let card = r.card, card.waitsFor.isEmpty { starter(r) }
                    }
                }
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background {
                    ZStack {
                        shape.fill(Color(Theme.surface))
                        if isAsking { shape.fill(Color(Theme.amberWash)) }
                    }
                }
                .overlay(shape.strokeBorder(Color(isAsking ? Theme.amberBorder : Theme.border), lineWidth: 1))
            }
        }
    }

    @ViewBuilder
    private func note(_ r: Row) -> some View {
        if let who = r.who, !r.task.isDone {
            HStack(spacing: Theme.Space.xxs) {
                Button(who.name) { actions.open(.agent(who.name)) }
                    .buttonStyle(.plain)
                    .font(Theme.TextStyle.caption.weight(.medium))
                    .foregroundStyle(Color(Theme.ink))
                    .underline()
                Text("on \(who.runsOn)" + (who.needsYou ? " · waiting for you" : who.summary.isEmpty ? "" : " · \(who.summary)"))
                    .foregroundStyle(Color(who.needsYou ? Theme.amber : Theme.muted))
            }
            .font(Theme.TextStyle.caption)
        } else {
            Text(r.task.isDone ? "Done" : r.card?.waitsFor.isEmpty == false ? "Waits for another task" : "Nobody is on it")
                .font(Theme.TextStyle.caption)
                .foregroundStyle(Color(Theme.faint))
        }
    }

    @ViewBuilder
    private func starter(_ r: Row) -> some View {
        if starting == r.id {
            Composer(crew: [], actions: actions, draftId: "start:\(r.id)", start: "Anything it should know? Or just: go", begin: { said, on in
                let key = Stories.Key(root: project.root, id: project.card.id)
                return await actions.act("start", BoardStore.StartBody(root: project.root, id: r.id, said: said, on: on), then: [key]) != nil
            })
            .padding(.top, Theme.Space.xxs)
        } else {
            Button("Put an agent on it") { starting = r.id }
                .buttonStyle(PresenceSecondaryButtonStyle())
                .controlSize(.small)
                .padding(.top, Theme.Space.xxs)
        }
    }
}

private struct DocsPage: View {
    /// Nil while they are being read.
    let docs: [Story.Doc]?
    @State private var toggled: Set<String> = []

    var body: some View {
        Page {
            let known = docs, docs = docs ?? []
            if docs.isEmpty { none(known == nil ? "Reading…" : "Markdown files the agents write show up here.") }
            ForEach(docs) { d in
                let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
                // One document is open, several are a list to pick from.
                let isOpen = Binding { (docs.count == 1) != toggled.contains(d.id) } set: { _ in toggled.formSymmetricDifference([d.id]) }
                DisclosureGroup(isExpanded: isOpen) {
                    PresenceDivider()
                        .padding(.top, Theme.Space.sm)
                    Prose(d.content)
                        .padding(.top, Theme.Space.sm)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } label: {
                    HStack(spacing: Theme.Space.sm) {
                        Text(d.name)
                            .font(Theme.TextStyle.cardTitle)
                            .foregroundStyle(Color(Theme.ink))
                        Spacer()
                        Text(d.by)
                            .font(Theme.TextStyle.micro)
                            .foregroundStyle(Color(Theme.muted))
                    }
                }
                .padding(Theme.Space.md)
                .background(Color(Theme.surface), in: shape)
                .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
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
                let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    Text(c.branch)
                        .font(Theme.mono(.callout).weight(.semibold))
                        .foregroundStyle(Color(Theme.ink))
                        .textSelection(.enabled)
                    PresenceDivider()
                    VStack(alignment: .leading, spacing: Theme.Space.xs) {
                        ForEach(c.files, id: \.path) { f in
                            HStack(spacing: Theme.Space.sm) {
                                Text(f.path)
                                    .foregroundStyle(Color(Theme.muted))
                                    .lineLimit(1)
                                    .truncationMode(.head)
                                    .help(f.path)
                                Spacer(minLength: Theme.Space.xs)
                                Text("+\(f.added)")
                                    .foregroundStyle(Color(Theme.added))
                                    .monospacedDigit()
                                Text("−\(f.removed)")
                                    .foregroundStyle(Color(Theme.danger))
                                    .monospacedDigit()
                            }
                            .font(Theme.mono(.caption))
                            .textSelection(.enabled)
                        }
                    }
                }
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.surface), in: shape)
                .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
            }
        }
    }
}
