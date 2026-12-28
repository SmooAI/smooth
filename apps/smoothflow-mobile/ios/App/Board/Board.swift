import Foundation

/// `th`'s projects and the agents on them, as `GET /api/board` tells it. The
/// rules match the web app's (`crates/smooth-web/web/src/flow.ts`).
struct Board: Decodable, Equatable, Sendable {
    var agents: [Agent]
    var repos: [Repo]
    /// What an agent can be started on here.
    var harnesses: [String] = []
    /// The one that work goes to when nobody picks. An older `th` doesn't say, and
    /// can't make folders or clone either.
    var usual: String? = nil
    /// Where a new folder or a clone goes.
    var newIn: String? = nil
    /// Agents that stopped lately and can be opened again, the last one first. An
    /// older `th` doesn't say.
    var closed: [Agent]? = nil

    struct Repo: Decodable, Equatable, Sendable {
        var root: String
        var project: String
        var cards: [Card]
        /// When something last happened here, in Unix seconds. An older `th` doesn't say.
        var activeAt: Int?
    }

    struct Card: Decodable, Equatable, Sendable {
        var id: String
        var kind: String
        var lane: String
        var title: String
        var who: Agent?
        var project: String?
        var helpers: [String]
        var waitsFor: [String] = []
        var ago = ""
        /// When something last happened here, in Unix seconds. An older `th` doesn't say.
        var activeAt: Int?
        /// Of its tasks.
        var done = 0
        var total = 0

        var tasksDone: String { total == 0 ? "No tasks yet" : "\(done) of \(counted(total, "task"))" }

        /// What to look it up by elsewhere: its issue key, if it has one, and its id.
        var references: String {
            let key = WorkName.split(title).key.trimmingCharacters(in: CharacterSet(charactersIn: " :·-"))
            return key.isEmpty || key == id ? id : "\(key) · \(id)"
        }

        var isDone: Bool { lane == "done" }
    }

    static func decode(_ data: Data) throws -> Board {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return try d.decode(Board.self, from: data)
    }

    /// The most recent first, finished ones last. When `th` doesn't say how
    /// recent, those somebody is on come first.
    var projects: [Project] {
        let teams = repos.flatMap { repo in
            repo.cards.filter { $0.kind == "project" && !$0.title.isEmpty }.map { Project(root: repo.root, repo: repo.project, card: $0, crew: crew(repo, $0)) }
        }
        let taken = Set(teams.flatMap { $0.crew.map(\.name) })
        // Helpers are on the project of whoever started them, unless they have one.
        let all = teams.map { p in
            var p = p
            p.crew += agents.started(by: p.crew, except: taken)
            return p
        }
        let rank = { (i: Int, p: Project) in (p.card.isDone ? 1 : 0, -(p.card.activeAt ?? 0), p.crew.isEmpty ? 1 : 0, i) }
        return all.enumerated().sorted { rank($0.offset, $0.element) < rank($1.offset, $1.element) }.map(\.element)
    }

    /// Everyone running on a project, the leader first.
    private func crew(_ repo: Repo, _ card: Card) -> [Agent] {
        let onTasks = [card.who] + repo.cards.filter { $0.project == card.id }.map(\.who)
        let all = onTasks.compactMap { $0 } + agents.filter { card.helpers.contains($0.name) }
        var seen = Set<String>()
        return all.filter { $0.isLive && seen.insert($0.name).inserted }
    }

    /// Running agents that are on no project.
    var alone: [Agent] {
        let taken = Set(projects.flatMap { $0.crew.map(\.name) })
        return agents.filter { !taken.contains($0.name) }
    }

    func agent(_ name: String) -> Agent? { agents.first { $0.name == name && $0.isLive } }

    /// Also one that has closed.
    func known(_ name: String) -> Agent? { agent(name) ?? closed?.first { $0.name == name } }

