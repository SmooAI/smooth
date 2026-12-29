import SwiftUI

/// Navigation destinations pushed from Home.
enum HomeRoute: Hashable {
    case session(String)
    case folder(root: String)
    case project(root: String, id: String)
    case agent(name: String, terminal: Bool = false)
    case pearl(LoosePearl)
    case pearls
    case search
}

/// Home: what needs you first (each answerable in place), then projects, then sessions.
/// Quiet when nothing needs you. Starting something new is one tap away, not always open.
struct SessionsView: View {
    @Environment(FlowEnvironment.self) private var env
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let client: FlowClient
    let notifications: NotificationStatusStore
    @Binding var showConnect: Bool
    var onBigSmooth: (() -> Void)?
    var onStarted: (HomeRoute) -> Void = { _ in }
    @State private var starts = false
    @State private var watched: MacScreen?

    private var store: FlowStore { client.store }
    private var board: Board? { client.board.board }
    private var boardAsks: [Job] { board?.asks ?? [] }
    @State private var showsFolders = false
    @State private var showsEarlier = false
    @State private var showsEnded = false
    /// Agents that have a session row below.
    private var shownSessions: Set<String> {
        Set(store.ordered.filter { $0.bucket != .done }.compactMap(\.agentSessionId))
    }
    private var folders: [Folder] { board?.folders(shown: shownSessions) ?? [] }

    private var showProjects: Bool {
        store.filter == nil && (board != nil || client.board.problem != nil)
    }

    private var showBoardAsks: Bool {
        (store.filter == nil || store.filter == .needsYou) && !boardAsks.isEmpty
    }

    private var totalNeedsYou: Int {
        boardAsks.count + store.count(.needsYou) + (client.macAgents.now?.question == nil ? 0 : 1)
    }

