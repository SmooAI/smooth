import Foundation

/// What was said and done on one project, task or agent: `GET /api/board/card`.
struct Story: Decodable, Equatable, Sendable {
    struct Event: Decodable, Equatable, Sendable { var time, at, text: String }
    struct Task: Decodable, Equatable, Identifiable, Sendable {
        var id, title: String
        var isDone: Bool
    }
    struct Doc: Decodable, Equatable, Identifiable, Sendable {
        var name, by, content: String
        var id: String { name }
    }
    struct Message: Decodable, Equatable, Sendable {
        var id, peer: String
        var isMine: Bool
        var body, at, time: String
    }
    struct File: Decodable, Equatable, Sendable {
        var path: String
        var added, removed: Int
    }
    struct Change: Decodable, Equatable, Identifiable, Sendable {
        var branch: String
        var files: [File]
        var id: String { branch }
    }

    var about: String
    var log: [Event]
    var tasks: [Task]
    var docs: [Doc]
    var messages: [Message]
    var changes: [Change]
    var team: Team?
    /// The agent on each helper's seat, once it has been started.
    var seats: [String: String]
    /// The log and the messages in one order. Worked out once, not on every draw.
    private(set) var lines: [Line] = []
    private(set) var events: [Line] = []

    private enum CodingKeys: String, CodingKey { case about, log, tasks, docs, messages, changes, team, seats }

    struct Line: Equatable, Identifiable, Sendable {
        var id: String
        var at: String
        var text: String
        /// Nil for something that happened.
        var said: Said?

        struct Said: Equatable, Sendable {
            var by: String
            var isMine: Bool
        }
    }

    /// The documents on an agent's work, then the files it wrote itself.
    static func docs(of work: Story?, and own: Story?) -> [Doc] {
        let shared = work?.docs ?? []
        return shared + (own?.docs ?? []).filter { d in !shared.contains { $0.name == d.name } }
    }

    /// Away from the main thread: a long story takes a moment.
    static func read(_ data: Data) async throws -> Story { try decode(data) }

    static func decode(_ data: Data) throws -> Story {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        var s = try d.decode(Story.self, from: data)
        let events = s.log.enumerated().map { i, e in (e.time, Line(id: "log-\(i)", at: e.at, text: e.text)) }
        let said = s.messages.map { m in
            (m.time, Line(id: m.id, at: m.at, text: m.isMine ? withoutSubject(m.body) : m.body, said: .init(by: m.peer, isMine: m.isMine)))
        }
        s.events = events.map(\.1)
        s.lines = (said + events).map { (ISO8601DateFormatter.flexible.date(from: $0.0) ?? .distantPast, $0.1) }
            .enumerated().sorted { ($0.element.0, $0.offset) < ($1.element.0, $1.offset) }.map(\.element.1)
        return s
    }

    /// `th` starts a message with what it is about; here that is on screen already.
    private static func withoutSubject(_ body: String) -> String {
        guard let r = body.range(of: #"^About (project|pearl) \S+ \((?s:.*?)\): "#, options: .regularExpression) else { return body }
        return String(body[r.upperBound...])
    }
}

/// One agent of a project, before it exists. No model or effort: as its harness
/// is set up.
struct Seat: Codable, Equatable, Sendable {
    var role: String
    var on: String
    var model: String?
    var effort: String?
    var job: String = ""

    /// "Codex, GPT-6.3 Astra at high effort"
    var runsOn: String {
        harnessTitle(on) + (model.map { ", \(Seat.title(ofModel: $0))" } ?? "") + (effort.map { " at \($0) effort" } ?? "")
    }

    /// `claude-opus-5-6` is Opus 5.6. `th` has the same in `project_team.rs`.
    static func title(ofModel id: String) -> String {
        if id.contains("/") { return id }
        let isNumber = { (w: Substring) in w.first?.isNumber == true }
        var out = ""
        var was: Substring = ""
        // A date at the end says which build it is, not which model.
        for w in (id.hasPrefix("claude-") ? id.dropFirst(7) : id[...]).split(separator: "-") where w.count < 8 || !isNumber(w) {
            let between = out.isEmpty ? "" : out == "GPT" ? "-" : isNumber(was) && isNumber(w) ? "." : " "
            out += between + (w == "gpt" ? "GPT" : w.prefix(1).uppercased() + w.dropFirst())
            was = w
        }
        return out
    }
}

struct Team: Codable, Equatable, Sendable {
    var lead: Seat
    var helpers: [Seat]
    /// The folder they all start in. Without one, the repo itself.
    var dir: String?
    /// They may trust that folder, so that no harness stops to ask.
    var trust: Bool?

    static let maxHelpers = 5
    static let alone = Team(lead: Seat(role: "lead", on: "claude"), helpers: [])

    func hasSameSeats(as other: Team) -> Bool { lead == other.lead && helpers == other.helpers }
    func isSame(as other: Team) -> Bool {
        hasSameSeats(as: other) && (dir ?? "") == (other.dir ?? "") && (trust ?? false) == (other.trust ?? false)
    }

    mutating func addHelper(on harness: String) {
        let names = ["build", "design", "review", "test", "docs", "helper", "helper-2"]
        helpers.append(Seat(role: names.first { n in helpers.allSatisfy { $0.role != n } } ?? "helper", on: harness))
    }
}

/// The models and templates to choose from: `GET /api/board/teams`.
struct Teams: Decodable, Equatable, Sendable {
    struct Model: Decodable, Equatable, Sendable {
        var id: String
        var efforts: [String]
    }
    struct Template: Decodable, Equatable, Identifiable, Sendable {
        var name, title, about, why: String
        var isMine: Bool
        var team: Team
        /// Why it can't be used on this computer.
        var missing: [String]
        var id: String { name }
    }

    var models: [String: [Model]]
    var templates: [Template]

    var harnesses: [String] { models.keys.sorted() }

    static func decode(_ data: Data) throws -> Teams {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return try d.decode(Teams.self, from: data)
    }

    /// What effort can be set to. Without a model, what every model of the
    /// harness takes.
    func efforts(for seat: Seat) -> [String] {
        let list = models[seat.on] ?? []
        if let m = list.first(where: { $0.id == seat.model }) { return m.efforts }
        let all = list.map(\.efforts).filter { !$0.isEmpty }
        return (all.first ?? []).filter { e in all.allSatisfy { $0.contains(e) } }
    }

    /// `seat` without a model or effort that no longer goes with the rest.
    func fitted(_ seat: Seat, was: Seat) -> Seat {
        var next = seat
        if next.on != was.on { next.model = nil; next.effort = nil }
        if let e = next.effort, !efforts(for: next).contains(e) { next.effort = nil }
        return next
    }
}