    /// Where an agent is shown: in its project's tab, else in one of its own.
    func home(of name: String) -> BoardPlace {
        guard let p = projects.first(where: { p in p.crew.contains { $0.name == name } }) else { return .agent(name) }
        return p.place
    }
}

/// One coding agent `th` knows.
struct Agent: Decodable, Equatable, Identifiable, Sendable {
    var name: String
    var harness: String
    var isLive: Bool
    var isWorking: Bool
    var needsYou: Bool
    var ago: String
    var summary: String
    /// It runs in the background, so its terminal can be shown here.
    var hasTerminal: Bool
    /// Its terminal, or its log when it runs in a window of its own.
    var canBeShown: Bool { isLive || hasTerminal }
    var question: String? = nil
    /// The repo it works in, and its harness's own session. An older `th` doesn't say.
    var root: String? = nil
    var session: String? = nil
    /// The agent that started it, if one did.
    var startedBy: String? = nil
    /// When it last said something, in Unix seconds.
    var activeAt: Int? = nil
    /// What it answered with last, as its harness spells it. Nothing before its
    /// first answer, or from an older `th`.
    var model: String? = nil

    var id: String { name }

    var harnessName: String { harnessTitle(harness) }

    var modelName: String? { model.map(Seat.title(ofModel:)) }

    /// "Claude Code, Opus 5.6"
    var runsOn: String { [harnessName, modelName].compactMap { $0 }.joined(separator: ", ") }

    /// "waiting for you", "working", "quiet for 4m"
    var doing: String {
        if !isLive { return ago == "now" ? "closed just now" : "closed \(ago) ago" }
        return needsYou ? "waiting for you" : isWorking ? "working" : "quiet for \(ago)"
    }
}

func harnessTitle(_ id: String) -> String {
    switch id {
    case "claude", "claude-code": "Claude Code"
    case "codex": "Codex"
    case "opencode": "OpenCode"
    case "antigravity", "agy": "Antigravity"
    default: id
    }
}

/// "1 task", "3 tasks"
func counted(_ n: Int, _ one: String) -> String { "\(n) \(n == 1 ? one : one + "s")" }

struct Project: Equatable, Identifiable, Sendable {
    var root: String
    /// The repo's name.
    var repo: String
    var card: Board.Card
    var crew: [Agent]

    var place: BoardPlace { .project(root: root, id: card.id) }
    var id: BoardPlace { place }
    var title: String { WorkName.of(card.title) }
    var lead: String? { card.who?.name }
    var isWorking: Bool { crew.contains(where: \.isWorking) }
    var needsYou: Bool { crew.contains(where: \.needsYou) }
}

/// A project as a person thinks of it: a repo, with who works there and what is
/// going on. Its goals (`Project`) are part of it.
struct Folder: Equatable, Identifiable, Sendable {
    var root: String
    var name: String
    /// When something last happened here, in Unix seconds.
    var activeAt: Int
    /// Goals not finished yet, the most recent first.
    var goals: [Project]
    /// Running agents that are on none of the goals.
    var agents: [Agent]
    /// Tasks somebody has started, the most recent first.
    var work: [Board.Card]

    var id: String { root }
    var everyone: [Agent] { goals.flatMap(\.crew) + agents }
    var needsYou: Bool { everyone.contains(where: \.needsYou) }
    var isWorking: Bool { everyone.contains(where: \.isWorking) }

    static let recentDays = 14

    static func isRecent(_ at: Int, now: Date) -> Bool { at > Int(now.timeIntervalSince1970) - recentDays * 86_400 }

    /// Worked in lately, or somebody is there now.
    func isRecent(now: Date = .now) -> Bool { !everyone.isEmpty || Self.isRecent(activeAt, now: now) }

    /// The goals to show in a list: old ones nobody is on would bury the rest.
    func listedGoals(now: Date = .now, opened: BoardPlace? = nil) -> [Project] {
        goals.filter { !$0.crew.isEmpty || $0.place == opened || Self.isRecent($0.card.activeAt ?? 0, now: now) }
    }

