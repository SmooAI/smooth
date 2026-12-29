import SwiftUI

/// One project: who is on it, chat with Markdown, tasks, docs, changes, any
/// pending question card, and a composer (or start-an-agent bar if nobody is on it).
struct ProjectView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let board: BoardStore
    let root: String
    let projectId: String
    /// Set for a pearl opened from the 3D view, which the board may not list.
    var loose: LoosePearl?
    var onBigSmooth: (() -> Void)?

    @State private var tab: Tab = .chat
    @State private var selectedTargetName: String?
    @State private var selectedHarness: String?
    @State private var sending = false
    @State private var refusal: String?
    @State private var showRename = false
    @State private var renameText = ""
    @State private var selectedDocName: String?
    @State private var showNavTitle = false

    enum Tab: String, CaseIterable, Identifiable {
        case chat = "Chat"
        case tasks = "Tasks"
        case docs = "Docs"
        case changes = "Changes"
        var id: String { rawValue }
    }

    private var key: BoardStore.Key { BoardStore.Key(root: root, id: projectId) }
    private var project: Project? { board.board?.projects.first(where: { $0.root == root && $0.card.id == projectId }) }
    private var story: Story? { board.stories[key] }
    private var crew: [Agent] { project?.crew ?? [] }
    private var askingJobs: [Job] {
        guard let b = board.board else { return [] }
        return crew.filter(\.needsYou).map { b.job(of: $0) }
    }

    private var availableTabs: [Tab] {
        // A tab with nothing in it is only a way to be disappointed.
        var tabs: [Tab] = [.chat]
        if (story?.tasks.count ?? project?.card.total ?? 0) > 0 { tabs.append(.tasks) }
        if story?.docs.isEmpty == false { tabs.append(.docs) }
        if let changes = story?.changes, !changes.isEmpty { tabs.append(.changes) }
        return tabs
    }

    private var draftKey: String { "project:\(projectId)" }
    private var draft: Binding<String> {
        Binding(
            get: { board.drafts[draftKey] ?? "" },
            set: { board.drafts[draftKey] = $0 }
        )
    }

    private var activeTarget: Agent? {
        if let name = selectedTargetName, let match = crew.first(where: { $0.name == name }) { return match }
        return crew.first(where: \.needsYou) ?? crew.first
    }

    private var activeHarness: String? {
        if let selectedHarness, board.board?.harnesses.contains(selectedHarness) == true { return selectedHarness }
        return board.board?.harnesses.first
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        headerBlock
                        if !crew.isEmpty { crewStrip }
                        if let refusal {
                            FlowInlineError(message: refusal) { self.refusal = nil }
                                .padding(.horizontal, FlowTheme.Space.lg)
                                .padding(.bottom, FlowTheme.Space.sm)
                        }
                        if availableTabs.count > 1 { tabBar }
                        FlowHairline()
                        tabContent
                            .padding(FlowTheme.Space.lg)
                        Color.clear.frame(height: 1).id("bottom")
                    }
                }
                .onScrollGeometryChange(for: Bool.self) { geo in
                    geo.contentOffset.y + geo.contentInsets.top > 40
                } action: { _, scrolledPast in
                    if showNavTitle != scrolledPast {
                        showNavTitle = scrolledPast
                    }
                }
                .onChange(of: story?.lines.count ?? 0) { _, _ in
                    guard tab == .chat else { return }
                    withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { proxy.scrollTo("bottom") }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            // Nothing starts on what is finished.
            if project != nil || loose?.isFinished != true {
                FlowHairline()
                composer
            }
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        .onChange(of: availableTabs) { _, left in
            if !left.contains(tab) { tab = .chat }
        }
        .navigationTitle(showNavTitle ? (title) : "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if let project {
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Button("Rename project") {
                            renameText = project.title
                            showRename = true
                        }
                    } label: {
                        Image(systemName: "ellipsis.circle")
                            .foregroundStyle(FlowTheme.muted)
                            .frame(minWidth: FlowTheme.touchTarget, minHeight: FlowTheme.touchTarget)
                    }
                    .accessibilityLabel("Project options")
                }
            }
            if let onBigSmooth {
                ToolbarItem(placement: .topBarTrailing) {
                    BigSmoothCompactDot(action: onBigSmooth)
                }
            }
        }
        .alert("Rename project", isPresented: $showRename) {
            TextField("Project name", text: $renameText)
            Button("Save") { performRename() }
            Button("Cancel", role: .cancel) {}
        }
        .task(id: key) {
            await board.follow(key)
        }
    }

    // MARK: - Header & Crew

    private var headerBlock: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.xxs) {
            HStack(spacing: FlowTheme.Space.sm) {
                if let project {
                    StateIndicator(kind: FlowTheme.indicator(for: project))
                }
                Text(title)
                    .font(FlowTheme.TextStyle.heroTitle)
                    .foregroundStyle(FlowTheme.ink)
                    .lineLimit(2)
                Spacer(minLength: 0)
            }

            if let meta = metaSummary {
                Text(meta)
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.muted)
                    .lineLimit(2)
            }
            if let project {
                NavigationLink(value: HomeRoute.folder(root: root)) {
                    Label(project.repo, systemImage: "folder")
                        .font(FlowTheme.TextStyle.label)
                        .foregroundStyle(FlowTheme.ink)
                        .frame(minHeight: FlowTheme.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Open the folder \(project.repo)")
                .accessibilityIdentifier("project.folder")
            }
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.top, FlowTheme.Space.xs)
        .padding(.bottom, FlowTheme.Space.sm)
    }

    private var title: String { project?.title ?? loose.map { WorkName.of($0.title) } ?? projectId }

    private var metaSummary: String? {
        guard let project else { return loose.map { "\($0.id) · \($0.isFinished ? "finished" : "nobody is on it")" } }
        var parts = [project.card.references, project.card.tasksDone]
        if let lead = project.lead { parts.append("led by \(lead)") }
        return parts.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private var crewStrip: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.sm) {
                ForEach(crew) { agent in
                    NavigationLink(value: HomeRoute.agent(name: agent.name)) {
                        HStack(spacing: FlowTheme.Space.xs) {
                            StateIndicator(kind: FlowTheme.indicator(for: agent), size: 11)
                            Text(agent.name)
                                .font(FlowTheme.TextStyle.label)
                                .foregroundStyle(FlowTheme.ink)
                            Text(crewRole(agent))
                                .font(FlowTheme.TextStyle.caption)
                                .foregroundStyle(agent.needsYou ? FlowTheme.amber : FlowTheme.muted)
                        }
                        .padding(.horizontal, FlowTheme.Space.md)
                        .frame(minHeight: FlowTheme.touchTarget)
                        .background(agent.needsYou ? FlowTheme.amberWash : FlowTheme.surface, in: Capsule())
                        .overlay(Capsule().strokeBorder(agent.needsYou ? FlowTheme.amberBorder : FlowTheme.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("project.crew.\(agent.name)")
                }
            }
            .padding(.horizontal, FlowTheme.Space.lg)
        }
        .padding(.bottom, FlowTheme.Space.sm)
    }

    private func crewRole(_ agent: Agent) -> String {
        if agent.needsYou { return "asks you" }
        if agent.name == project?.lead { return "leads" }
        return agent.modelName ?? agent.harnessName
    }

    // MARK: - Tabs

    private var tabBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.xs) {
                ForEach(availableTabs) { item in
                    let selected = tab == item
                    Button {
                        withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { tab = item }
                    } label: {
                        Text(tabTitle(item))
                            .font(FlowTheme.TextStyle.label)
                            .foregroundStyle(selected ? FlowTheme.ink : FlowTheme.muted)
                            .padding(.horizontal, FlowTheme.Space.md)
                            .frame(minHeight: FlowTheme.touchTarget)
                            .background(selected ? FlowTheme.surfaceElevated : .clear, in: Capsule())
                            .overlay(Capsule().strokeBorder(selected ? FlowTheme.borderStrong : .clear, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    .accessibilityIdentifier("project.tab.\(item.rawValue.lowercased())")
                }
            }
            .padding(.horizontal, FlowTheme.Space.lg)
            .padding(.bottom, FlowTheme.Space.sm)
        }
    }

    private func tabTitle(_ item: Tab) -> String {
        switch item {
        case .chat: return "Messages"
        case .tasks:
            let count = story?.tasks.count ?? project?.card.total ?? 0
            return count > 0 ? "Tasks · \(count)" : "Tasks"
        case .docs:
            let count = story?.docs.count ?? 0
            return count > 0 ? "Docs · \(count)" : "Docs"
        case .changes:
            let count = story?.changes.reduce(0) { $0 + $1.files.count } ?? 0
            return count > 0 ? "Changes · \(count)" : "Changes"
        }
    }

    // MARK: - Tab Content

    @ViewBuilder
    private var tabContent: some View {
        switch tab {
        case .chat:
            chatTab
        case .tasks:
            tasksTab
        case .docs:
            docsTab
        case .changes:
            changesTab
        }
    }

    private var chatTab: some View {
        LazyVStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            if let about = story?.about, !about.isEmpty {
                FlowSurfaceCard(tone: .recessed, padding: FlowTheme.Space.md) {
                    MarkdownBlockView(source: about, font: FlowTheme.TextStyle.callout)
                }
            }

            if let story {
                if story.lines.isEmpty && askingJobs.isEmpty {
                    Text("No messages yet.")
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.muted)
                        .padding(.top, FlowTheme.Space.lg)
                } else {
                    ForEach(story.lines) { line in
                        StoryLineRow(line: line)
                    }
                }
            } else {
                HStack(spacing: FlowTheme.Space.sm) {
                    AuroraSpinner()
                    Text("Reading…")
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.muted)
                }
                .padding(.top, FlowTheme.Space.lg)
            }

            ForEach(askingJobs) { job in
                BoardAskCard(job: job, board: board, showOpenAgent: true)
            }
        }
    }

    private var tasksTab: some View {
        LazyVStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            if let tasks = story?.tasks {
                if !tasks.isEmpty {
                    ForEach(tasks) { task in
                        FlowSurfaceCard(padding: FlowTheme.Space.md) {
                            HStack(alignment: .top, spacing: FlowTheme.Space.md) {
                                Image(systemName: task.isDone ? "checkmark.circle.fill" : "circle")
                                    .font(.body)
                                    .foregroundStyle(task.isDone ? FlowTheme.online : FlowTheme.faint)
                                    .accessibilityHidden(true)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(WorkName.of(task.title))
                                        .font(FlowTheme.TextStyle.cardTitle)
                                        .foregroundStyle(task.isDone ? FlowTheme.muted : FlowTheme.ink)
                                        .strikethrough(task.isDone)
                                    Text(task.id)
                                        .font(FlowTheme.mono)
                                        .foregroundStyle(FlowTheme.faint)
                                }
                                Spacer(minLength: 0)
                            }
                        }
                        .accessibilityElement(children: .combine)
                        .accessibilityValue(task.isDone ? "done" : "open")
                    }
                }
            } else {
                HStack(spacing: FlowTheme.Space.sm) {
                    AuroraSpinner()
                    Text("Reading…").font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted)
                }
                .padding(.top, FlowTheme.Space.lg)
            }
        }
    }

    private var docsTab: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            if let docs = story?.docs {
                if !docs.isEmpty {
                    if docs.count > 1 {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: FlowTheme.Space.sm) {
                                ForEach(docs) { doc in
                                    let active = (selectedDocName ?? docs.first?.name) == doc.name
                                    Button { selectedDocName = doc.name } label: {
                                        Text(doc.name)
                                            .font(FlowTheme.TextStyle.label)
                                            .padding(.horizontal, FlowTheme.Space.md)
                                            .frame(minHeight: FlowTheme.touchTarget)
                                            .foregroundStyle(active ? FlowTheme.ground : FlowTheme.ink)
                                            .background(active ? FlowTheme.ink : FlowTheme.surfaceElevated, in: Capsule())
                                    }
                                    .buttonStyle(.plain)
                                }
                            }
                        }
                    }
                    if let doc = docs.first(where: { $0.name == (selectedDocName ?? docs.first?.name) }) ?? docs.first {
                        FlowSurfaceCard {
                            VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                                HStack {
                                    Text(doc.name)
                                        .font(FlowTheme.TextStyle.sectionTitle)
                                        .foregroundStyle(FlowTheme.ink)
                                    Spacer()
                                    if !doc.by.isEmpty {
                                        Text("by \(doc.by)")
                                            .font(FlowTheme.TextStyle.caption)
                                            .foregroundStyle(FlowTheme.muted)
                                    }
                                }
                                FlowHairline()
                                MarkdownBlockView(source: doc.content, font: FlowTheme.TextStyle.callout)
                            }
                        }
                    }
                }
            } else {
                HStack(spacing: FlowTheme.Space.sm) {
                    AuroraSpinner()
                    Text("Reading…").font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted)
                }
                .padding(.top, FlowTheme.Space.lg)
            }
        }
    }

    private var changesTab: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            ForEach(story?.changes ?? []) { change in
                FlowSurfaceCard {
                    VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                        Text(change.branch)
                            .font(FlowTheme.mono.weight(.semibold))
                            .foregroundStyle(FlowTheme.ink)
                        FlowHairline()
                        ForEach(change.files, id: \.path) { file in
                            HStack(spacing: FlowTheme.Space.sm) {
                                Text(file.path)
                                    .font(FlowTheme.mono)
                                    .foregroundStyle(FlowTheme.ink)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                Spacer()
                                Text("+\(file.added)")
                                    .font(FlowTheme.mono)
                                    .foregroundStyle(FlowTheme.added)
                                Text("−\(file.removed)")
                                    .font(FlowTheme.mono)
                                    .foregroundStyle(FlowTheme.danger)
                            }
                        }
                    }
                }
            }
        }
    }

    // MARK: - Composer

    private var composer: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            if crew.count > 1 {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: FlowTheme.Space.xs) {
                        Text("To")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                        ForEach(crew) { agent in
                            let selected = agent.name == activeTarget?.name
                            Button { selectedTargetName = agent.name } label: {
                                Text(agent.name)
                                    .font(FlowTheme.TextStyle.caption.weight(selected ? .semibold : .regular))
                                    .padding(.horizontal, FlowTheme.Space.md)
                                    .padding(.vertical, 6)
                                    .foregroundStyle(selected ? FlowTheme.ground : FlowTheme.ink)
                                    .background(selected ? FlowTheme.ink : FlowTheme.surfaceElevated, in: Capsule())
                                    .frame(minHeight: FlowTheme.touchTarget)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            } else if crew.isEmpty, let harnesses = board.board?.harnesses, !harnesses.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: FlowTheme.Space.xs) {
                        Text("Start on")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                        ForEach(harnesses, id: \.self) { h in
                            let selected = h == activeHarness
                            Button { selectedHarness = h } label: {
                                Text(harnessTitle(h))
                                    .font(FlowTheme.TextStyle.caption.weight(selected ? .semibold : .regular))
                                    .padding(.horizontal, FlowTheme.Space.sm + 2)
                                    .padding(.vertical, 5)
                                    .foregroundStyle(selected ? FlowTheme.ground : FlowTheme.ink)
                                    .background(selected ? FlowTheme.ink : FlowTheme.surfaceElevated, in: Capsule())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            AttachedRow(files: files, inset: 0)
            HStack(alignment: .bottom, spacing: FlowTheme.Space.sm) {
                AttachButton(files: files, id: "project.composer.attach")
                TextField(composerPlaceholder, text: draft, axis: .vertical)
                    .lineLimit(1 ... 4)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(.horizontal, FlowTheme.Space.md)
                    .padding(.vertical, FlowTheme.Space.sm + 2)
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                    .submitLabel(.send)
                    .onSubmit(submitComposer)
                    .accessibilityIdentifier("project.composer.field")

                Button(action: submitComposer) {
                    Image(systemName: crew.isEmpty ? "play.fill" : "arrow.up")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(canSend ? .white : FlowTheme.faint)
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                        .background(canSend ? FlowTheme.coral : FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(!canSend)
                .accessibilityLabel(crew.isEmpty ? "Start agent" : "Send message")
                .accessibilityIdentifier("project.composer.send")
            }
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.vertical, FlowTheme.Space.sm + 2)
        .background(FlowTheme.panelGround)
    }

    private var composerPlaceholder: String {
        if let target = activeTarget {
            return "Message \(target.name)…"
        }
        return loose == nil ? "Say what to start on this project…" : "Anything it should know? Or just: go"
    }

    private var trimmedDraft: String {
        (board.drafts[draftKey] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var files: PhoneFiles { board.files(for: draftKey) }

    private var canSend: Bool {
        files.canGo(with: trimmedDraft) && !sending && (activeTarget != nil || project != nil || loose != nil)
    }

    private func submitComposer() {
        guard canSend else { return }
        let text = files.message(trimmedDraft)
        sending = true
        refusal = nil
        Task {
            let result: Result<BoardStore.Answer, BoardStore.Refusal>
            if let target = activeTarget {
                if target.needsYou { FlowHaptics.answer() }
                result = await board.send(text, to: target)
            } else if project != nil || loose != nil {
                result = await board.start(key, saying: text, on: activeHarness)
            } else {
                sending = false
                return
            }
            sending = false
            switch result {
            case .success:
                board.drafts[draftKey] = ""
                files.clear()
                await board.read(key)
            case let .failure(err):
                refusal = err.text
            }
        }
    }

    private func performRename() {
        let cleaned = renameText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty, let project else { return }
        Task {
            if case let .failure(err) = await board.rename(project, to: cleaned) {
                refusal = err.text
            }
        }
    }
}

// MARK: - Story Chat Line

struct StoryLineRow: View {
    let line: Story.Line

    var body: some View {
        if let said = line.said {
            if said.isMine {
                HStack {
                    Spacer(minLength: 48)
                    VStack(alignment: .trailing, spacing: 4) {
                        MarkdownBlockView(source: line.text, font: FlowTheme.TextStyle.callout)
                            .padding(.horizontal, FlowTheme.Space.md)
                            .padding(.vertical, FlowTheme.Space.sm + 2)
                            .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                        if !line.at.isEmpty {
                            Text(line.at)
                                .font(FlowTheme.TextStyle.micro)
                                .foregroundStyle(FlowTheme.faint)
                        }
                    }
                }
            } else {
                FlowSurfaceCard(padding: FlowTheme.Space.md) {
                    VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                        HStack {
                            Text(said.by)
                                .font(FlowTheme.TextStyle.caption.weight(.semibold))
                                .foregroundStyle(FlowTheme.muted)
                            Spacer()
                            if !line.at.isEmpty {
                                Text(line.at)
                                    .font(FlowTheme.TextStyle.micro)
                                    .foregroundStyle(FlowTheme.faint)
                            }
                        }
                        MarkdownBlockView(source: line.text, font: FlowTheme.TextStyle.callout)
                    }
                }
            }
        } else {
            HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                if !line.at.isEmpty {
                    Text(line.at)
                        .font(FlowTheme.mono)
                        .foregroundStyle(FlowTheme.faint)
                }
                Text(line.text)
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.muted)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, FlowTheme.Space.xs)
        }
    }
}

// MARK: - Preview Fixture

enum BoardPreviewFixture {
    static let boardJSON = Data("""
    {"me":"me","harnesses":["claude","codex"],"agents":[{"name":"ada","harness":"claude","is_live":true,"is_working":true,"needs_you":false,"question":null,"ago":"2m","summary":"Planning the login","has_terminal":true},{"name":"bob","harness":"codex","is_live":true,"is_working":true,"needs_you":true,"question":"Redis or memory?","ago":"2m","summary":"","has_terminal":true},{"name":"eve","harness":"claude","is_live":true,"is_working":true,"needs_you":false,"question":null,"ago":"2m","summary":"","has_terminal":true}],"repos":[{"root":"/Users/you/dev/smooai/smooth","project":"smooth","more":{},"cards":[{"id":"th-login1","kind":"project","lane":"working","title":"SMOODEV-1: Faster login","who":{"name":"ada","harness":"claude","is_live":true,"is_working":true,"needs_you":false,"question":null,"ago":"2m","summary":"Planning the login","has_terminal":true},"project":null,"helpers":["eve"],"waits_for":[],"ago":"2m","done":0,"total":1},{"id":"th-cache1","kind":"pearl","lane":"needs-you","title":"Cache the keys","who":{"name":"bob","harness":"codex","is_live":true,"is_working":true,"needs_you":true,"question":"Redis or memory?","ago":"2m","summary":"","has_terminal":true},"project":"th-login1","helpers":[],"waits_for":[],"ago":"2m","done":0,"total":0}]}]}
    """.utf8)

    static let cardJSON = Data("""
    {"id":"th-login1","about":"Logging in takes under a second.","log":[{"time":"2026-12-24T10:00:00Z","at":"10:00","text":"opened th-login1"}],"tasks":[{"id":"th-cache1","title":"Cache the keys","is_done":false}],"docs":[{"name":"plan","by":"ada","content":"# Plan\\n\\nKeys first."}],"messages":[{"id":"m1","peer":"ada","is_mine":false,"body":"I split it in **two** tasks:\\n\\n1. cache the keys\\n2. `measure` it","at":"10:02","time":"2026-12-24T10:02:00Z"}],"changes":[{"branch":"th-login1-cache","files":[{"path":"src/login.rs","added":12,"removed":3}]}],"team":null,"seats":{}}
    """.utf8)

    @MainActor
    static func store() -> BoardStore {
        BoardStore { what, _ in
            switch what {
            case "": return boardJSON
            case "card": return cardJSON
            default: return Data(#"{"note":"ok"}"#.utf8)
            }
        }
    }
}

#Preview("Project (Dark)") {
    let store = BoardPreviewFixture.store()
    NavigationStack {
        ProjectView(board: store, root: "/Users/you/dev/smooai/smooth", projectId: "th-login1")
            .task { await store.refresh() }
    }
    .preferredColorScheme(.dark)
}

#Preview("Project (Light)") {
    let store = BoardPreviewFixture.store()
    NavigationStack {
        ProjectView(board: store, root: "/Users/you/dev/smooai/smooth", projectId: "th-login1")
            .task { await store.refresh() }
    }
    .preferredColorScheme(.light)
}
