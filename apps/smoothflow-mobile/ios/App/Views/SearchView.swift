import SwiftUI

/// One field for everything on the Mac: projects, agents, sessions and pearls.
/// Before anything is typed it lists every project and agent, the most recent first.
struct SearchView: View {
    let client: FlowClient
    @State private var typed = ""
    @State private var pearls: PearlFinder?
    @State private var found: [Pearl] = []
    @State private var problem: String?
    @FocusState private var isTyping: Bool

    private var words: [String] { PearlFinder.words(typed) }
    private var board: Board? { client.board.board }

    var body: some View {
        let hits = SearchHits.of(words, board: board, sessions: client.store.ordered, home: client.store.home)
        // A project that is listed above isn't listed again as a pearl.
        let listed = Set(hits.projects.map(\.card.id))
        let others = words.isEmpty ? [] : found.filter { !listed.contains($0.id) }
        VStack(spacing: 0) {
            field
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    section("Folders", hits.folders) { f in
                        row(.folder(root: f.root), id: "folder.\(f.name)", f.needsYou ? .ask : f.isWorking ? .on : .quiet, f.name, [f.lastActive()])
                    }
                    section("Projects", hits.projects) { p in
                        row(.project(root: p.root, id: p.card.id), id: "project.\(p.card.id)", FlowTheme.indicator(for: p), p.title,
                            [p.repo, p.card.isDone ? "finished" : p.card.tasksDone, p.crew.map(\.name).joined(separator: ", ")])
                    }
                    section("Agents", hits.agents) { a in
                        row(.agent(name: a.name), id: "agent.\(a.name)", FlowTheme.indicator(for: a), a.name, [a.harnessName, a.summary.isEmpty ? a.doing : a.summary])
                    }
                    section("Sessions", hits.sessions) { s in
                        row(.session(s.id), id: "session.\(s.id)", nil, s.displayName(home: client.store.home), [FlowClientRules.projectName(s), s.kind])
                    }
                    section("Pearls", others) { p in
                        row(route(p), id: "pearl.\(p.id)", nil, WorkName.of(p.title), [p.project, p.id, p.status.plainName.lowercased()])
                    }
                    if let note = note(isEmpty: hits.isEmpty && others.isEmpty) {
                        Text(note)
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.muted)
                            .padding(.top, FlowTheme.Space.lg)
                            .accessibilityIdentifier("search.note")
                    }
                }
                .padding(.horizontal, FlowTheme.Space.lg)
                .padding(.bottom, FlowTheme.Space.lg)
            }
            .scrollDismissesKeyboard(.immediately)
            .accessibilityIdentifier("search.list")
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        .navigationTitle("Search")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { if typed.isEmpty { isTyping = true } }
        .task { await load() }
        .task(id: Asked(words: words, isReady: pearls != nil)) {
            guard let pearls, !words.isEmpty else { return found = [] }
            let query = typed
            let next = await Task.detached { pearls.find(query) }.value
            if !Task.isCancelled { found = next }
        }
    }

    private struct Asked: Equatable { var words: [String]; var isReady: Bool }

    private var field: some View {
        HStack(spacing: FlowTheme.Space.sm) {
            Image(systemName: "magnifyingglass").foregroundStyle(FlowTheme.muted).accessibilityHidden(true)
            TextField("Projects, agents, sessions, pearls", text: $typed)
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.ink)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.search)
                .focused($isTyping)
                .accessibilityIdentifier("search.field")
            if !typed.isEmpty {
                Button { typed = ""; isTyping = true } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(FlowTheme.faint)
                        .frame(width: 32, height: FlowTheme.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear")
                .accessibilityIdentifier("search.clear")
            }
        }
        .padding(.horizontal, FlowTheme.Space.md)
        .frame(minHeight: 48)
        .background(FlowTheme.fieldGround, in: Capsule())
        .overlay(Capsule().strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.vertical, FlowTheme.Space.sm)
    }

    @ViewBuilder
    private func section<T: Identifiable, Row: View>(_ name: String, _ items: [T], @ViewBuilder row: @escaping (T) -> Row) -> some View {
        if !items.isEmpty {
            Text(name)
                .font(FlowTheme.TextStyle.label)
                .foregroundStyle(FlowTheme.muted)
                .padding(.top, FlowTheme.Space.lg)
                .padding(.bottom, FlowTheme.Space.xs)
                .accessibilityAddTraits(.isHeader)
            ForEach(items) { row($0) }
        }
    }

    private func row(_ route: HomeRoute, id: String, _ mark: FlowTheme.Indicator?, _ title: String, _ about: [String]) -> some View {
        NavigationLink(value: route) {
            VStack(spacing: 0) {
                HStack(spacing: FlowTheme.Space.md) {
                    if let mark { StateIndicator(kind: mark) }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title).font(FlowTheme.TextStyle.cardTitle).foregroundStyle(FlowTheme.ink).lineLimit(2)
                        Text(about.filter { !$0.isEmpty }.joined(separator: " · ")).font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted).lineLimit(1)
                    }
                    .multilineTextAlignment(.leading)
                    Spacer(minLength: 0)
                }
                .padding(.vertical, FlowTheme.Space.sm + 2)
                FlowHairline()
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("search.\(id)")
    }

    private func route(_ p: Pearl) -> HomeRoute {
        HomeRoute.of(pearl: p, root: pearls?.roots[p.project] ?? "", on: board)
    }

    private func note(isEmpty: Bool) -> String? {
        if words.isEmpty { return isEmpty ? "Type to search your Mac." : nil }
        if pearls == nil { return problem ?? "Reading your pearls…" }
        return isEmpty ? "Nothing matches “\(typed.trimmingCharacters(in: .whitespaces))”." : nil
    }

    private func load() async {
        while !Task.isCancelled, pearls == nil {
            switch await client.board.graph() {
            case let .success(data): pearls = await Task.detached { PearlFinder(data) }.value
            case let .failure(said):
                problem = said.text
                try? await Task.sleep(for: .seconds(5))
            }
        }
    }
}

/// What the board and the sessions have for a search.
struct SearchHits: Equatable {
    var folders: [Folder] = []
    var projects: [Project] = []
    var agents: [Agent] = []
    var sessions: [FlowSession] = []

    var isEmpty: Bool { folders.isEmpty && projects.isEmpty && agents.isEmpty && sessions.isEmpty }

    static func of(_ words: [String], board: Board?, sessions: [FlowSession], home: String) -> SearchHits {
        let has = { (texts: [String]) in PearlFinder.matches(words, in: texts.joined(separator: " ")) }
        return SearchHits(
            folders: words.isEmpty ? [] : (board?.folders() ?? []).filter { has([$0.name]) },
            projects: (board?.projects ?? []).filter { p in has([p.card.title, p.card.id, p.repo] + p.crew.map(\.name)) },
            agents: ((board?.agents ?? []) + (board?.closedAgents() ?? [])).filter { has([$0.name, $0.harnessName, $0.summary]) },
            sessions: words.isEmpty ? [] : sessions.filter { has([$0.displayName(home: home), $0.title, $0.pearlId ?? "", FlowClientRules.projectName($0), $0.kind]) }
        )
    }
}

extension HomeRoute {
    /// A pearl's own screen, or the one of the project or agent that has it.
    static func of(pearl: Pearl, root: String, on board: Board?) -> HomeRoute {
        switch board?.place(ofPearl: pearl.id) {
        case let .project(root, id): .project(root: root, id: id)
        case let .agent(name): .agent(name: name)
        case nil: .pearl(LoosePearl(root: root, id: pearl.id, title: pearl.title, isFinished: pearl.status == .closed))
        }
    }
}