    /// Tasks somebody started lately. Older ones were probably just never closed.
    func recentWork(now: Date = .now) -> [Board.Card] { work.filter { Self.isRecent($0.activeAt ?? 0, now: now) || $0.who?.isLive == true } }

    /// What to say below its name: the latest task, else the latest goal.
    func doing(now: Date = .now) -> String? {
        (recentWork(now: now).first ?? listedGoals(now: now).first?.card).map { WorkName.of($0.title) }
    }

    /// "now", "3h ago", "2d ago"
    func lastActive(now: Date = .now) -> String {
        if activeAt == 0 { return "" }
        let minutes = max(0, (Int(now.timeIntervalSince1970) - activeAt) / 60)
        // It is told to ten minutes.
        if minutes < 20 { return "now" }
        return minutes < 60 ? "\(minutes)m ago" : minutes < 1440 ? "\(minutes / 60)h ago" : "\(minutes / 1440)d ago"
    }
}

/// One line of the list of projects: a project with its team, an agent that works
/// on something of its own with the helpers it started, or a folder worked in lately that has neither.
enum Work: Equatable, Identifiable, Sendable {
    case project(Project), agent(Agent, folder: String?, helpers: [Agent]), folder(Folder)

    var id: String {
        switch self {
        case let .project(p): "project \(p.root) \(p.card.id)"
        case let .agent(a, _, _): "agent \(a.name)"
        case let .folder(f): "folder \(f.root)"
        }
    }
}

extension Board {
    /// What is worked on lately, the newest first, whichever folder it is in. A
    /// folder is a label on it, never an order.
    func work(shown: Set<String> = [], opened: BoardPlace? = nil, now: Date = .now) -> [Work] {
        var all: [(at: Int, work: Work)] = []
        var single: [(at: Int, who: Agent, folder: String?)] = []
        let stopped = closedAgents(shown: shown).prefix(Self.closedListed)
        for f in folders(shown: shown) {
            let goals = f.listedGoals(now: now, opened: opened)
            all += goals.map { ($0.card.activeAt ?? 0, .project($0)) }
            single += f.agents.map { ($0.activeAt ?? f.activeAt, $0, f.name) }
            let isListed = !goals.isEmpty || !f.agents.isEmpty || stopped.contains { $0.root == f.root }
            if !isListed, f.isRecent(now: now) { all.append((f.activeAt, .folder(f))) }
        }
        single += homeless(shown: shown).map { ($0.activeAt ?? 0, $0, nil) }
        single += stopped.map { a in (a.activeAt ?? 0, a, repos.first { $0.root == a.root }?.project) }
        // A helper is a line below the agent that started it, and moves it up when it speaks.
        let everyone = single.map(\.who)
        let groups = Dictionary(grouping: single) { everyone.top(of: $0.who) }
        all += single.compactMap { s in
            guard let group = groups[s.who.name] else { return nil }
            return (group.map(\.at).max() ?? s.at, .agent(s.who, folder: s.folder, helpers: group.map(\.who).filter { $0.name != s.who.name }))
        }
        return all.enumerated().sorted { (-$0.element.at, $0.offset) < (-$1.element.at, $1.offset) }.map(\.element.work)
    }

    /// How many closed agents stand among the work. The rest are a fold away, or
    /// they would bury what is going on.
    static let closedListed = 6

    /// Agents that can be opened again and have no row of their own already.
    func closedAgents(shown: Set<String> = []) -> [Agent] {
        (closed ?? []).filter { a in !isShown(a, shown) && !agents.contains { $0.name == a.name } }
    }

    /// Closed agents that `work` leaves out.
    func earlierAgents(shown: Set<String> = []) -> [Agent] { Array(closedAgents(shown: shown).dropFirst(Self.closedListed)) }

