import Foundation

/// `th`'s projects and the agents on them, as `GET /api/board` tells it. The
/// rules match the web app's (`crates/smooth-web/web/src/flow.ts`).
struct Board: Decodable, Equatable, Sendable {
    var agents: [Agent]
    var repos: [Repo]
    /// What an agent can be started on here.
    var harnesses: [String] = []

    struct Repo: Decodable, Equatable, Sendable {
        var root: String
        var project: String
        var cards: [Card]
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
        let all = repos.flatMap { repo in
            repo.cards.filter { $0.kind == "project" && !$0.title.isEmpty }.map { Project(root: repo.root, repo: repo.project, card: $0, crew: crew(repo, $0)) }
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

    var id: String { name }

    var harnessName: String { harnessTitle(harness) }

    /// "waiting for you", "working", "quiet for 4m"
    var doing: String { needsYou ? "waiting for you" : isWorking ? "working" : "quiet for \(ago)" }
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

    /// Old goals nobody is on would bury the sessions below them, so they are
    /// left out unless one is open or there is nothing else.
    static func worthListing(_ all: [Project], opened: BoardPlace?) -> [Project] {
        let busy = all.filter { !$0.crew.isEmpty }
        let kept = Set((busy.isEmpty ? Array(all.prefix(6)) : busy).map(\.card.id))
        return all.filter { kept.contains($0.card.id) || $0.place == opened }
    }

    var needsYou: Bool { crew.contains(where: \.needsYou) }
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
