import Foundation

/// Something new to start: what the person wrote, where, and who works on it.
/// `th board begin` takes it.
struct Start: Encodable, Equatable, Sendable {
    enum Place: Hashable, Sendable {
        /// A folder there is.
        case folder(String)
        /// One to make, by its name.
        case new(String)
        /// A repository to clone.
        case clone(String)
    }

    var said: String
    var place: Place
    /// Nil for the usual agent.
    var team: Team?
    /// The agents may trust the folder.
    var trust = false

    private enum Key: String, CodingKey { case said, root, folder, clone, on, team, trust }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Key.self)
        try c.encode(said.trimmingCharacters(in: .whitespacesAndNewlines), forKey: .said)
        switch place {
        case let .folder(root): try c.encode(root, forKey: .root)
        case let .new(name): try c.encode(name.trimmingCharacters(in: .whitespacesAndNewlines), forKey: .folder)
        case let .clone(from): try c.encode(from.trimmingCharacters(in: .whitespacesAndNewlines), forKey: .clone)
        }
        // One agent needs no project around it.
        if let team, team.helpers.isEmpty { try c.encode(team.lead.short, forKey: .on) } else { try c.encodeIfPresent(team, forKey: .team) }
        try c.encode(trust, forKey: .trust)
    }

    /// The folder it is about to work in, as people call it. Nil until it is said.
    var folderName: String? {
        let name = switch place {
        case let .folder(root): (root as NSString).lastPathComponent
        case let .new(name): name
        case let .clone(from): Self.repoName(from)
        }
        let plain = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return plain.isEmpty ? nil : plain
    }

    /// `th` says exactly what is wrong; this only knows whether something is missing.
    var isReady: Bool { folderName != nil && !said.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    /// How long to wait for it: a clone takes as long as it takes.
    var patience: TimeInterval { if case .clone = place { 310 } else { 35 } }

    static func repoName(_ from: String) -> String {
        let last = from.trimmingCharacters(in: .whitespacesAndNewlines).split(whereSeparator: { "/:".contains($0) }).last.map(String.init) ?? ""
        return last.hasSuffix(".git") ? String(last.dropLast(4)) : last
    }

    /// "Build a recipe scaler that prints" is a folder called `recipe-scaler-prints`.
    static func suggestedFolder(for said: String) -> String {
        let small: Set = ["a", "an", "the", "to", "of", "for", "and", "in", "on", "with", "that", "which", "my", "our", "me", "i", "we", "want", "please", "can", "you", "it",
                          "build", "make", "create", "write", "start", "add", "new", "app", "project"]
        let words = said.lowercased().split { !($0.isASCII && ($0.isLetter || $0.isNumber)) }.map(String.init)
        return words.filter { !small.contains($0) }.prefix(3).joined(separator: "-")
    }
}

extension Seat {
    /// `codex:gpt-6.3-astra@high`, as `th` reads it.
    var short: String { on + (model.map { ":\($0)" } ?? "") + (effort.map { "@\($0)" } ?? "") }
}

extension Team {
    /// "Claude Code, Opus 5.6 at high effort and 2 helpers"
    var summary: String {
        lead.runsOn + (helpers.isEmpty ? "" : " and \(helpers.count == 1 ? "1 helper" : "\(helpers.count) helpers")")
    }
}