    /// Every repo where something happened, the most recent first. `shown` are
    /// harness sessions that have a row of their own already; `withUnused` also
    /// gives the repos nothing has happened in yet, last.
    func folders(shown: Set<String> = [], withUnused: Bool = false) -> [Folder] {
        let goals = Dictionary(grouping: projects.filter { !$0.card.isDone }, by: \.root)
        let loose = Dictionary(grouping: alone.filter { !isShown($0, shown) }) { root(of: $0) ?? "" }
        let all = repos.map { repo in
            Folder(
                root: repo.root,
                name: repo.project,
                activeAt: repo.activeAt ?? repo.cards.compactMap(\.activeAt).max() ?? 0,
                goals: goals[repo.root] ?? [],
                agents: loose[repo.root] ?? [],
                work: repo.cards.filter { $0.kind == "pearl" && ["needs-you", "working", "left-unfinished"].contains($0.lane) }
                    .sorted { ($0.activeAt ?? 0) > ($1.activeAt ?? 0) }
            )
        }
        // A temporary folder is somebody's experiment, unless an agent is in it.
        return all.filter { !$0.everyone.isEmpty || ((withUnused || $0.activeAt > 0) && !$0.root.hasPrefix("/private/tmp/") && !$0.root.hasPrefix("/tmp/")) }
            .enumerated()
            .sorted { (-$0.element.activeAt, $0.offset) < (-$1.element.activeAt, $1.offset) }
            .map(\.element)
    }

    /// Running agents in no repo of the board, such as one started in the home folder.
    func homeless(shown: Set<String> = []) -> [Agent] { alone.filter { root(of: $0) == nil && !isShown($0, shown) } }

    /// The repo an agent works in. An older `th` tells it only by its task.
    func root(of a: Agent) -> String? {
        guard let root = a.root ?? job(of: a).root, repos.contains(where: { $0.root == root }) else { return nil }
        return root
    }

    private func isShown(_ a: Agent, _ shown: Set<String>) -> Bool { a.session.map(shown.contains) ?? false }
}

/// What an agent works on: its own task if it has one, else the project it is on.
struct Job: Equatable, Identifiable, Sendable {
    var who: Agent
    var root: String?
    var card: Board.Card?
    var project: Board.Card?

    var id: String { who.name }
    /// What a message to it is about.
    var about: Board.Card? { card ?? project }
}

extension Board {
    /// Pearls whose agent waits for the person.
    var askingPearls: Set<String> {
        Set(repos.flatMap(\.cards).filter { $0.who?.isLive == true && $0.who?.needsYou == true }.map(\.id))
    }

    /// Where a pearl has a screen already: a project has its own, and a task
    /// that somebody runs is on its agent's.
    func place(ofPearl id: String) -> BoardPlace? {
        for repo in repos {
            guard let card = repo.cards.first(where: { $0.id == id }) else { continue }
            if card.kind == "project" { return .project(root: repo.root, id: id) }
            return card.who.flatMap { $0.isLive ? .agent($0.name) : nil }
        }
        return nil
    }

    func job(of who: Agent) -> Job {
        var helps: Job?
        for repo in repos {
            let mine = repo.cards.filter { $0.who?.name == who.name }
            if let card = mine.first(where: { $0.kind != "project" }) ?? mine.first {
                let project = card.kind == "project" ? card : repo.cards.first { $0.id == card.project }
                return Job(who: who, root: repo.root, card: card, project: project)
            }
            // Started by a project's leader, with no task right now.
            if helps == nil, let project = repo.cards.first(where: { $0.kind == "project" && $0.helpers.contains(who.name) }) {
                helps = Job(who: who, root: repo.root, project: project)
            }
        }
        return helps ?? Job(who: who)
    }

    /// Everybody who waits for the person.
    var asks: [Job] { agents.filter(\.needsYou).map(job) }
}

/// What a board tab is about.
enum BoardPlace: Codable, Hashable, Sendable {
    case project(root: String, id: String)
    case agent(String)
}
