import Foundation
import Observation

/// The Mac's projects and agents, and what the person does on them, asked for
/// over the flow socket (`flow.board`). The Mac app's `BoardStore` does the same
/// over HTTP.
@MainActor
@Observable
final class BoardStore {
    struct Key: Hashable, Sendable { var root, id: String }
    /// Why something didn't work, in words for the person.
    struct Refusal: Error, Equatable { var text: String }
    /// What `th` said about it.
    struct Answer: Decodable, Equatable { var note, id, root, agent: String? }
    typealias Ask = @MainActor (_ what: String, _ with: JSONValue) async throws -> Data

    private(set) var board: Board?
    private(set) var stories: [Key: Story] = [:]
    private(set) var problem: String?
    /// What each folder's page says, by its root.
    private(set) var folders: [String: FolderBrief] = [:]
    /// Closed agents being opened again.
    private(set) var resuming: Set<String> = []
    /// Half-written messages, by what they are for.
    var drafts: [String: String] = [:]
    /// Photos and files that go along with them.
    @ObservationIgnored private var attached: [String: PhoneFiles] = [:]
    /// What was said with each agent, by its name.
    @ObservationIgnored private var conversations: [String: Talking] = [:]
    @ObservationIgnored private let ask: Ask
    /// Answers can overtake each other; an old one must not undo a new one.
    @ObservationIgnored private var turn = 0
    @ObservationIgnored private var storyTurns: [Key: Int] = [:]

    init(ask: @escaping Ask) { self.ask = ask }

    /// Another Mac, or none: nothing here is true any more. What the person was
    /// writing stays.
    func reset() {
        turn += 1
        storyTurns = storyTurns.mapValues { $0 + 1 }
        board = nil
        stories = [:]
        folders = [:]
        conversations = [:]
        problem = nil
    }

    func talking(with agent: String) -> Talking {
        if let known = conversations[agent] { return known }
        let ask = ask
        let new = Talking(agent: agent) { what, with in
            try await ask(what, with.mapValues { field in
                switch field {
                case let .text(s): .string(s)
                case let .number(n): .number(Double(n))
                }
            }.json)
        } words: { Self.refusal($0)?.text }
        conversations[agent] = new
        return new
    }

    func files(for draft: String) -> PhoneFiles {
        if let files = attached[draft] { return files }
        let files = PhoneFiles(ask: ask)
        attached[draft] = files
        return files
    }

    // MARK: reading

    /// Fresh for as long as the view that asks is there.
    func follow() async {
        while !Task.isCancelled {
            await refresh()
            // A Mac that doesn't answer may be too old to; don't nag it.
            try? await Task.sleep(for: .seconds(problem == nil ? 4 : 30))
        }
    }

    func follow(_ key: Key) async {
        while !Task.isCancelled {
            await read(key)
            try? await Task.sleep(for: .seconds(4))
        }
    }

    func refresh() async {
        turn += 1
        let mine = turn
        do {
            let next = try Board.decode(await ask("", .null))
            guard mine == turn else { return }
            if next != board { board = next }
            if problem != nil { problem = nil }
        } catch {
            guard mine == turn, let said = Self.refusal(error) else { return }
            if problem != said.text { problem = said.text }
        }
    }

    func read(_ key: Key) async {
        let mine = storyTurns[key, default: 0] + 1
        storyTurns[key] = mine
        do {
            let story = try await Story.read(await ask("card", ["root": .string(key.root), "id": .string(key.id)].json))
            guard storyTurns[key] == mine, stories[key] != story else { return }
            stories[key] = story
        } catch {
            // What was known stays; the overview says when the Mac is gone.
        }
    }

    /// Its page: git, files and where things stand. The Mac reads logs and asks
    /// GitHub for it, so not as often as the rest.
    func follow(folder root: String) async {
        while !Task.isCancelled {
            var pause = 15
            do {
                let brief = try JSONDecoder().decode(FolderBrief.self, from: await ask("folder", ["root": .string(root)].json))
                if folders[root] != brief { folders[root] = brief }
            } catch is CancellationError {
                pause = 3
            } catch {
                // An older Mac has no such page; the agents and projects are still there.
                pause = 60
            }
            try? await Task.sleep(for: .seconds(pause))
        }
    }

