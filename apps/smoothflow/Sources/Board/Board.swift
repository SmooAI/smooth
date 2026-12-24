import Foundation

/// `th`'s projects and the agents on them, as `GET /api/board` tells it. The
/// rules match the web page's (`crates/smooth-web/web/src/flow.ts`).
struct Board: Decodable, Equatable, Sendable {
    var agents: [Agent]
    var repos: [Repo]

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

        var isDone: Bool { lane == "done" }
    }

    static func decode(_ data: Data) throws -> Board {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return try d.decode(Board.self, from: data)
    }

    /// Projects somebody is on first, finished ones last. `th` already sorted
    /// each repo's own.
    var projects: [Project] {
        let all = repos.flatMap { repo in
            repo.cards.filter { $0.kind == "project" && !$0.title.isEmpty }.map { Project(root: repo.root, card: $0, crew: crew(repo, $0)) }
        }
        let rank = { (p: Project) in p.card.isDone ? 2 : p.crew.isEmpty ? 1 : 0 }
        return all.enumerated().sorted { (rank($0.element), $0.offset) < (rank($1.element), $1.offset) }.map(\.element)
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

    var id: String { name }

    private static let harnesses = [
        "claude": "Claude Code", "claude-code": "Claude Code", "codex": "Codex",
        "opencode": "OpenCode", "antigravity": "Antigravity", "agy": "Antigravity",
    ]

    var harnessName: String { Self.harnesses[harness] ?? harness }

    /// "waiting for you", "working", "quiet for 4m"
    var doing: String { needsYou ? "waiting for you" : isWorking ? "working" : "quiet for \(ago)" }
}

struct Project: Equatable, Identifiable, Sendable {
    var root: String
    var card: Board.Card
    var crew: [Agent]

    var place: BoardPlace { .project(root: root, id: card.id) }
    var id: BoardPlace { place }
    var title: String { Self.short(card.title) }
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

    /// "SMOODEV-12: Fix the login" is about the login; the key would fill a
    /// narrow list. Kept when it is all there is.
    static func short(_ title: String) -> String {
        guard let r = title.range(of: #"^[A-Z][A-Z0-9]*-\d+:\s*"#, options: .regularExpression), r.upperBound < title.endIndex else { return title }
        return String(title[r.upperBound...])
    }
}

/// What a board tab is about.
enum BoardPlace: Codable, Hashable, Sendable {
    case project(root: String, id: String)
    case agent(String)

    /// The web page's address for it (`placeFrom` in `flow.ts`).
    var hash: String {
        switch self {
        case let .project(root, id): "repo=\(Self.encode(root))&card=\(Self.encode(id))"
        case let .agent(name): "agent=\(Self.encode(name))"
        }
    }

    init?(hash: String) {
        // The page writes spaces as `+` (URLSearchParams).
        var c = URLComponents()
        c.percentEncodedQuery = hash.replacingOccurrences(of: "+", with: "%20")
        let value = { (key: String) in c.queryItems?.first { $0.name == key }?.value.flatMap { $0.isEmpty ? nil : $0 } }
        if let root = value("repo"), let id = value("card") {
            self = .project(root: root, id: id)
        } else if let name = value("agent") {
            self = .agent(name)
        } else {
            return nil
        }
    }

    private static func encode(_ s: String) -> String {
        s.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-._"))) ?? s
    }
}