    private var workingCount: Int {
        let sessionWorking = store.count(.working)
        let boardWorking = board?.agents.filter(\.isWorking).count ?? 0
        return max(sessionWorking, boardWorking)
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            FlowErrorBanner(store: store)
            chips
            ScrollView {
                // Not a LazyVStack: it guesses the height of rows out of view, and while
                // another screen opened over this one it could go on correcting the
                // guess for ever. The app hung, until iOS ended it.
                VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    if store.filter == nil || store.filter == .needsYou {
                        heroSummary
                        if let now = client.macAgents.now, store.connection == .connected, now.question != nil || store.filter == nil {
                            MacAgentRow(now: now) { watched = client.screen(atAgent: true) }
                        }
                    }
                    if store.filter == nil, notifications.shouldShowHomeBanner {
                        NotificationsOffLine(notifications: notifications)
                    }

                    // 1. Board questions that need you (answerable in place)
                    if showBoardAsks {
                        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                            ForEach(boardAsks) { job in
                                BoardAskCard(job: job, board: client.board)
                            }
                        }
                    }

                    // 2. Session approvals & limits that need you (grouped under heroSummary above)
                    if let needsSection = store.sections.first(where: { $0.kind == .needsYou }) {
                        ForEach(needsSection.sessions) { session in
                            sessionLink(session, project: projectLabel(session))
                        }
                    }

                    // 3. Projects (and lone agents)
                    if showProjects {
                        projectsSection
                    }

                    // 4. Remaining sessions grouped by repo, shells last
                    if store.visible.isEmpty && !showBoardAsks {
                        emptyState
                    } else {
                        let rest = store.sections.filter { $0.kind != .needsYou }
                        if !rest.isEmpty && showProjects {
                            HStack(spacing: FlowTheme.Space.xs) {
                                Text("Sessions")
                                    .font(FlowTheme.TextStyle.sectionTitle)
                                    .foregroundStyle(FlowTheme.ink)
                                Spacer()
                            }
                            .padding(.top, FlowTheme.Space.xs)
                            .accessibilityAddTraits(.isHeader)
                        }
                        // Flat ForEach keeps rows from recycling stale visuals across groups.
                        ForEach(flatten(rest)) { item in
                            switch item {
                            case let .header(section) where section.kind == .ended:
                                FoldLine(title: "Ended earlier", count: section.sessions.count, isOpen: $showsEnded)
                                    .accessibilityIdentifier("sessions.ended")
                            case let .header(section):
                                SectionHeader(section: section)
                            case let .row(session, project):
                                sessionLink(session, project: project)
                            }
                        }
                    }
                }
                .padding(.horizontal, FlowTheme.Space.lg)
                .padding(.top, FlowTheme.Space.xs)
                .padding(.bottom, FlowTheme.Space.lg)
            }
            .accessibilityIdentifier("sessions.list")
            FlowHairline()
            bottomDock
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        .toolbar(.hidden, for: .navigationBar)
        .fullScreenCover(item: $watched) { MacScreenView(screen: $0) }
        .sheet(isPresented: $starts) { StartSheet(client: client, onStarted: onStarted) }
        // From a notification. Only a connected phone knows which Mac's screen that is.
        .onChange(of: env.pendingMac && store.connection == .connected, initial: true) { _, goes in
            guard goes else { return }
            env.pendingMac = false
            starts = false
            if watched == nil { watched = client.screen(atAgent: true) }
        }
        .task(id: store.connection) {
            guard store.connection == .connected else { return }
            await client.board.follow()
        }
        .task(id: store.connection) {
            guard store.connection == .connected else { return }
            await client.macAgents.follow()
        }
    }

    // MARK: - Header & Hero

    private var header: some View {
        HStack(spacing: FlowTheme.Space.sm) {
            Text("SmoothFlow")
                .font(FlowTheme.TextStyle.pageTitle)
                .foregroundStyle(FlowTheme.ink)
            Spacer(minLength: FlowTheme.Space.sm)
            if store.connection == .connected {
                Button { watched = client.screen() } label: {
                    Image(systemName: "display")
                        .font(.body)
                        .foregroundStyle(FlowTheme.muted)
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("See your Mac's screen")
                .accessibilityIdentifier("home.screen")
            }
            Button { showConnect = true } label: {
                HStack(spacing: FlowTheme.Space.xs) {
                    StateIndicator(kind: connectionIndicator, size: 10)
                    Text(connectionLabel)
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                        .lineLimit(1)
                }
                .padding(.horizontal, FlowTheme.Space.sm + 2)
                .frame(minHeight: FlowTheme.touchTarget)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("sessions.connection")
        }
        .padding(.leading, FlowTheme.Space.lg)
        .padding(.trailing, FlowTheme.Space.sm)
        .padding(.top, FlowTheme.Space.xs)
        .padding(.bottom, FlowTheme.Space.xxs)
    }

    private var connectionIndicator: FlowTheme.Indicator {
        switch store.connection {
        case .connected: .on
        case .connecting: .quiet
        case .offline: .dead
        }
    }

    private var connectionLabel: String {
        let machine = store.daemon?.machineLabel ?? (env.settings.useMock ? "mock" : "—")
        switch store.connection {
        case .connected: return "\(machine) · connected"
        case .connecting: return "connecting…"
        case .offline: return "offline · tap to connect"
        }
    }

    @ViewBuilder
    private var heroSummary: some View {
        let hasPinnedNeedsYou = store.sections.contains(where: { $0.kind == .needsYou })
        if store.connection == .connected && (totalNeedsYou > 0 || store.filter == nil) {
            HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                if totalNeedsYou > 0 {
                    HStack(spacing: FlowTheme.Space.sm) {
                        StateIndicator(kind: .ask, size: 12)
                        Text(totalNeedsYou == 1 ? "One needs you" : "\(totalNeedsYou) need you")
                            .font(FlowTheme.TextStyle.heroTitle)
                            .foregroundStyle(FlowTheme.ink)
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier(hasPinnedNeedsYou ? "sessions.group.\(FlowListSection.needsYouName)" : "home.needsYou")
                } else {
                    Text(workingCount > 0 ? "Running smoothly" : "All quiet")
                        .font(FlowTheme.TextStyle.sectionTitle)
                        .foregroundStyle(FlowTheme.muted)
                }
                Spacer(minLength: FlowTheme.Space.sm)
                if workingCount > 0 && store.filter == nil {
                    HStack(spacing: FlowTheme.Space.xs) {
                        StateIndicator(kind: .on, size: 10)
                        Text("\(workingCount) working")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                    }
                    .padding(.horizontal, FlowTheme.Space.sm + 2)
                    .padding(.vertical, FlowTheme.Space.xxs + 1)
                    .background(FlowTheme.surfaceElevated, in: Capsule())
                    .overlay(Capsule().strokeBorder(FlowTheme.border, lineWidth: 1))
                }
            }
            .padding(.top, FlowTheme.Space.xxs)
            .padding(.bottom, FlowTheme.Space.xxs)
        }
    }

    // MARK: - Filter Chips

    private var chips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.sm) {
                ForEach(FlowBucket.allCases) { bucket in
                    let selected = store.filter == bucket
                    let count = bucket == .needsYou ? totalNeedsYou : store.count(bucket)
                    let hot = bucket == .needsYou && count > 0
                    Button {
                        withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) {
                            store.filter = selected ? nil : bucket
                        }
                    } label: {
                        HStack(spacing: FlowTheme.Space.xs) {
                            if hot {
                                StateIndicator(kind: .ask, size: 10)
                            }
                            Text("\(bucket.label) · \(count)")
                                .font(FlowTheme.TextStyle.label)
                                .lineLimit(1)
                        }
                        .padding(.horizontal, FlowTheme.Space.md)
                        .padding(.vertical, FlowTheme.Space.xs + 1)
                        .foregroundStyle(selected ? FlowTheme.ground : (hot ? FlowTheme.amber : FlowTheme.muted))
                        .background(selected ? FlowTheme.ink : (hot ? FlowTheme.amberWash : FlowTheme.surfaceElevated), in: Capsule())
                        .overlay(
                            Capsule().strokeBorder(
                                selected ? FlowTheme.ink : (hot ? FlowTheme.amberBorder : FlowTheme.border),
                                lineWidth: 1
                            )
                        )
                        .frame(minHeight: FlowTheme.touchTarget)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    // Wire spelling (`needs_you`), matching row identifiers and UI tests.
                    .accessibilityIdentifier("sessions.filter.\(bucket == .needsYou ? "needs_you" : bucket.rawValue)")
                }
            }
            .padding(.horizontal, FlowTheme.Space.lg)
        }
        .padding(.bottom, FlowTheme.Space.xxs)
    }

    // MARK: - Projects Section

    @ViewBuilder
    private var projectsSection: some View {
        let folders = folders
        let work = board?.work(shown: shownSessions) ?? []
        let earlier = board?.earlierAgents(shown: shownSessions) ?? []
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            HStack(spacing: FlowTheme.Space.xs) {
                Text("Projects")
                    .font(FlowTheme.TextStyle.sectionTitle)
                    .foregroundStyle(FlowTheme.ink)
                if !work.isEmpty {
                    Text("\(work.count)")
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(FlowTheme.surfaceElevated, in: Capsule())
                }
                Spacer()
                NavigationLink(value: HomeRoute.pearls) {
                    Label("Pearls", systemImage: "circle.hexagongrid")
                        .font(FlowTheme.TextStyle.caption.weight(.medium))
                        .foregroundStyle(FlowTheme.muted)
                        .padding(.horizontal, FlowTheme.Space.sm)
                        .frame(minHeight: FlowTheme.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home.pearls")
            }
            .padding(.top, FlowTheme.Space.xs)
            .accessibilityElement(children: .contain)
            .accessibilityAddTraits(.isHeader)

            if let problem = client.board.problem {
                FlowInlineError(message: problem)
            }

            if work.isEmpty && client.board.problem == nil {
                FlowSurfaceCard {
                    HStack(spacing: FlowTheme.Space.md) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("No projects yet")
                                .font(FlowTheme.TextStyle.cardTitle)
                                .foregroundStyle(FlowTheme.ink)
                            Text("Press Start and say what you want. An agent gets going.")
                                .font(FlowTheme.TextStyle.caption)
                                .foregroundStyle(FlowTheme.muted)
                        }
                        Spacer()
                    }
                }
            } else {
                ForEach(work) { item in
                    switch item {
                    case let .project(project):
                        NavigationLink(value: HomeRoute.project(root: project.root, id: project.card.id)) {
                            ProjectSummaryCard(project: project)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("home.project.\(project.card.id)")
                    case let .agent(agent, folder, helpers):
                        AgentSummaryRow(agent: agent, board: client.board, folder: folder, helpers: helpers)
                    case let .folder(folder):
                        folderLink(folder)
                    }
                }
            }
            if !earlier.isEmpty {
                FoldLine(title: "Closed earlier", count: earlier.count, isOpen: $showsEarlier)
                    .accessibilityIdentifier("home.earlier")
                if showsEarlier {
                    ForEach(earlier) { a in
                        AgentSummaryRow(agent: a, board: client.board, folder: board?.repos.first { $0.root == a.root }?.project)
                    }
                }
            }
            if !folders.isEmpty {
                FoldLine(title: "All folders", count: folders.count, isOpen: $showsFolders)
                    .accessibilityIdentifier("home.folders")
                if showsFolders { ForEach(folders) { folderLink($0) } }
            }
        }
    }

    private func folderLink(_ folder: Folder) -> some View {
        NavigationLink(value: HomeRoute.folder(root: folder.root)) { FolderCard(folder: folder) }
            .buttonStyle(.plain)
            .accessibilityIdentifier("home.folder.\(folder.name)")
    }

    // MARK: - Sessions Helpers

    private func sessionLink(_ session: FlowSession, project: String?) -> some View {
        NavigationLink(value: HomeRoute.session(session.id)) {
            SessionRow(session: session, client: client, project: project)
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("sessions.row.\(session.id).\(session.state.rawValue)")
    }

    private func flatten(_ sections: [FlowListSection]) -> [SessionListItem] {
        sections.flatMap { section in
            [SessionListItem.header(section)] + (section.kind == .ended && !showsEnded ? [] : section.sessions.map { .row($0, project: nil) })
        }
    }

    private func projectLabel(_ session: FlowSession) -> String {
        session.kind == "shell" ? "shell" : FlowClientRules.projectName(session)
    }

    // MARK: - Empty State

    private var emptyState: some View {
        let empty = EmptyBoard.of(
            connection: store.connection,
            filter: store.filter,
            hasSessions: !store.sessions.isEmpty,
            useMock: env.settings.useMock,
            tailnet: env.settings.tailnetMac != nil
        )
        return FlowSurfaceCard {
            VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                Text(empty.title)
                    .font(FlowTheme.TextStyle.sectionTitle)
                    .foregroundStyle(FlowTheme.ink)
                    .accessibilityIdentifier("sessions.empty")
                Text(empty.hint)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                if case let .offline(reason) = store.connection {
                    Text(reason)
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.faint)
                        .padding(.top, 2)
                }
                if empty.showAll {
                    Button("Show all") { store.filter = nil }
                        .buttonStyle(FlowSecondaryButtonStyle())
                        .padding(.top, FlowTheme.Space.sm)
                        .accessibilityIdentifier("sessions.empty.showAll")
                } else if isOffline {
                    Button("Connect to your Mac") { showConnect = true }
                        .buttonStyle(FlowPrimaryButtonStyle())
                        .padding(.top, FlowTheme.Space.sm)
                }
            }
        }
        .padding(.top, FlowTheme.Space.md)
    }

    private var isOffline: Bool {
        if case .offline = store.connection { return true }
        return false
    }

    // MARK: - Bottom Floating Dock

    private var bottomDock: some View {
        HStack(spacing: FlowTheme.Space.md) {
            Button { starts = true } label: {
                Label("Start", systemImage: "plus")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.white)
                    .padding(.horizontal, FlowTheme.Space.lg)
                    .frame(minHeight: 48)
                    .background(FlowTheme.coral, in: Capsule())
                    .shadow(color: Color.black.opacity(0.14), radius: 6, y: 2)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Start something new")
            .accessibilityIdentifier("home.start")

            NavigationLink(value: HomeRoute.search) {
                Label("Search", systemImage: "magnifyingglass")
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .padding(.horizontal, FlowTheme.Space.lg)
                    .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
                    .background(FlowTheme.surface, in: Capsule())
                    .overlay(Capsule().strokeBorder(FlowTheme.border, lineWidth: 1))
                    .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("home.search")

            if let onBigSmooth {
                BigSmoothDot(action: onBigSmooth)
            }
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.top, FlowTheme.Space.sm + 2)
        .padding(.bottom, FlowTheme.Space.sm)
        .background(FlowTheme.ground)
    }
}