    /// One file that a folder's page lists.
    func file(_ path: String, in root: String) async -> Result<Data, Refusal> {
        struct Sent: Decodable { var data: Data }
        do {
            return .success(try JSONDecoder().decode(Sent.self, from: await ask("file", ["root": .string(root), "path": .string(path)].json)).data)
        } catch {
            return .failure(Self.refusal(error) ?? Refusal(text: "The connection to your Mac was lost. Try again."))
        }
    }

    /// Every pearl on the Mac and what connects them. Big, so only when asked for.
    func graph() async -> Result<SpaceData, Refusal> {
        do {
            let data = try await ask("graph", .null)
            return .success(try await Task.detached { try JSONDecoder().decode(SpaceData.self, from: data) }.value)
        } catch {
            return .failure(Self.refusal(error) ?? Refusal(text: "Waiting for your Mac…"))
        }
    }

    // MARK: doing something

    /// Say something to an agent, or answer what it asked.
    func send(_ text: String, to agent: Agent) async -> Result<Answer, Refusal> {
        guard let board, let root = board.job(of: agent).root ?? board.repos.first?.root else { return .failure(Refusal(text: "\(agent.name) is not running any more.")) }
        return await act("send", ["root": .string(root), "to": .string(agent.name), "body": .string(text),
                                  "about": board.job(of: agent).about.map { .string($0.id) } ?? .null])
    }

    /// Put an agent on a pearl nobody is on. Without `on`, a project's own leader.
    func start(_ key: Key, saying text: String, on harness: String? = nil) async -> Result<Answer, Refusal> {
        await act("start", ["root": .string(key.root), "id": .string(key.id), "said": .string(text), "on": harness.map { .string($0) } ?? .null])
    }

    /// Open a closed agent again, where it left off.
    func resume(_ agent: Agent) async -> Result<Answer, Refusal> {
        guard resuming.insert(agent.name).inserted else { return .success(Answer()) }
        defer { resuming.remove(agent.name) }
        return await act("resume", ["agent": .string(agent.name)])
    }

    /// Something new: an agent on it, or a team on a project of its own.
    func begin(_ start: Start) async -> Result<Answer, Refusal> {
        guard let with = try? JSONDecoder().decode([String: JSONValue].self, from: JSONEncoder().encode(start)) else { return .failure(Refusal(text: "Can't send that.")) }
        return await act("begin", with)
    }

    /// The models and templates to choose from.
    func teams(root: String?) async -> Result<Teams, Refusal> {
        do {
            return .success(try Teams.decode(await ask("teams", ["root": root.map { .string($0) } ?? .null].json)))
        } catch {
            return .failure(Self.refusal(error) ?? Refusal(text: "The connection to your Mac was lost. Try again."))
        }
    }

    func rename(_ project: Project, to name: String) async -> Result<Answer, Refusal> {
        await act("rename", ["root": .string(project.root), "id": .string(project.card.id), "name": .string(name)])
    }

    private func act(_ what: String, _ with: [String: JSONValue]) async -> Result<Answer, Refusal> {
        do {
            let answer = try JSONDecoder().decode(Answer.self, from: await ask(what, with.json))
            await refresh()
            return .success(answer)
        } catch {
            return .failure(Self.refusal(error) ?? Refusal(text: "The connection to your Mac was lost. Try again."))
        }
    }

    /// Nil when the connection went away: the app says that in its own place.
    static func refusal(_ error: Error) -> Refusal? {
        switch error {
        case let said as Refusal: said
        case is DecodingError: Refusal(text: "Can't read what your Mac says. Update SmoothFlow or Smooth.")
        default: nil
        }
    }

    /// The answer to one `flow.board`, or what went wrong in the Mac's own words.
    nonisolated static func unwrap(status: Int, data: Data) throws -> Data {
        guard status != 200 else { return data }
        let said = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
        throw Refusal(text: said ?? "Your Mac couldn't do that (\(status)).")
    }

    nonisolated static let tooOld = Refusal(text: "Your Mac doesn't answer about projects. Update Smooth on it.")
}

private extension [String: JSONValue] {
    var json: JSONValue { .object(self) }
}
