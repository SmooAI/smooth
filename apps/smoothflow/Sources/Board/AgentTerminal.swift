import AppKit

/// The live terminal of an agent `th` runs in the background, in a native
/// surface. Closing the connection only stops watching: the agent runs on.
@MainActor
final class AgentTerminal {
    let name: String
    let surface: TerminalSurfaceView
    private let address: () -> DaemonAddress.Endpoint?
    /// Whether there is still something to watch.
    private let isRunning: () -> Bool
    private var socket: URLSessionWebSocketTask?
    private var retry: Task<Void, Never>?
    private var failures = 0
    private var isClosed = false

    init(name: String, address: @escaping () -> DaemonAddress.Endpoint?, isRunning: @escaping () -> Bool) {
        self.name = name
        self.address = address
        self.isRunning = isRunning
        surface = TerminalSurfaceView(sessionId: "agent:\(name)")
        surface.onInput = { [weak self] data in self?.socket?.send(.data(data)) { _ in } }
        surface.onResize = { [weak self] cols, rows in self?.resized(cols, rows) }
    }

    /// The first size starts it, so the agent is drawn once, at the right size.
    private func resized(_ cols: Int, _ rows: Int) {
        guard let socket else { return connect() }
        socket.send(.string(#"{"cols":\#(cols),"rows":\#(rows)}"#)) { _ in }
    }

    func connect() {
        guard !isClosed, socket == nil, let address = address() else { return }
        retry?.cancel()
        let g = surface.gridSize
        let task = URLSession.shared.webSocketTask(with: Self.url(address, agent: name, cols: g.cols, rows: g.rows))
        task.maximumMessageSize = 16 << 20
        socket = task
        task.resume()
        // A new connection draws the whole screen; what is there is the old one.
        surface.feed(Data("\u{1b}c".utf8))
        listen(task)
    }

    private func listen(_ task: URLSessionWebSocketTask) {
        task.receive { [weak self] result in
            DispatchQueue.main.async {
                guard let self, self.socket === task else { return }
                switch result {
                case let .success(.data(d)):
                    self.failures = 0
                    self.surface.feed(d)
                    self.listen(task)
                case .success:
                    self.listen(task)
                case .failure:
                    self.socket = nil
                    self.comeBack()
                }
            }
        }
    }

    /// The daemon restarted, or the agent ended. Only the first is worth a try.
    private func comeBack() {
        guard !isClosed else { return }
        failures += 1
        let wait = Self.delay(after: failures)
        retry = Task { [weak self] in
            try? await Task.sleep(for: .seconds(wait))
            guard let self, !Task.isCancelled else { return }
            if self.isRunning() { self.connect() } else { self.comeBack() }
        }
    }

    nonisolated static func delay(after failures: Int) -> Int { min(1 << min(failures - 1, 4), 10) }

    func close() {
        isClosed = true
        retry?.cancel()
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        surface.removeFromSuperview()
    }

    nonisolated static func url(_ address: DaemonAddress.Endpoint, agent: String, cols: Int, rows: Int) -> URL {
        var c = URLComponents(url: address.httpBase.appendingPathComponent("api/board/terminal"), resolvingAgainstBaseURL: false)!
        c.scheme = "ws"
        c.queryItems = [URLQueryItem(name: "agent", value: agent), URLQueryItem(name: "cols", value: String(cols)), URLQueryItem(name: "rows", value: String(rows))]
            + (address.token.map { [URLQueryItem(name: "token", value: $0)] } ?? [])
        // `+` is a space to the daemon, and a token may hold one.
        c.percentEncodedQuery = c.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        return c.url!
    }
}