// MARK: - Board Ask Card (Answerable in Place)

/// An agent's question on Home (or inside a Project/Agent view), answerable in place.
struct BoardAskCard: View {
    let job: Job
    let board: BoardStore
    var showOpenAgent = true
    @State private var sending = false
    @State private var refusal: String?

    private var draftKey: String { "ask:\(job.who.name)" }

    private var draft: Binding<String> {
        Binding(
            get: { board.drafts[draftKey] ?? "" },
            set: { board.drafts[draftKey] = $0 }
        )
    }

    private var trimmedDraft: String {
        (board.drafts[draftKey] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var headline: String {
        if let project = job.project {
            return "\(WorkName.of(project.title)) · \(job.who.name) asks"
        }
        return "\(job.who.name) asks"
    }

    var body: some View {
        FlowSurfaceCard(tone: .attention) {
            VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                HStack(spacing: FlowTheme.Space.sm) {
                    StateIndicator(kind: .ask)
                    Text(headline)
                        .font(FlowTheme.TextStyle.label)
                        .foregroundStyle(FlowTheme.amber)
                    Spacer()
                    if !job.who.ago.isEmpty {
                        Text(job.who.ago)
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                    }
                }

                Text(job.who.question ?? "Waiting for your answer")
                    .font(FlowTheme.TextStyle.cardTitle)
                    .foregroundStyle(FlowTheme.ink)
                    .fixedSize(horizontal: false, vertical: true)

                TextField("Your answer", text: draft, axis: .vertical)
                    .lineLimit(1 ... 4)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(.horizontal, FlowTheme.Space.md)
                    .padding(.vertical, FlowTheme.Space.sm + 2)
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                    .submitLabel(.send)
                    .onSubmit(sendAnswer)
                    .accessibilityIdentifier("board.ask.field.\(job.who.name)")

                if let refusal {
                    FlowInlineError(message: refusal) { self.refusal = nil }
                }

                HStack(spacing: FlowTheme.Space.sm) {
                    Button(sending ? "Sending…" : "Answer", action: sendAnswer)
                        .buttonStyle(FlowPrimaryButtonStyle())
                        .disabled(trimmedDraft.isEmpty || sending)
                        .accessibilityIdentifier("board.ask.send.\(job.who.name)")

                    if showOpenAgent {
                        NavigationLink(value: HomeRoute.agent(name: job.who.name)) {
                            Text("Open \(job.who.name)")
                        }
                        .buttonStyle(FlowSecondaryButtonStyle())
                        .accessibilityIdentifier("board.ask.open.\(job.who.name)")
                    }
                    Spacer(minLength: 0)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("board.ask.\(job.who.name)")
    }

    private func sendAnswer() {
        let text = trimmedDraft
        guard !text.isEmpty, !sending else { return }
        sending = true
        refusal = nil
        FlowHaptics.answer()
        Task {
            let result = await board.send(text, to: job.who)
            sending = false
            switch result {
            case .success:
                board.drafts[draftKey] = ""
            case let .failure(err):
                refusal = err.text
            }
        }
    }
}

// MARK: - Folder, Project & Agent Summary Cards

/// A folder: its name, when it was last worked in, and what is going on.
struct FolderCard: View {
    let folder: Folder

    var body: some View {
        FlowSurfaceCard(tone: folder.needsYou ? .attention : .standard, padding: FlowTheme.Space.md) {
            HStack(spacing: FlowTheme.Space.sm) {
                StateIndicator(kind: folder.needsYou ? .ask : folder.isWorking ? .on : .quiet)
                VStack(alignment: .leading, spacing: 2) {
                    Text(folder.name)
                        .font(FlowTheme.TextStyle.cardTitle)
                        .foregroundStyle(FlowTheme.ink)
                        .lineLimit(1)
                    if let doing = folder.doing() {
                        Text(doing)
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: FlowTheme.Space.xs)
                Text(folder.lastActive())
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.faint)
                Image(systemName: "chevron.right")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(FlowTheme.faint)
                    .accessibilityHidden(true)
            }
        }
    }
}

/// A line that folds away what is seldom needed.
struct FoldLine: View {
    let title: String
    let count: Int
    @Binding var isOpen: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Button {
            withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { isOpen.toggle() }
        } label: {
            HStack(spacing: FlowTheme.Space.xs) {
                Image(systemName: isOpen ? "chevron.down" : "chevron.right")
                    .font(.caption2.weight(.semibold))
                    .frame(width: 12)
                    .accessibilityHidden(true)
                Text(title).font(FlowTheme.TextStyle.caption.weight(.medium))
                Text("\(count)").font(FlowTheme.TextStyle.caption)
                Spacer()
            }
            .foregroundStyle(FlowTheme.muted)
            .frame(minHeight: FlowTheme.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityValue(isOpen ? "open" : "closed")
    }
}

struct ProjectSummaryCard: View {
    let project: Project

    private var progress: Double {
        guard project.card.total > 0 else { return 0 }
        return min(max(Double(project.card.done) / Double(project.card.total), 0), 1)
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            HStack(spacing: FlowTheme.Space.sm) {
                StateIndicator(kind: FlowTheme.indicator(for: project))
                Text(project.title)
                    .font(FlowTheme.TextStyle.cardTitle)
                    .foregroundStyle(FlowTheme.ink)
                    .lineLimit(1)
                Spacer(minLength: FlowTheme.Space.xs)
                FolderTag(name: project.repo)
            }

            if project.card.total > 0 {
                VStack(alignment: .leading, spacing: 5) {
                    Text(project.card.tasksDone)
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                    GeometryReader { geo in
                        ZStack(alignment: .leading) {
                            Capsule().fill(FlowTheme.surfaceElevated)
                            Capsule()
                                .fill(project.needsYou ? FlowTheme.amber : FlowTheme.online)
                                .frame(width: max(progress > 0 ? 6 : 0, geo.size.width * progress))
                        }
                    }
                    .frame(height: 4)
                    .accessibilityHidden(true)
                }
            }

            Text(crewLine)
                .font(FlowTheme.TextStyle.caption)
                .foregroundStyle(FlowTheme.muted)
                .lineLimit(2)
        }
        .padding(FlowTheme.Space.md + 2)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(FlowTheme.surface, in: shape)
        .overlay(shape.strokeBorder(project.needsYou ? FlowTheme.amberBorder : FlowTheme.border, lineWidth: 1))
    }

    private var crewLine: String {
        guard !project.crew.isEmpty else { return "Nobody on this yet" }
        return project.crew.map { "\($0.name) on \($0.runsOn)" }.joined(separator: " · ")
    }
}

/// Where something is worked on.
struct FolderTag: View {
    let name: String

    var body: some View {
        Text(name)
            .font(FlowTheme.TextStyle.caption)
            .foregroundStyle(FlowTheme.muted)
            .lineLimit(1)
            .padding(.horizontal, FlowTheme.Space.sm)
            .padding(.vertical, 3)
            .background(FlowTheme.surfaceElevated, in: Capsule())
    }
}

/// An agent in a list: a tap opens it, and beside that is the one thing to do
/// with it, its terminal while it runs and Resume once it has closed.
struct AgentSummaryRow: View {
    let agent: Agent
    let board: BoardStore
    var folder: String?
    /// The agents it started.
    var helpers: [Agent] = []
    @State private var refusal: String?

    var body: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
            FlowSurfaceCard(tone: ([agent] + helpers).contains(where: \.needsYou) ? .attention : .standard, padding: FlowTheme.Space.md) {
                VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                    main
                    ForEach(helpers) { helper($0) }
                }
            }
            if let refusal { FlowInlineError(message: refusal) { self.refusal = nil } }
        }
    }

    private var main: some View {
        HStack(spacing: FlowTheme.Space.sm) {
            // Not one link around all of it: a button inside a link is the link's.
            NavigationLink(value: HomeRoute.agent(name: agent.name)) { words }
                .buttonStyle(.plain)
                .accessibilityIdentifier("home.agent.\(agent.name)")
            if agent.isLive { terminal } else { ResumeButton(agent: agent, board: board, refusal: $refusal) }
        }
    }

    /// Its page has the terminal and Resume, so the line is only a way there.
    private func helper(_ a: Agent) -> some View {
        NavigationLink(value: HomeRoute.agent(name: a.name)) {
            HStack(spacing: FlowTheme.Space.sm) {
                StateIndicator(kind: FlowTheme.indicator(for: a))
                VStack(alignment: .leading, spacing: 2) {
                    Text(a.name)
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(a.isLive ? FlowTheme.ink : FlowTheme.muted)
                    Text(a.runsOn)
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                }
                .lineLimit(1)
                Spacer(minLength: FlowTheme.Space.xs)
                Text(a.needsYou ? "asks you" : a.isLive ? a.ago : "closed")
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(a.needsYou ? FlowTheme.amber : FlowTheme.muted)
                Image(systemName: "chevron.right")
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.faint)
                    .accessibilityHidden(true)
            }
            .padding(.leading, FlowTheme.Space.lg)
            .frame(minHeight: FlowTheme.touchTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityHint("Started by \(agent.name)")
        .accessibilityIdentifier("home.agent.\(a.name)")
    }

    private var words: some View {
        HStack(spacing: FlowTheme.Space.sm) {
            StateIndicator(kind: FlowTheme.indicator(for: agent))
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: FlowTheme.Space.xs) {
                    Text(agent.name)
                        .font(FlowTheme.TextStyle.cardTitle)
                        .foregroundStyle(agent.isLive ? FlowTheme.ink : FlowTheme.muted)
                        .lineLimit(1)
                    if let folder { FolderTag(name: folder) }
                }
                Text(line)
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(agent.needsYou ? FlowTheme.amber : FlowTheme.muted)
                    .lineLimit(1)
                Text(agent.runsOn)
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.muted)
                    .lineLimit(1)
                    .accessibilityIdentifier("home.runsOn.\(agent.name)")
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: FlowTheme.touchTarget)
        .contentShape(Rectangle())
    }

