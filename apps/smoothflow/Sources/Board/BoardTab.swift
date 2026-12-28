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
    /// Panes with a terminal, and the agent each belongs to ("" for none).
    /// Which session it is stands in the tab, as for any terminal.
    var terminals: [PaneID: String] = [:]
    /// Terminals closed by hand: they run on, and come back with the agent.
    var closedTerminals: Set<String> = []
    /// How the others stood while one agent and its terminals have the tab.
    var away: [String: PaneNode] = [:]

    /// Whose page belongs beside the terminals.
    var subject: BoardPlace { only.map(BoardPlace.agent) ?? place }
}

extension SurfaceTab {
    init(id: Int, place: BoardPlace, title: String) {
        self.init(id: id, pane: PaneID.next())
        board = BoardView(place: place, title: title)
    }

    var focusedAgent: String? { board?.agents[focused] }

    /// The agent the focused pane belongs to: its own, or the one its terminal
    /// was split off from.
    var focusedParent: String? { focusedAgent ?? board?.terminals[focused] }

    /// Show one agent, or everybody again.
    mutating func show(only name: String?) {
        board?.only = name
        board?.closedTerminals = []
        zoomed = nil
        if let name { board?.closed.remove(name) } else { board?.closed = [] }
        if let pane = board?.agents.first(where: { $0.value == name })?.key { focused = pane }
    }

    /// A terminal beside the focused pane, belonging to the same agent. The
    /// caller syncs, and puts a shell in it.
    mutating func splitTerminal(_ direction: SplitDirection) -> PaneID {
        let parent = focusedParent ?? ""
        let fresh = split(direction)
        sessions[fresh] = nil
        board?.terminals[fresh] = parent
        return fresh
    }

    /// Bring the panes in line with who is on it now, the leader first. The
    /// layout is only rebuilt when somebody came or went, so a divider the
    /// person moved stays. An agent and its terminals (`children`: session and
    /// agent) stay together, the way the person arranged them.
    mutating func sync(crew: [Agent], children: [(session: String, agent: String)] = []) {
        guard var b = board else { return }
        if let only = b.only, !crew.contains(where: { $0.name == only }) { b.only = nil }
        // Somebody who has stopped has little to show next to the rest.
        let shown = crew.filter { $0.name == b.only || ($0.canBeShown && !b.closed.contains($0.name)) }
        let names = (shown.isEmpty ? crew.filter { !b.closed.contains($0.name) } : shown).map(\.name)

        let here = Set(sessions.values)
        for c in children where !here.contains(c.session) && !b.closedTerminals.contains(c.session) {
            let pane = PaneID.next()
            b.terminals[pane] = c.agent
            sessions[pane] = c.session
            zoomed = nil
        }

        let was = focused, wasAgent = focusedAgent
        var agents = b.agents.filter { names.contains($0.value) }
        var free = panes.filter { agents[$0] == nil && b.terminals[$0] == nil }
        for name in names where !agents.values.contains(name) {
            agents[free.isEmpty ? PaneID.next() : free.removeFirst()] = name
        }
        // Terminals outlive the agent they were split off from.
        let left = Set(b.terminals.values).subtracting(names).sorted()
        let groups = (names + left).compactMap { name in
            Self.group(of: name, agents: agents, terminals: b.terminals, in: b.away[name] ?? root).map { (name: name, node: $0) }
        }
        // One agent with terminals: only these are laid out. Without any, the
        // agent's pane is zoomed and nobody moves.
        let alone = b.only.flatMap { only in b.terminals.values.contains(only) ? only : nil }
        var nodes = groups.filter { alone == nil || $0.name == alone }.map(\.node)
        // An empty tab keeps the one pane that says nobody is here.
        if nodes.isEmpty { nodes = [.leaf(free.first ?? PaneID.next())] }
        b.away = alone == nil ? [:] : Dictionary(uniqueKeysWithValues: groups.filter { $0.name != alone }.map { ($0.name, $0.node) })
        b.agents = agents
        if Set(nodes.flatMap(\.leaves)) != Set(panes) {
            var divider = 0.6
            if case let .split(true, .leaf, _, f) = root { divider = f }
            root = Self.arrange(nodes, divider: divider)
        }

        let pane = { (name: String?) in agents.first { $0.value == name }?.key }
        let staysOnTerminal = b.terminals[was] != nil && root.contains(was) && (b.only == nil || alone != nil)
        focused = staysOnTerminal ? was : pane(b.only) ?? pane(wasAgent) ?? root.leaves[0]
        let zoom = (alone == nil ? pane(b.only) : nil) ?? zoomed.flatMap { root.contains($0) ? $0 : nil }
        zoomed = panes.count > 1 ? zoom : nil
        board = b
    }

    /// An agent's pane and its terminals, as they stand in `tree`. What is
    /// missing there is added: the agent left of its terminals.
    private static func group(of name: String, agents: [PaneID: String], terminals: [PaneID: String], in tree: PaneNode) -> PaneNode? {
        let own = agents.first { $0.value == name }?.key
        let mine = terminals.filter { $0.value == name }.keys.sorted { $0.value < $1.value }
        var node = tree.keeping(Set(mine + [own].compactMap { $0 }))
        if let own, node?.contains(own) != true {
            node = node.map { .split(horizontal: true, first: .leaf(own), second: $0, fraction: 0.6) } ?? .leaf(own)
        }
        for id in mine where node?.contains(id) != true {
            guard let n = node else { node = .leaf(id); continue }
            node = n.count == 1 ? .split(horizontal: true, first: n, second: .leaf(id), fraction: 0.6) : n.splitting(n.leaves[n.count - 1], direction: .down, newID: id)
        }
        return node
    }

    /// The leader large on the left. Up to three helpers in a column beside it,
    /// more in two.
    static func arrange(_ nodes: [PaneNode], divider: Double) -> PaneNode {
        guard nodes.count > 1 else { return nodes[0] }
        let helpers = Array(nodes.dropFirst())
        let side: PaneNode
        if helpers.count <= 3 {
            side = stack(helpers)
        } else {
            let half = (helpers.count + 1) / 2
            side = .split(horizontal: true, first: stack(Array(helpers.prefix(half))), second: stack(Array(helpers.dropFirst(half))), fraction: 0.5)
        }
        return .split(horizontal: true, first: nodes[0], second: side, fraction: helpers.count > 3 ? min(divider, 0.5) : divider)
    }

    private static func stack(_ nodes: [PaneNode]) -> PaneNode {
        guard nodes.count > 1 else { return nodes[0] }
        return .split(horizontal: false, first: nodes[0], second: stack(Array(nodes.dropFirst())), fraction: 1 / Double(nodes.count))
    }
}
