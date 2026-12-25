import Foundation

/// The flow WebSocket (`/api/flow/ws`) plus the one-shot HTTP siblings.
/// Reconnects with backoff; every decoded frame goes through `store.apply`
/// and the resulting effects to `onEffects`.
@MainActor
final class FlowClient {
    let store: FlowStore
    var onEffects: ([StoreEffect]) -> Void = { _ in }

    private(set) var address: DaemonAddress.Endpoint?
    private var task: URLSessionWebSocketTask?
    private var session: URLSession = .shared
    private var backoff: TimeInterval = 1
    private var closed = false
    private var reconnectTimer: Timer?

    init(store: FlowStore) { self.store = store }

    static let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "dev"

    func connect(to endpoint: DaemonAddress.Endpoint) {
        address = endpoint
        closed = false
        backoff = 1
        open()
    }

    func disconnect() {
        closed = true
        reconnectTimer?.invalidate()
        task?.cancel(with: .goingAway, reason: nil)
        task = nil
        store.connection = .disconnected(reason: nil)
    }

    /// `seq` rides on the frame so the engine's reply (`flow.error.ref`) can be
    /// matched to it; most frames need none.
    func send(_ frame: ClientFrame, seq: Int? = nil) {
        guard let task, store.connection.isConnected else { return }
        // Text, not binary: the engine's WS loop only reads `Message::Text`.
        task.send(.string(frame.encodeText(seq: seq))) { [weak self] error in
            if let error { Task { @MainActor in self?.dropped("send failed: \(error.localizedDescription)") } }
        }
    }

    /// `GET /api/flow/sessions/{id}/handoff`
    func handoff(for id: String) async throws -> Handoff {
        guard let address else { throw URLError(.cannotConnectToHost) }
        let url = address.httpBase.appendingPathComponent("api/flow/sessions/\(id)/handoff")
        var req = URLRequest(url: url)
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        let (data, resp) = try await session.data(for: req)
        if let code = (resp as? HTTPURLResponse)?.statusCode, code != 200 { throw URLError(code == 401 ? .userAuthenticationRequired : .badServerResponse) }
        return try JSONDecoder().decode(Handoff.self, from: data)
    }