    private var line: String {
        let doing = agent.doing.prefix(1).uppercased() + agent.doing.dropFirst()
        if agent.summary.isEmpty { return doing }
        return agent.isLive ? agent.summary : "\(doing) · \(agent.summary)"
    }

    private var terminal: some View {
        NavigationLink(value: HomeRoute.agent(name: agent.name, terminal: true)) {
            Image(systemName: "terminal")
                .font(.subheadline.weight(.medium))
                .foregroundStyle(FlowTheme.ink)
                .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Terminal of \(agent.name)")
        .accessibilityIdentifier("home.terminal.\(agent.name)")
    }
}

/// Opens a closed agent again, where it left off.
struct ResumeButton: View {
    let agent: Agent
    let board: BoardStore
    @Binding var refusal: String?
    var fullWidth = false
    var done: () -> Void = {}

    var body: some View {
        let isBusy = board.resuming.contains(agent.name)
        Button(isBusy ? "Opening…" : "Resume") {
            refusal = nil
            Task {
                switch await board.resume(agent) {
                case .success: done()
                case let .failure(said): refusal = said.text
                }
            }
        }
        .disabled(isBusy)
        .modifier(ResumeLook(isMain: fullWidth))
        .accessibilityLabel("Resume \(agent.name)")
        .accessibilityIdentifier("resume.\(agent.name)")
    }
}

/// Coral on the agent's own page. In a list, one per row would be too many.
private struct ResumeLook: ViewModifier {
    let isMain: Bool

