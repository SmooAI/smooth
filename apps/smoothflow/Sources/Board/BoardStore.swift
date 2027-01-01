import AppKit
import Observation

/// The board, kept fresh while the app runs, and what a person does on it.
@MainActor
final class BoardStore: ObservableObject {
    @Published private(set) var board: Board?
    /// Why there is no board, in words for a person.
    @Published private(set) var problem: String?
    let stories = Stories()
    /// The pearl the Pearls page should show next.
    @Published var asked: PearlsPage.Opened?

    /// The daemon to ask, or nil while there is none.
    var address: () -> DaemonAddress.Endpoint? = { nil }
    private var isVisible: @MainActor () -> Bool = { true }
    private var polling: Task<Void, Never>?
    /// What was said with each agent, by its name.
    private var conversations: [String: Talking] = [:]

    /// Asks often while the window can be seen, and now and then when it can't:
    /// the Dock badge should still count who waits.
    func start(isVisible: @escaping @MainActor () -> Bool) {
        self.isVisible = isVisible
        polling = Task { [weak self] in
            var sinceLast = 0
            while !Task.isCancelled {
                if sinceLast == 0 { await self?.refresh() }
                try? await Task.sleep(for: .seconds(3))
                sinceLast = isVisible() || sinceLast >= 5 ? 0 : sinceLast + 1
            }
        }
    }

    func stop() { polling?.cancel() }

    func refresh() async {
        guard address() != nil else { return }
        do {
            let next = try Board.decode(await ask(""))
            if next != board { board = next }
            set(problem: nil)
        } catch let said as Refusal {
            set(problem: said.text)
        } catch is DecodingError {
            set(problem: Self.unreadable)
        } catch {
            // The connection has its own line in the sidebar; what was known stays.
        }
    }

    /// Give a project another name. `th` keeps the issue key the old one starts with.
    func rename(_ place: BoardPlace, to name: String) async {
        guard case let .project(root, id) = place else { return }
        if case let .failure(said) = await act("rename", RenameBody(root: root, id: id, name: name)) { set(problem: said.text) }
    }

    private func set(problem said: String?) {
        if problem != said { problem = said }
    }

    // MARK: one card's story

    /// Keep a story fresh for as long as the view that asks is there.
    func follow(_ key: Stories.Key?) async {
        guard let key else { return }
        while !Task.isCancelled {
            // Once even when the window is covered, or it is empty when it comes back.
            if isVisible() || stories.known[key] == nil { await read(key) }
            try? await Task.sleep(for: .seconds(3))
        }
    }

    func read(_ key: Stories.Key) async {
        guard address() != nil else { return }
        let turn = stories.nextTurn(key)
        do {
            let data = try await ask("card", [URLQueryItem(name: "root", value: key.root), URLQueryItem(name: "id", value: key.id)])
            stories.keep(try await Story.read(data), of: key, turn: turn)
        } catch let said as Refusal {
            stories.failed(said.text)
        } catch is DecodingError {
            stories.failed(Self.unreadable)
        } catch {}
    }

    /// A folder's page. The daemon reads logs and asks GitHub for it, so not as
    /// often as the rest.
    func follow(folder root: String) async {
        while !Task.isCancelled {
            if isVisible() || stories.folders[root] == nil,
               let data = try? await ask("folder", [URLQueryItem(name: "root", value: root)]),
               let brief = try? JSONDecoder().decode(FolderBrief.self, from: data) { stories.keep(brief, of: root) }
            try? await Task.sleep(for: .seconds(15))
        }
    }

    func teams(root: String?) async -> Result<Teams, Refusal> {
        do {
            return .success(try Teams.decode(await ask("teams", root.map { [URLQueryItem(name: "root", value: $0)] } ?? [])))
        } catch {
            return .failure(Self.refusal(error))
        }
    }

    /// Every pearl and what connects them.
    func graph() async -> Result<SpaceData, Refusal> {
        do {
            let data = try await ask("graph")
            return .success(try await Task.detached { try JSONDecoder().decode(SpaceData.self, from: data) }.value)
        } catch {
            return .failure(Self.refusal(error))
        }
    }

