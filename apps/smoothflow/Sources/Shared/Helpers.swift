import Foundation

/// Agents that other agents started. They belong with the one that started them,
/// not beside it.
extension Array where Element == Agent {
    /// Whoever `leads` started, and whoever those started, except the ones in `taken`.
    func started(by leads: [Agent], except taken: Set<String>) -> [Agent] {
        var known = Set(leads.map(\.name))
        var found: [Agent] = []
        var isMore = true
        while isMore {
            isMore = false
            for a in self {
                guard let by = a.startedBy, known.contains(by), !known.contains(a.name), !taken.contains(a.name) else { continue }
                known.insert(a.name)
                found.append(a)
                isMore = true
            }
        }
        return found
    }

    /// The first agent in the line of those that started `a`, as far as they are
    /// here. `a` itself when nobody here did.
    func top(of a: Agent) -> String {
        var line = [a.name]
        while let by = first(where: { $0.name == line.last })?.startedBy, contains(where: { $0.name == by }) {
            // Names used again could close a circle, and then nobody would be listed.
            if line.contains(by) { return a.name }
            line.append(by)
        }
        return line.last ?? a.name
    }
}
