import SwiftUI

/// One agent: status, project link, chat with Markdown, task, docs, pending question card,
/// its terminal, and a composer.
struct AgentView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let board: BoardStore
    let agentName: String
    /// Whose socket carries the terminal; the previews have none.
    var client: FlowClient?
    var onBigSmooth: (() -> Void)?
    /// Opened by its terminal button.
    var startsInTerminal = false

    @State private var tab: Tab = .chat
    @State private var hasStarted = false
    @State private var sending = false
    @State private var refusal: String?
    @State private var showNavTitle = false

    enum Tab: String, CaseIterable, Identifiable {
        case chat = "Chat"
        case terminal = "Terminal"
        case tasks = "Task"
        case docs = "Docs"
        var id: String { rawValue }
        /// Only what was sent with `th msg`, not the whole conversation.
        var title: String { self == .chat ? "Messages" : rawValue }
    }

    private var agent: Agent? { board.board?.known(agentName) }
    private var job: Job? { agent.flatMap { board.board?.job(of: $0) } }

    private var tabs: [Tab] {
        Tab.allCases.filter { tab in
            switch tab {
            case .chat: true
            case .terminal: client != nil && agent?.canBeShown == true
            case .tasks: job?.card != nil || own?.tasks.isEmpty == false
            case .docs: !docs.isEmpty
            }
        }
    }

    private var storyKey: BoardStore.Key? {
        guard let root = job?.root, let id = job?.about?.id else { return nil }
        return BoardStore.Key(root: root, id: id)
    }

    private var story: Story? {
        storyKey.flatMap { board.stories[$0] }
    }

    /// The agent by itself: what was said to it, its steps, the files it wrote.
    /// Not kept by repo, so any of them can answer.
    private var ownKey: BoardStore.Key? {
        guard agent != nil, let root = job?.root ?? board.board?.repos.first?.root else { return nil }
        return BoardStore.Key(root: root, id: agentName)
    }

    private var own: Story? { ownKey.flatMap { board.stories[$0] } }
    private var talk: Story? { story ?? own }
    private var docs: [Story.Doc] { Story.docs(of: story, and: own) }

    private var draftKey: String { "agent:\(agentName)" }
    private var draft: Binding<String> {
        Binding(
            get: { board.drafts[draftKey] ?? "" },
            set: { board.drafts[draftKey] = $0 }
        )
    }

    private var trimmedDraft: String {
        (board.drafts[draftKey] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        VStack(spacing: 0) {
            if tab == .terminal, let client {
                // It scrolls by itself, and needs the height.
                HStack(spacing: FlowTheme.Space.sm) {
                    if let agent { StateIndicator(kind: FlowTheme.indicator(for: agent)) }
                    Text(agentName).font(FlowTheme.TextStyle.sectionTitle).foregroundStyle(FlowTheme.ink)
                    Spacer()
                }
                .padding(.horizontal, FlowTheme.Space.lg)
                .padding(.bottom, FlowTheme.Space.xs)
                tabBar
                FlowHairline()
                TerminalTab(client: client, sessionId: "agent:\(agentName)")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                page
            }
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        .onChange(of: tabs) { _, left in
            if !left.contains(tab) { tab = .chat }
        }
        .onAppear {
            if startsInTerminal, !hasStarted, tabs.contains(.terminal) { tab = .terminal }
            hasStarted = true
        }
        .navigationTitle(showNavTitle && tab != .terminal ? agentName : "")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                if let onBigSmooth {
                    BigSmoothCompactDot(action: onBigSmooth)
                }
            }
        }
        .task(id: storyKey) {
            guard let storyKey else { return }
            await board.follow(storyKey)
        }
        .task(id: ownKey) {
            guard let ownKey else { return }
            await board.follow(ownKey)
        }
    }

    private var page: some View {
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        headerBlock
                        if let refusal {
                            FlowInlineError(message: refusal) { self.refusal = nil }
                                .padding(.horizontal, FlowTheme.Space.lg)
                                .padding(.bottom, FlowTheme.Space.sm)
                        }
                        if tabs.count > 1 { tabBar }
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
                .onChange(of: talk?.lines.count ?? 0) { _, _ in
                    guard tab == .chat else { return }
                    withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { proxy.scrollTo("bottom") }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            FlowHairline()
            if let agent, !agent.isLive { resume(agent) } else { composer }
        }
    }

    /// Nobody reads a message now, so in its place is the way to get it back.
    private func resume(_ agent: Agent) -> some View {
        ResumeButton(agent: agent, board: board, refusal: $refusal, fullWidth: true) {
            if tabs.contains(.terminal) { tab = .terminal }
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.vertical, FlowTheme.Space.sm + 2)
        .background(FlowTheme.panelGround)
    }

    // MARK: - Header

    private var headerBlock: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
            HStack(spacing: FlowTheme.Space.sm) {
                if let agent {
                    StateIndicator(kind: FlowTheme.indicator(for: agent))
                }
                Text(agentName)
                    .font(FlowTheme.TextStyle.heroTitle)
                    .foregroundStyle(FlowTheme.ink)
                Spacer()
            }

            HStack(spacing: FlowTheme.Space.xs) {
                if let agent {
                    Text("\(agent.runsOn) · \(agent.doing)")
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(agent.needsYou ? FlowTheme.amber : FlowTheme.muted)
                }
                if let root = job?.root, let projectCard = job?.project {
                    Text("·")
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.faint)
                    NavigationLink(value: HomeRoute.project(root: root, id: projectCard.id)) {
                        Text("on \(WorkName.of(projectCard.title))")
                            .font(FlowTheme.TextStyle.caption.weight(.medium))
                            .foregroundStyle(FlowTheme.ink)
                            .underline()
                    }
                    .buttonStyle(.plain)
                }
            }

            if let summary = agent?.summary, !summary.isEmpty {
                Text(summary)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .padding(.top, 2)
            }
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.top, FlowTheme.Space.xs)
        .padding(.bottom, FlowTheme.Space.sm)
    }

    // MARK: - Tabs

    private var tabBar: some View {
        HStack(spacing: FlowTheme.Space.xs) {
            ForEach(tabs) { item in
                let selected = tab == item
                Button {
                    withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { tab = item }
                } label: {
                    Text(item.title)
                        .font(FlowTheme.TextStyle.label)
                        .foregroundStyle(selected ? FlowTheme.ink : FlowTheme.muted)
                        .padding(.horizontal, FlowTheme.Space.md)
                        .frame(minHeight: FlowTheme.touchTarget)
                        .background(selected ? FlowTheme.surfaceElevated : .clear, in: Capsule())
                        .overlay(Capsule().strokeBorder(selected ? FlowTheme.borderStrong : .clear, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityIdentifier("agent.tab.\(item.rawValue.lowercased())")
            }
            Spacer()
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.bottom, FlowTheme.Space.sm)
    }

    // MARK: - Content

    @ViewBuilder
    private var tabContent: some View {
        switch tab {
        case .chat, .terminal:
            chatTab
        case .tasks:
            taskTab
        case .docs:
            docsTab
        }
    }

    private var chatTab: some View {
        LazyVStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            if let talk {
                if talk.lines.isEmpty && agent?.needsYou != true {
                    Text("No messages yet.")
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.muted)
                        .padding(.top, FlowTheme.Space.lg)
                } else {
                    ForEach(talk.lines) { line in
                        StoryLineRow(line: line)
                    }
                }
            } else if ownKey != nil {
                HStack(spacing: FlowTheme.Space.sm) {
                    AuroraSpinner()
                    Text("Reading…").font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.muted)
                }
                .padding(.top, FlowTheme.Space.lg)
            } else if agent?.needsYou != true {
                Text("Send a message to \(agentName) below.")
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .padding(.top, FlowTheme.Space.lg)
            }

            if let job, job.who.needsYou {
                BoardAskCard(job: job, board: board, showOpenAgent: false)
            }
        }
    }

    private var taskTab: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            if let card = job?.card {
                FlowSurfaceCard {
                    VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                        Text(WorkName.of(card.title))
                            .font(FlowTheme.TextStyle.sectionTitle)
                            .foregroundStyle(FlowTheme.ink)
                        Text(card.references)
                            .font(FlowTheme.mono)
                            .foregroundStyle(FlowTheme.muted)
                        if let about = story?.about, !about.isEmpty {
                            FlowHairline().padding(.vertical, FlowTheme.Space.xxs)
                            MarkdownBlockView(source: about, font: FlowTheme.TextStyle.callout)
                        }
                    }
                }
            }

            let tasks = (story?.tasks ?? []) + (own?.tasks ?? [])
            if !tasks.isEmpty {
                ForEach(tasks) { task in
                    FlowSurfaceCard(padding: FlowTheme.Space.md) {
                        HStack(spacing: FlowTheme.Space.sm) {
                            Image(systemName: task.isDone ? "checkmark.circle.fill" : "circle")
                                .foregroundStyle(task.isDone ? FlowTheme.online : FlowTheme.faint)
                            Text(WorkName.of(task.title))
                                .font(FlowTheme.TextStyle.cardTitle)
                                .foregroundStyle(task.isDone ? FlowTheme.muted : FlowTheme.ink)
                                .strikethrough(task.isDone)
                            Spacer()
                        }
                    }
                }
            }
        }
    }

    private var docsTab: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
            if !docs.isEmpty {
                ForEach(docs) { doc in
                    FlowSurfaceCard {
                        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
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
        }
    }

    // MARK: - Composer

    private var files: PhoneFiles { board.files(for: draftKey) }

    private var composer: some View {
        VStack(spacing: 0) {
            AttachedRow(files: files)
            writingLine
        }
        .background(FlowTheme.panelGround)
    }

    private var writingLine: some View {
        HStack(alignment: .bottom, spacing: FlowTheme.Space.sm) {
            AttachButton(files: files, id: "agent.composer.attach")
            TextField("Message \(agentName)…", text: draft, axis: .vertical)
                .lineLimit(1 ... 4)
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.ink)
                .padding(.horizontal, FlowTheme.Space.md)
                .padding(.vertical, FlowTheme.Space.sm + 2)
                .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                .submitLabel(.send)
                .onSubmit(sendMessage)
                .accessibilityIdentifier("agent.composer.field")

            Button(action: sendMessage) {
                Image(systemName: "arrow.up")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(canSend ? .white : FlowTheme.faint)
                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                    .background(canSend ? FlowTheme.coral : FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(!canSend)
            .accessibilityLabel("Send message")
            .accessibilityIdentifier("agent.composer.send")
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.vertical, FlowTheme.Space.sm + 2)
    }

    private var canSend: Bool {
        files.canGo(with: trimmedDraft) && !sending && agent != nil
    }

    private func sendMessage() {
        guard canSend, let agent else { return }
        let text = files.message(trimmedDraft)
        sending = true
        refusal = nil
        if agent.needsYou { FlowHaptics.answer() }
        Task {
            let result = await board.send(text, to: agent)
            sending = false
            switch result {
            case .success:
                board.drafts[draftKey] = ""
                files.clear()
                for key in [storyKey, ownKey].compactMap(\.self) { await board.read(key) }
            case let .failure(err):
                refusal = err.text
            }
        }
    }
}

#Preview("Agent asking (Dark)") {
    let store = BoardPreviewFixture.store()
    NavigationStack {
        AgentView(board: store, agentName: "bob")
            .task { await store.refresh() }
    }
    .preferredColorScheme(.dark)
}

#Preview("Agent asking (Light)") {
    let store = BoardPreviewFixture.store()
    NavigationStack {
        AgentView(board: store, agentName: "bob")
            .task { await store.refresh() }
    }
    .preferredColorScheme(.light)
}
