import Foundation

enum MacSocketEvent: Sendable {
    case connected
    case frame(Data)
    case disconnected(reason: String)
}

/// The WebSocket to one Mac. It dials, reads until the connection drops, waits,
/// and dials again until `close()`; every (re)connect and drop is an event.
actor MacSocket {
    /// A big diff, sealed and base64ed, can pass URLSession's 1 MiB default.
    static let maximumMessageBytes = 8 * 1024 * 1024
    static let pingInterval: Duration = .seconds(30)

    private let url: URL
    private let session: URLSession
    private var task: URLSessionWebSocketTask?
    private var supervisor: Task<Void, Never>?
    private var heartbeat: Task<Void, Never>?
    private var isClosed = false

    init(url: URL, session: URLSession = .shared) {
        self.url = url
        self.session = session
    }

    /// The address a paired phone dials: `?device=` says whose key opens its frames.
    static func phoneURL(_ base: URL, device: String) -> URL? {
        guard var parts = URLComponents(url: base, resolvingAgainstBaseURL: false) else { return nil }
        parts.queryItems = [URLQueryItem(name: "device", value: device)]
        return parts.url
    }

    /// How long to wait before dial number `attempt + 1`: random, up to 1, 2, 4 … 30 s.
    static func backoff(attempt: Int, jitter: (ClosedRange<Double>) -> Double = { .random(in: $0) }) -> Double {
        jitter(0 ... min(30, pow(2, Double(max(0, attempt)))))
    }

    func connect() -> AsyncStream<MacSocketEvent> {
        isClosed = false
        return AsyncStream { events in
            supervisor = Task { await self.run(events) }
            events.onTermination = { _ in Task { await self.close() } }
        }
    }

    func send(data: Data) async throws {
        guard let task else { throw URLError(.notConnectedToInternet) }
        try await task.send(.string(String(decoding: data, as: UTF8.self)))
    }

    func close() {
        isClosed = true
        heartbeat?.cancel()
        supervisor?.cancel()
        task?.cancel(with: .goingAway, reason: nil)
        (heartbeat, supervisor, task) = (nil, nil, nil)
    }

    private func run(_ events: AsyncStream<MacSocketEvent>.Continuation) async {
        var attempt = 0
        while !isClosed, !Task.isCancelled {
            let socket = session.webSocketTask(with: url)
            socket.maximumMessageSize = Self.maximumMessageBytes
            task = socket
            socket.resume()
            events.yield(.connected)
            keepAlive(socket)
            let (reason, heard) = await read(socket, events)
            heartbeat?.cancel()
            if isClosed || Task.isCancelled { break }
            events.yield(.disconnected(reason: reason))
            // Only a Mac that spoke starts the waiting over.
            attempt = heard ? 0 : attempt + 1
            try? await Task.sleep(for: .seconds(Self.backoff(attempt: attempt)))
        }
        events.finish()
    }

    private func read(_ socket: URLSessionWebSocketTask, _ events: AsyncStream<MacSocketEvent>.Continuation) async -> (String, heard: Bool) {
        var heard = false
        while true {
            do {
                switch try await socket.receive() {
                case let .string(text): events.yield(.frame(Data(text.utf8)))
                case let .data(bytes): events.yield(.frame(bytes))
                @unknown default: continue
                }
                heard = true
            } catch {
                return (error.localizedDescription, heard)
            }
        }
    }

    private func keepAlive(_ socket: URLSessionWebSocketTask) {
        heartbeat?.cancel()
        heartbeat = Task {
            while !Task.isCancelled {
                try? await Task.sleep(for: Self.pingInterval)
                if !Task.isCancelled { socket.sendPing { _ in } }
            }
        }
    }
}