    func body(content: Content) -> some View {
        if isMain { content.buttonStyle(FlowPrimaryButtonStyle(fullWidth: true)) } else { content.buttonStyle(FlowSecondaryButtonStyle()) }
    }
}

// MARK: - Session List Primitives

enum SessionListItem: Identifiable {
    case header(FlowListSection)
    case row(FlowSession, project: String?)

    var id: String {
        switch self {
        case let .header(section): "header:\(section.id)"
        case let .row(session, _): "row:\(session.id)"
        }
    }
}

struct SectionHeader: View {
    let section: FlowListSection

    var body: some View {
        let pinned = section.kind == .needsYou
        HStack(spacing: FlowTheme.Space.xs) {
            Text(pinned ? "Needs you" : section.kind == .shells ? "Terminals" : section.name)
                .font(FlowTheme.TextStyle.sectionHeader)
                .foregroundStyle(pinned ? FlowTheme.amber : FlowTheme.muted)
                .textCase(.uppercase)
                .lineLimit(1)
            Text("\(section.sessions.count)")
                .font(FlowTheme.TextStyle.caption)
                .foregroundStyle(pinned ? FlowTheme.amber : FlowTheme.faint)
            if !pinned, section.needsYou > 0 {
                Text("· \(section.needsYou) need\(section.needsYou == 1 ? "s" : "") you")
                    .font(FlowTheme.TextStyle.caption.weight(.semibold))
                    .foregroundStyle(FlowTheme.amber)
            }
            Spacer()
        }
        .padding(.horizontal, 2)
        .padding(.top, FlowTheme.Space.xs)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier("sessions.group.\(section.name)")
    }
}

/// One session row: leads with the work's name, id quietly secondary, shape + colour state.
struct SessionRow: View {
    let session: FlowSession
    let client: FlowClient
    var project: String?