    func talking(with agent: String) -> Talking {
        if let known = conversations[agent] { return known }
        let new = Talking(agent: agent) { [weak self] in self?.isVisible() ?? false } ask: { [weak self] what, with in
            guard let self else { throw CancellationError() }
            guard what == "talk" else { return try await ask(what, body: JSONSerialization.data(withJSONObject: with.mapValues(\.json))) }
            return try await ask(what, with.sorted { $0.key < $1.key }.map { URLQueryItem(name: $0.key, value: "\($0.value.json)") })
        } words: { error in
            error is Refusal || error is DecodingError ? Self.refusal(error).text : nil
        }
        conversations[agent] = new
        return new
    }

    // MARK: doing something

    struct RenameBody: Encodable { var root, id, name: String }
    struct SendBody: Encodable { var root, to, body: String; var about: String? }
    struct StartBody: Encodable { var root, id, said: String; var on: String? }
    struct ResumeBody: Encodable { var agent: String }
    struct TeamBody: Encodable { var root, id: String; var team: Team }
    struct TemplateBody: Encodable { var root, name: String; var team: Team }

    /// What `th` said about it, for the person to read.
    struct Answer: Decodable { var note, id, root, agent: String? }

    /// Something new: an agent on it, or a team on a project of its own.
    func begin(_ start: Start) async -> Result<Answer, Refusal> { await act("begin", start, patience: start.patience) }

    func act(_ what: String, _ body: some Encodable, patience: TimeInterval = 35) async -> Result<Answer, Refusal> {
        do {
            let answer = try JSONDecoder().decode(Answer.self, from: await ask(what, body: JSONEncoder().encode(body), patience: patience))
            await refresh()
            return .success(answer)
        } catch {
            return .failure(Self.refusal(error))
        }
    }

    // MARK: the daemon

    struct Refusal: Error, Equatable { var text: String }

    private static let unreadable = "Can't read what th says. Update SmoothFlow or th."

    private static func refusal(_ error: Error) -> Refusal {
        error as? Refusal ?? Refusal(text: error is DecodingError ? unreadable : "Smooth is not answering. Try again.")
    }

    private func ask(_ path: String, _ query: [URLQueryItem] = [], body: Data? = nil, patience: TimeInterval = 35) async throws -> Data {
        guard let address = address() else { throw Refusal(text: "Not connected to Smooth.") }
        var req = URLRequest(url: Self.url(address, path, query))
        req.timeoutInterval = patience
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        if let body {
            req.httpMethod = "POST"
            req.httpBody = body
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200 else { throw Refusal(text: Self.explain(status: status, body: data)) }
        return data
    }

    nonisolated static func url(_ address: DaemonAddress.Endpoint, _ path: String, _ query: [URLQueryItem] = []) -> URL {
        var c = URLComponents(url: address.httpBase.appendingPathComponent(path.isEmpty ? "api/board" : "api/board/\(path)"), resolvingAgainstBaseURL: false)!
        if !query.isEmpty { c.queryItems = query }
        // `+` is a space to the daemon.
        c.percentEncodedQuery = c.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        return c.url!
    }

    nonisolated static func explain(status: Int, body: Data) -> String {
        let said = (try? JSONSerialization.jsonObject(with: body) as? [String: Any])?["error"] as? String
        if status == 404, said == nil || said == "not_found" { return "This daemon is too old to show projects. Update it." }
        return said ?? "Can't load projects (\(status))."
    }
}

/// Stories read so far, so a project that was open before is there at once, and
/// what the person was writing.
@MainActor
@Observable
final class Stories {
    struct Key: Hashable, Sendable { var root, id: String }

    private(set) var known: [Key: Story] = [:]
    /// What each folder's page says, by its root.
    private(set) var folders: [String: FolderBrief] = [:]
    private(set) var problem: String?
    /// Half-written messages, by what they are for.
    var drafts: [String: String] = [:]
    @ObservationIgnored private var turns: [Key: Int] = [:]

    func nextTurn(_ key: Key) -> Int {
        turns[key, default: 0] += 1
        return turns[key]!
    }

    /// Answers can overtake each other; an old one must not undo a new one.
    func keep(_ story: Story, of key: Key, turn: Int) {
        if problem != nil { problem = nil }
        guard turns[key] == turn, known[key] != story else { return }
        if known.count >= 40, known[key] == nil { known = [:] }
        known[key] = story
    }

    func keep(_ brief: FolderBrief, of root: String) {
        if folders[root] != brief { folders[root] = brief }
    }

    func failed(_ said: String) {
        if problem != said { problem = said }
    }
}

private extension Talking.Field {
    var json: Any {
        switch self {
        case let .text(s): s
        case let .number(n): n
        }
    }
}