    /// `POST /api/flow/sessions` — `flow.new` over HTTP, for the callers that
    /// must know WHICH session they made: the reply names it, so ⌘N / a
    /// split puts it in the pane that asked (SMOODEV-4111). A WebSocket
    /// `flow.new` only broadcasts, and another client's session can land first.
    func createSession(_ n: NewSession) async throws -> Session {
        guard let address else { throw URLError(.cannotConnectToHost) }
        var req = URLRequest(url: address.httpBase.appendingPathComponent("api/flow/sessions"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        req.httpBody = try JSONSerialization.data(withJSONObject: n.fields.compactMapValues { v -> Any? in
            if case Optional<Any>.none = v { return nil }
            return v
        })
        let (data, resp) = try await session.data(for: req)
        if let code = (resp as? HTTPURLResponse)?.statusCode, code != 200 {
            struct Refusal: Decodable { var error: String }
            if let r = try? JSONDecoder().decode(Refusal.self, from: data) { throw FlowClientError.refused(r.error) }
            throw URLError(code == 401 ? .userAuthenticationRequired : .badServerResponse)
        }
        struct Reply: Decodable { var session: Session }
        return try JSONDecoder().decode(Reply.self, from: data).session
    }

    /// `GET /api/flow/infer?cwd=…` — the New Session dialog's read-only
    /// context. `nil` infers from the daemon's own workspace (th-c103c1).
    func infer(cwd: String?) async throws -> InferredContext {
        guard let address else { throw URLError(.cannotConnectToHost) }
        var comps = URLComponents(url: address.httpBase.appendingPathComponent("api/flow/infer"), resolvingAgainstBaseURL: false)
        if let cwd, !cwd.isEmpty { comps?.queryItems = [URLQueryItem(name: "cwd", value: cwd)] }
        guard let url = comps?.url else { throw URLError(.badURL) }
        var req = URLRequest(url: url)
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        let (data, resp) = try await session.data(for: req)
        if let code = (resp as? HTTPURLResponse)?.statusCode, code != 200 { throw URLError(code == 401 ? .userAuthenticationRequired : .badServerResponse) }
        return try JSONDecoder().decode(InferredContext.self, from: data)
    }

    /// `GET /api/flow/repos?q=` (th-145e6b) — git checkouts under `$HOME`
    /// matching `query`, best first.
    func repos(query: String, limit: Int = 12) async throws -> RepoList {
        guard let address else { throw URLError(.cannotConnectToHost) }
        var comps = URLComponents(url: address.httpBase.appendingPathComponent("api/flow/repos"), resolvingAgainstBaseURL: false)
        comps?.queryItems = [URLQueryItem(name: "q", value: query), URLQueryItem(name: "limit", value: String(limit))]
        guard let url = comps?.url else { throw URLError(.badURL) }
        var req = URLRequest(url: url)
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        let (data, resp) = try await session.data(for: req)
        if let code = (resp as? HTTPURLResponse)?.statusCode, code != 200 { throw URLError(code == 401 ? .userAuthenticationRequired : .badServerResponse) }
        return try JSONDecoder().decode(RepoList.self, from: data)
    }

    /// `POST /api/flow/repos/rescan` — re-walk `$HOME` in the background.
    func rescanRepos() async throws {
        guard let address else { throw URLError(.cannotConnectToHost) }
        var req = URLRequest(url: address.httpBase.appendingPathComponent("api/flow/repos/rescan"))
        req.httpMethod = "POST"
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        _ = try await session.data(for: req)
    }

    /// `GET /api/flow/harnesses` — every manifest, hidden ones flagged (Settings).
    func allHarnesses() async throws -> [HarnessInfo] {
        try await harnessCall(method: "GET", path: "api/flow/harnesses", body: nil)
    }

    /// `PUT /api/flow/harnesses/prefs {order?, hidden?}` — returns the full list.
    func putHarnessPrefs(order: [String]?, hidden: [String]?) async throws -> [HarnessInfo] {
        var obj: [String: Any] = [:]
        if let order { obj["order"] = order }
        if let hidden { obj["hidden"] = hidden }
        return try await harnessCall(method: "PUT", path: "api/flow/harnesses/prefs", body: try JSONSerialization.data(withJSONObject: obj))
    }

    private struct HarnessList: Decodable { var harnesses: [HarnessInfo] }

    // ── phone pairing (th-d98fde) ────────────────────────────────────────────

    /// `POST /api/flow/pair` — mint a QR.
    func beginPairing() async throws -> PairingBegin {
        try await jsonCall(method: "POST", path: "api/flow/pair")
    }

    /// `GET /api/flow/pair/{id}` — poll until scanned.
    func pairingStatus(_ id: String) async throws -> PairingPoll {
        try await jsonCall(method: "GET", path: "api/flow/pair/\(id)")
    }

    /// `GET /api/flow/pairings`
    /// `findable`: phones can find this Mac for the next few seconds. Only while the
    /// person has the phones screen open.
    func pairings(findable: Bool = false) async throws -> PairingsList {
        try await jsonCall(method: "GET", path: "api/flow/pairings", query: findable ? "nearby=1" : nil)
    }

    /// `PUT /api/flow/knock` — let the asking phone in, or not.
    func answerKnock(_ id: String, allow: Bool) async throws {
        struct Answer: Encodable { var id: String; var allow: Bool }
        try await put("api/flow/knock", JSONEncoder().encode(Answer(id: id, allow: allow)))
    }

    /// `DELETE /api/flow/pairings/{device}` → whether a pairing was removed.
    func revokePairing(_ device: String) async throws -> Bool {
        struct Reply: Decodable { var revoked: Bool }
        let r: Reply = try await jsonCall(method: "DELETE", path: "api/flow/pairings/\(device)")
        return r.revoked
    }

    /// `PUT /api/flow/phones` — let paired phones in over Tailscale, or not.
    func shareWithPhones(_ on: Bool) async throws {
        try await put("api/flow/phones", JSONEncoder().encode(["tailnet": on]))
    }

    private func put(_ path: String, _ body: Data) async throws {
        guard let address else { throw URLError(.cannotConnectToHost) }
        var req = URLRequest(url: address.httpBase.appendingPathComponent(path))
        req.httpMethod = "PUT"
        req.httpBody = body
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        let (data, resp) = try await session.data(for: req)
        guard (resp as? HTTPURLResponse)?.statusCode != 200 else { return }
        if let refusal = try? JSONDecoder().decode(TailnetRefusal.self, from: data) { throw refusal }
        throw URLError(.badServerResponse)
    }

    private func jsonCall<T: Decodable>(method: String, path: String, query: String? = nil) async throws -> T {
        guard let address else { throw URLError(.cannotConnectToHost) }
        var url = address.httpBase.appendingPathComponent(path)
        if let query { url.append(queryItems: URLComponents(string: "?" + query)?.queryItems ?? []) }
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        let (data, resp) = try await session.data(for: req)
        if let code = (resp as? HTTPURLResponse)?.statusCode, code != 200 { throw URLError(code == 401 ? .userAuthenticationRequired : .badServerResponse) }
        return try JSONDecoder().decode(T.self, from: data)
    }

    private func harnessCall(method: String, path: String, body: Data?) async throws -> [HarnessInfo] {
        guard let address else { throw URLError(.cannotConnectToHost) }
        var req = URLRequest(url: address.httpBase.appendingPathComponent(path))
        req.httpMethod = method
        req.httpBody = body
        if body != nil { req.setValue("application/json", forHTTPHeaderField: "Content-Type") }
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        let (data, resp) = try await session.data(for: req)
        if let code = (resp as? HTTPURLResponse)?.statusCode, code != 200 { throw URLError(code == 401 ? .userAuthenticationRequired : .badServerResponse) }
        return try JSONDecoder().decode(HarnessList.self, from: data).harnesses
    }

    private func open() {
        guard let address, !closed else { return }
        store.connection = .connecting
        let t = session.webSocketTask(with: address.wsURL)
        task = t
        t.resume()
        // Identify ourselves before the first server frame; the engine ignores
        // it until the follow-up that reads it, by contract (unknown ⇒ ignored).
        t.send(.string(ClientFrame.hello(client: "smoothflow", version: Self.version).encodeText())) { _ in }
        receive(on: t)
    }

    private func receive(on t: URLSessionWebSocketTask) {
        t.receive { [weak self] result in
            Task { @MainActor in
                guard let self, self.task === t else { return }
                switch result {
                case let .failure(error):
                    self.dropped(error.localizedDescription)
                case let .success(message):
                    let data: Data
                    switch message {
                    case let .data(d): data = d
                    case let .string(s): data = Data(s.utf8)
                    @unknown default: data = Data()
                    }
                    if let frame = try? FlowFrame.decode(data) {
                        if case .hello = frame { self.backoff = 1 }
                        let effects = self.store.apply(frame)
                        if !effects.isEmpty { self.onEffects(effects) }
                    }
                    self.receive(on: t)
                }
            }
        }
    }

    private func dropped(_ reason: String) {
        task?.cancel()
        task = nil
        store.connection = .disconnected(reason: reason)
        guard !closed else { return }
        reconnectTimer?.invalidate()
        reconnectTimer = Timer.scheduledTimer(withTimeInterval: backoff, repeats: false) { [weak self] _ in
            Task { @MainActor in self?.open() }
        }
        backoff = min(backoff * 2, 15)
    }
}

enum FlowClientError: LocalizedError {
    /// The engine said no, in its own words (`{"error": …}`).
    case refused(String)

    var errorDescription: String? {
        switch self {
        case let .refused(msg): msg
        }
    }
}
