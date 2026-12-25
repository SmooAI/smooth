import Foundation

/// The board half of a surface tab: a project with a pane for every agent on
/// it, or an agent that is on no project. The board decides which panes there
/// are; the person decides which of them are on screen.
struct BoardView: Equatable, Sendable {
    let place: BoardPlace
    var title: String
    /// Which agent each pane shows.
    var agents: [PaneID: String] = [:]
    /// The one agent that has the whole tab. Nil shows everybody.
    var only: String?
    /// Closed by hand, so they stay away until the project is opened again.
    var closed: Set<String> = []

    /// Whose page belongs beside the terminals.
    var subject: BoardPlace { only.map(BoardPlace.agent) ?? place }
}

extension SurfaceTab {
    init(id: Int, place: BoardPlace, title: String) {
        self.init(id: id, pane: PaneID.next())
        board = BoardView(place: place, title: title)
    }

    var focusedAgent: String? { board?.agents[focused] }

    /// Show one agent, or everybody again.
    mutating func show(only name: String?) {
        board?.only = name
        if let name { board?.closed.remove(name) } else { board?.closed = [] }
    }

    /// Bring the panes in line with who is on it now, the leader first. The
    /// layout is only rebuilt when somebody came or went, so a divider the
    /// person moved stays.
    mutating func sync(crew: [Agent]) {
        guard var b = board else { return }
        if let only = b.only, !crew.contains(where: { $0.name == only }) { b.only = nil }
        // Somebody without a terminal here has little to show next to the rest.
        let shown = crew.filter { $0.name == b.only || ($0.hasTerminal && !b.closed.contains($0.name)) }
        let names = (shown.isEmpty ? crew.filter { !b.closed.contains($0.name) } : shown).map(\.name)

        let kept = b.agents.filter { names.contains($0.value) }
        let was = focusedAgent
        if Set(kept.values) != Set(names) || kept.count != panes.count || kept.count != names.count {
            // An empty tab keeps the one pane that says nobody is here.
            var free = panes.filter { kept[$0] == nil }
            let ids = (names.isEmpty ? [""] : names).map { name in
                kept.first { $0.value == name }?.key ?? (free.isEmpty ? PaneID.next() : free.removeFirst())
            }
            var divider = 0.6
            if case let .split(true, .leaf, _, f) = root { divider = f }
            root = Self.arrange(ids, divider: divider)
            b.agents = Dictionary(uniqueKeysWithValues: zip(ids, names))
        }
        let pane = { (name: String?) in b.agents.first { $0.value == name }?.key }
        focused = pane(b.only) ?? pane(was) ?? root.leaves[0]
        zoomed = panes.count > 1 ? pane(b.only) : nil
        board = b
    }

    /// The leader large on the left. Up to three helpers in a column beside it,
    /// more in two.
    static func arrange(_ ids: [PaneID], divider: Double) -> PaneNode {
        guard ids.count > 1 else { return .leaf(ids[0]) }
        let helpers = Array(ids.dropFirst())
        let side: PaneNode
        if helpers.count <= 3 {
            side = stack(helpers)
        } else {
            let half = (helpers.count + 1) / 2
            side = .split(horizontal: true, first: stack(Array(helpers.prefix(half))), second: stack(Array(helpers.dropFirst(half))), fraction: 0.5)
        }
        return .split(horizontal: true, first: .leaf(ids[0]), second: side, fraction: helpers.count > 3 ? min(divider, 0.5) : divider)
    }

    private static func stack(_ ids: [PaneID]) -> PaneNode {
        guard ids.count > 1 else { return .leaf(ids[0]) }
        return .split(horizontal: false, first: .leaf(ids[0]), second: stack(Array(ids.dropFirst())), fraction: 1 / Double(ids.count))
    }
}
