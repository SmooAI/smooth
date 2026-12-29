import Foundation
import Observation

/// Whether an agent uses the Mac or waits for an answer, for Home (SMOODEV-4324). Names
/// only: answering, Stop and taking over go through the Mac's screen, behind the face.
@MainActor
@Observable
final class MacAgents {
    struct Names: Decodable, Equatable, Sendable {
        var agent: String
        var app: String
    }

    struct Now: Decodable, Equatable, Sendable {
        var work: Names?
        var question: Names?
        var held: Bool

        var words: String {
            if let question { return "\(question.agent) wants to use \(question.app) on your Mac" }
            if held { return work.map { "You have taken over your Mac. \($0.agent) waits." } ?? "You have taken over your Mac. Agents wait." }
            return work.map { "\($0.agent) is using \($0.app) on your Mac" } ?? ""
        }
    }

    /// nil while nothing goes on.
    private(set) var now: Now?
    typealias Ask = @MainActor () async throws -> Data
    @ObservationIgnored private let ask: Ask

    init(ask: @escaping Ask) { self.ask = ask }

    /// While Home is there and connected.
    func follow() async {
        now = nil
        while !Task.isCancelled {
            let pause = await refresh()
            try? await Task.sleep(for: .seconds(pause))
        }
    }

    /// Returns how long to wait before the next time.
    func refresh() async -> Int {
        do {
            let n = try await JSONDecoder().decode(Now.self, from: ask())
            let shown = n.work != nil || n.question != nil || n.held ? n : nil
            if now != shown { now = shown }
            return 4
        } catch is CancellationError {
            return 3
        } catch {
            // An older Mac, or SmoothFlow isn't open there: nothing to say about it.
            if now != nil { now = nil }
            return 30
        }
    }
}
