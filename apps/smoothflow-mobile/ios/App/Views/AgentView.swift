import SwiftUI

/// One agent: the conversation with it, its terminal, what was sent to it with
/// `th msg`, its task and docs, and a composer.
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
    @FocusState private var isWriting: Bool

    enum Tab: String, CaseIterable, Identifiable {
        case chat = "Chat"
        case terminal = "Terminal"
        /// Only what was sent with `th msg`, not the whole conversation.
        case messages = "Messages"
        case tasks = "Task"
        case docs = "Docs"
        var id: String { rawValue }
    }

    private var agent: Agent? { board.board?.known(agentName) }
    private var job: Job? { agent.flatMap { board.board?.job(of: $0) } }

    private var tabs: [Tab] {
        Tab.allCases.filter { tab in
            switch tab {
            case .chat: true
            case .terminal: client != nil && agent?.canBeShown == true
            case .messages: talk?.lines.isEmpty == false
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
    private var talking: Talking { board.talking(with: agentName) }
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
                tabBar
                FlowHairline()
                TerminalTab(client: client, sessionId: "agent:\(agentName)")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if tab == .chat {
                if tabs.count > 1 { tabBar }
                FlowHairline()
                TalkView(talking: talking, openTerminal: tabs.contains(.terminal) ? { tab = .terminal } : nil)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                if let refusal = talking.refusal {
                    FlowInlineError(message: refusal) { talking.refusal = nil }
                        .padding(.horizontal, FlowTheme.Space.lg)
                        .padding(.vertical, FlowTheme.Space.xs)
                } else if let note = talking.note {
                    Text(note)
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                        .padding(.horizontal, FlowTheme.Space.lg)
                        .padding(.vertical, FlowTheme.Space.xs)
                }
                foot
            } else {
                page
            }
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        .onChange(of: isAskedElsewhere) { _, isAsked in
            // The question needs the height more than an empty field.
            if isAsked, tab == .chat, trimmedDraft.isEmpty { isWriting = false }
        }
        .onChange(of: tabs) { _, left in
            if !left.contains(tab) { tab = .chat }
        }
        .onAppear {
            if startsInTerminal, !hasStarted, tabs.contains(.terminal) { tab = .terminal }
            hasStarted = true
        }
        .navigationTitle(hasOwnHeader && !showNavTitle ? "" : agentName)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if !hasOwnHeader {
                ToolbarItem(placement: .principal) { compactHeader }
            }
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

    /// The others have the height to say more about it.
    private var hasOwnHeader: Bool { tab != .chat && tab != .terminal }

    private var compactHeader: some View {
        VStack(spacing: 1) {
            HStack(spacing: FlowTheme.Space.xs) {
                if let agent { StateIndicator(kind: FlowTheme.indicator(for: agent)) }
                Text(agentName).font(FlowTheme.TextStyle.sectionTitle).foregroundStyle(FlowTheme.ink)
            }
            if let agent {
                Text("\(agent.runsOn) · \(agent.doing)")
                    .font(FlowTheme.TextStyle.micro)
                    .foregroundStyle(agent.needsYou ? FlowTheme.amber : FlowTheme.muted)
            }
        }
        .lineLimit(1)
        .accessibilityElement(children: .combine)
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
                    guard tab == .messages else { return }
                    withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { proxy.scrollTo("bottom") }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            foot
        }
    }

    private var foot: some View {
        VStack(spacing: 0) {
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
        ScrollView(.horizontal, showsIndicators: false) { HStack(spacing: FlowTheme.Space.xxs) {
            ForEach(tabs) { item in
                let selected = tab == item
                Button {
                    withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { tab = item }
                } label: {
                    Text(item.rawValue)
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
        }
        .padding(.horizontal, FlowTheme.Space.lg) }
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .padding(.bottom, FlowTheme.Space.sm)
    }

    // MARK: - Content

    @ViewBuilder
    private var tabContent: some View {
        switch tab {
        case .chat, .terminal, .messages:
            messagesTab
        case .tasks:
            taskTab
        case .docs:
            docsTab
        }
    }

    private var messagesTab: some View {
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
            TextField(prompt, text: draft, axis: .vertical)
                .lineLimit(1 ... 4)
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.ink)
                .padding(.horizontal, FlowTheme.Space.md)
                .padding(.vertical, FlowTheme.Space.sm + 2)
                .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                .submitLabel(.send)
                .focused($isWriting)
                .onSubmit(sendMessage)
                .accessibilityIdentifier("agent.composer.field")

            if canStop {
                Button { Task { await talking.stop() } } label: {
                    Image(systemName: "stop.fill")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(FlowTheme.ink)
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                        .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .disabled(talking.isBusy)
                .accessibilityLabel("Stop \(agentName)")
                .accessibilityIdentifier("agent.composer.stop")
            } else { Button(action: sendMessage) {
                Image(systemName: "arrow.up")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(canSend ? .white : FlowTheme.faint)
                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                    .background(canSend ? FlowTheme.coral : FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(!canSend)
            .accessibilityLabel("Send message")
            .accessibilityIdentifier("agent.composer.send") }
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.vertical, FlowTheme.Space.sm + 2)
    }

    private var canSend: Bool {
        files.canGo(with: trimmedDraft) && !sending && agent != nil && !(tab == .chat && isAskedElsewhere)
    }

    /// Its question can't be answered with words.
    private var isAskedElsewhere: Bool { talking.question?.takesWords == false }

    /// Something half-written is there to be sent; it reads that when it gets to it.
    private var canStop: Bool {
        tab == .chat && talking.isWorking && talking.conversation?.canType == true && talking.question == nil && trimmedDraft.isEmpty && files.items.isEmpty
    }

    private var prompt: String {
        guard tab == .chat, let question = talking.question else { return "Message \(agentName)…" }
        return question.takesWords ? "Or write your own answer…" : "Answer above first"
    }

    private func sendMessage() {
        guard canSend, let agent else { return }
        let text = files.message(trimmedDraft)
        sending = true
        if tab == .chat {
            FlowHaptics.answer()
            Task {
                if await talking.say(text) {
                    board.drafts[draftKey] = ""
                    files.clear()
                }
                sending = false
            }
            return
        }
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
