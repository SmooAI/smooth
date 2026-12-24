import AppKit

/// The board, kept fresh while the app runs.
@MainActor
final class BoardStore: ObservableObject {
    @Published private(set) var board: Board?
    /// Why there is no board, in words for a person.
    @Published private(set) var problem: String?

    /// The daemon to ask, or nil while there is none.
    var address: () -> DaemonAddress.Endpoint? = { nil }
    private var polling: Task<Void, Never>?

    /// Asks often while the window can be seen, and now and then when it can't:
    /// the Dock badge should still count who waits.
    func start(isVisible: @escaping @MainActor () -> Bool) {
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
        guard let address = address() else { return }
        var req = URLRequest(url: address.httpBase.appendingPathComponent("api/board"))
        req.timeoutInterval = 30
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        do {
            let (data, response) = try await URLSession.shared.data(for: req)
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            guard status == 200 else {
                set(problem: Self.explain(status: status, body: data))
                return
            }
            let next = try Board.decode(data)
            if next != board { board = next }
            set(problem: nil)
        } catch is DecodingError {
            set(problem: "Can't read what th says. Update SmoothFlow or th.")
        } catch {
            // The connection has its own line in the sidebar; what was known stays.
        }
    }

    /// Give a project another name. `th` keeps the issue key the old one starts with.
    func rename(_ place: BoardPlace, to name: String) async {
        guard case let .project(root, id) = place, let address = address() else { return }
        var req = URLRequest(url: address.httpBase.appendingPathComponent("api/board/rename"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let t = address.token { req.setValue(t, forHTTPHeaderField: "X-Smooth-Token") }
        req.httpBody = try? JSONEncoder().encode(["root": root, "id": id, "name": name])
        do {
            let (data, response) = try await URLSession.shared.data(for: req)
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            if status != 200 { return set(problem: Self.explain(status: status, body: data)) }
            await refresh()
        } catch {
            set(problem: "Can't rename it: \(error.localizedDescription)")
        }
    }

    private func set(problem said: String?) {
        if problem != said { problem = said }
    }

    nonisolated static func explain(status: Int, body: Data) -> String {
        if status == 404 { return "This daemon is too old to show projects. Update it." }
        let said = (try? JSONSerialization.jsonObject(with: body) as? [String: Any])?["error"] as? String
        return said ?? "Can't load projects (\(status))."
    }
}