    var body: some View {
        FlowSurfaceCard(tone: isNeedsYou ? .attention : .standard) {
            VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                HStack(alignment: .center, spacing: FlowTheme.Space.sm) {
                    StateDot(state: session.state, attention: session.attention)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(primaryName)
                            .font(FlowTheme.TextStyle.cardTitle)
                            .foregroundStyle(FlowTheme.ink)
                            .lineLimit(1)
                        if let meta = metaLine {
                            Text(meta)
                                .font(FlowTheme.TextStyle.caption)
                                .foregroundStyle(FlowTheme.faint)
                                .lineLimit(1)
                        }
                    }
                    Spacer(minLength: FlowTheme.Space.xs)
                    if session.unread && !isNeedsYou {
                        Circle()
                            .fill(FlowTheme.ink)
                            .frame(width: 6, height: 6)
                            .accessibilityLabel("Unread")
                    }
                }

                if isPermission {
                    ApprovalCard(session: session, client: client, compact: true)
                } else {
                    Text(subtitle)
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(isNeedsYou ? FlowTheme.amber : FlowTheme.muted)
                        .lineLimit(2)
                }
            }
        }
    }

    private var isPermission: Bool { session.state == .needsYou && session.attention?.isPermission == true }
    private var isNeedsYou: Bool { session.bucket == .needsYou || session.attention?.reason == "held" }
    private var primaryName: String { session.displayName(home: client.store.home) }

    private var metaLine: String? {
        var parts: [String] = []
        if let ref = session.referenceTag(home: client.store.home) { parts.append(ref) }
        if let project, !project.isEmpty { parts.append(project) }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    private var subtitle: String {
        if let att = session.attention, !(session.kind == "shell" && session.state == .dead) {
            switch att.reason {
            case "usage_limit": return "usage limit · resumes at \(att.resumeAt?.clockLabel ?? "?")"
            case "question": return "question · \(att.detail ?? "needs an answer")"
            case "crashed": return "crashed · \(att.detail ?? "tap to resume")"
            case "held": return "held · \(att.detail ?? "another process owns this session")"
            default: return att.detail ?? att.reason
            }
        }
        switch session.state {
        case .done: return session.detail ?? "done · tap to review"
        case .dead where session.kind == "shell": return "closed"
        case .dead: return "exited \(session.exitCode.map(String.init) ?? "") · tap to resume"
        case .idle: return session.detail ?? "idle · \(age)"
        case .starting: return "starting…"
        default: return session.detail.map { "\($0) · \(age)" } ?? "working · \(age)"
        }
    }

    private var age: String {
        guard let at = session.updatedAt else { return "" }
        let m = Int(Date().timeIntervalSince(at) / 60)
        return m < 1 ? "now" : (m < 60 ? "\(m)m" : "\(m / 60)h")
    }
}
