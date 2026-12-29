import SwiftUI

/// One session: Chat / Terminal / Diff / Pearl tabs over a steer composer.
struct SessionView: View {
    @Environment(\.openURL) private var openURL
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let client: FlowClient
    let sessionId: String
    var onBigSmooth: (() -> Void)?
    @State private var tab: Tab = .chat
    @State private var steer = ""

    enum Tab: String, CaseIterable, Identifiable {
        case chat = "Chat", terminal = "Terminal", diff = "Diff", pearl = "Pearl"
        var id: String { rawValue }
    }

    private var store: FlowStore { client.store }
    private var session: FlowSession? { store.session(sessionId) }

    var body: some View {
        VStack(spacing: 0) {
            titleBlock
            FlowErrorBanner(store: client.store)
            tabs
            FlowHairline()
            Group {
                switch tab {
                case .chat: ChatTab(client: client, sessionId: sessionId)
                case .terminal: TerminalTab(client: client, sessionId: sessionId)
                case .diff: DiffTab(client: client, sessionId: sessionId)
                case .pearl: PearlTab(client: client, sessionId: sessionId)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            if tab != .terminal {
                FlowHairline()
                composer
            }
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        // The packet can arrive and say "not a repo" while Diff is showing.
        .onChange(of: gate.diff) { _, allowed in
            if !allowed, tab == .diff { tab = .terminal }
        }
        .navigationTitle("Sessions")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .principal) { EmptyView() }
            ToolbarItem(placement: .topBarTrailing) { stateLabel }
            if let onBigSmooth {
                ToolbarItem(placement: .topBarTrailing) {
                    BigSmoothCompactDot(action: onBigSmooth)
                }
            }
        }
        .task {
            client.markRead(sessionId: sessionId)
            if store.handoffs[sessionId] == nil { client.requestHandoff(sessionId: sessionId) }
            // A done session opens on what there is to review — when there is a diff to show.
            if session?.state == .done, gate.allows(.diff) { tab = .diff }
        }
    }

    @ViewBuilder private var stateLabel: some View {
        if let session {
            let kind = FlowTheme.indicator(for: session.state, attention: session.attention)
            HStack(spacing: FlowTheme.Space.xs) {
                StateIndicator(kind: kind, size: 11)
                Text(label(for: session.state))
                    .font(FlowTheme.TextStyle.caption.weight(.medium))
                    .foregroundStyle(FlowTheme.indicatorColor(kind))
            }
            .padding(.horizontal, FlowTheme.Space.xs)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("session.state.\(session.state.rawValue)")
        }
    }

    private func label(for state: FlowState) -> String {
        switch state {
        case .needsYou: "waiting"
        case .limited: "limited"
        case .working: "working"
        case .starting: "starting"
        case .idle: "idle"
        case .done: "done"
        case .dead: "dead"
        }
    }

    private var titleBlock: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(session?.displayName(home: store.home) ?? sessionId)
                .font(FlowTheme.TextStyle.heroTitle)
                .foregroundStyle(FlowTheme.ink)
                .lineLimit(2)
            if !pathLine.isEmpty {
                Text(pathLine)
                    .font(FlowTheme.mono)
                    .foregroundStyle(FlowTheme.muted)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.top, FlowTheme.Space.xxs)
        .padding(.bottom, FlowTheme.Space.sm)
    }

    private var pathLine: String {
        let handoff = store.handoffs[sessionId]?.handoff
        var parts: [String] = []
        if let ref = session?.referenceTag(home: store.home) { parts.append(ref) }
        if let wt = session?.worktreeName { parts.append("../\(wt)") }
        if let head = handoff?.head { parts.append(String(head.prefix(7))) }
        if let dirty = handoff?.dirty, !dirty.isEmpty { parts.append("+\(dirty.count)") }
        return parts.isEmpty ? (session?.branch ?? "") : parts.joined(separator: " · ")
    }

    /// Files in the diff on screen once loaded, else the handoff's dirty paths.
    private var diffCount: Int {
        store.diff(sessionId, base: store.diffBase(sessionId))?.files.count ?? store.handoffs[sessionId]?.dirtyPaths.count ?? 0
    }

    /// The Client Spec's center-tab gate (th-3e6020): Diff needs a git repo.
    /// Disabled, never hidden — the hint says why.
    private var gate: FlowTabGate {
        guard let session else { return .nothing }
        return FlowTabGate.of(session: session, harnesses: store.harnesses, handoff: store.handoffs[sessionId])
    }

    private var tabs: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.xs) {
                ForEach(Tab.allCases) { t in
                    let selected = tab == t
                    let enabled = t != .diff || gate.allows(.diff)
                    Button {
                        withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { tab = t }
                    } label: {
                        Text(t == .diff ? "Diff · \(diffCount)" : t.rawValue)
                            .font(FlowTheme.TextStyle.label)
                            .padding(.horizontal, FlowTheme.Space.md)
                            .frame(minHeight: FlowTheme.touchTarget)
                            .foregroundStyle(selected ? FlowTheme.ink : FlowTheme.muted)
                            .background(selected ? FlowTheme.surfaceElevated : .clear, in: Capsule())
                            .overlay(Capsule().strokeBorder(selected ? FlowTheme.borderStrong : .clear, lineWidth: 1))
                            .opacity(enabled ? 1 : 0.4)
                    }
                    .buttonStyle(.plain)
                    .disabled(!enabled)
                    .accessibilityHint(t == .diff ? (gate.whyNot(.diff) ?? "") : "")
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    .accessibilityIdentifier("session.tab.\(t.rawValue.lowercased())")
                }
            }
            .padding(.horizontal, FlowTheme.Space.lg)
            .padding(.bottom, FlowTheme.Space.sm)
        }
    }

    private var files: PhoneFiles { client.board.files(for: "session:\(sessionId)") }
    private var canSend: Bool { files.canGo(with: steer.trimmingCharacters(in: .whitespacesAndNewlines)) }

    private var composer: some View {
        VStack(spacing: 0) {
            AttachedRow(files: files)
            writingLine
        }
        .background(FlowTheme.panelGround)
    }

    private var writingLine: some View {
        HStack(alignment: .bottom, spacing: FlowTheme.Space.sm) {
            AttachButton(files: files, id: "session.steer.attach")
            TextField("Steer this session…", text: $steer, axis: .vertical)
                .lineLimit(1 ... 4)
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.ink)
                .padding(.horizontal, FlowTheme.Space.md)
                .padding(.vertical, FlowTheme.Space.sm + 2)
                .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                .submitLabel(.send)
                .onSubmit(submit)
                .accessibilityIdentifier("session.steer.field")

            Button(action: submit) {
                Image(systemName: "arrow.up")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(canSend ? .white : FlowTheme.faint)
                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                    .background(canSend ? FlowTheme.coral : FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(!canSend)
            .accessibilityLabel("Send")
            .accessibilityIdentifier("session.steer.send")
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.vertical, FlowTheme.Space.sm + 2)
    }

    private func submit() {
        guard canSend else { return }
        client.steer(sessionId: sessionId, text: files.message(steer))
        steer = ""
        files.clear()
    }
}

/// Hook events + steers as cards; the approval card sits in-stream at the end.
struct ChatTab: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let client: FlowClient
    let sessionId: String

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: FlowTheme.Space.md) {
                    ForEach(client.store.events(for: sessionId)) { event in
                        EventCard(event: event)
                    }
                    if let session = client.store.session(sessionId), session.attention?.isPermission == true {
                        FlowSurfaceCard(tone: .attention) {
                            ApprovalCard(session: session, client: client)
                        }
                        .id("approval")
                    } else if let att = client.store.session(sessionId)?.attention {
                        FlowSurfaceCard(tone: .attention) {
                            HStack(alignment: .top, spacing: FlowTheme.Space.sm) {
                                StateIndicator(kind: .ask)
                                    .padding(.top, 2)
                                Text(att.reason == "usage_limit" ? "Usage limit · resumes at \(att.resumeAt?.clockLabel ?? "?")" : (att.detail ?? att.reason))
                                    .font(FlowTheme.TextStyle.callout)
                                    .foregroundStyle(FlowTheme.ink)
                            }
                        }
                    }
                    Color.clear.frame(height: 1).id("bottom")
                }
                .padding(FlowTheme.Space.lg)
            }
            .onChange(of: client.store.events(for: sessionId).count) { _, _ in
                withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { proxy.scrollTo("bottom") }
            }
            .onAppear { proxy.scrollTo("bottom") }
            .onChange(of: client.store.session(sessionId)?.attention) { _, _ in
                withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) { proxy.scrollTo("bottom") }
            }
        }
    }
}

struct EventCard: View {
    let event: FlowEvent

    var body: some View {
        switch event.kind {
        case "user":
            HStack {
                Spacer(minLength: 48)
                Text(event.text)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(.horizontal, FlowTheme.Space.md)
                    .padding(.vertical, FlowTheme.Space.sm + 2)
                    .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
            }
        case "tool":
            FlowSurfaceCard(tone: .recessed, padding: FlowTheme.Space.md) {
                Text(event.text)
                    .font(FlowTheme.mono)
                    .foregroundStyle(FlowTheme.muted)
                    .textSelection(.enabled)
            }
        default:
            FlowSurfaceCard(padding: FlowTheme.Space.md) {
                VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                    Text(event.kind == "agent" ? "agent" : event.kind)
                        .font(FlowTheme.TextStyle.caption.weight(.semibold))
                        .foregroundStyle(FlowTheme.muted)
                    MarkdownBlockView(source: event.text, font: FlowTheme.TextStyle.callout)
                }
            }
        }
    }
}

/// The session's terminal (th-a33f6a, Client Spec §10): a live libghostty
/// surface fed by `flow.output`, rendered on the GPU.
struct TerminalTab: View {
    let client: FlowClient
    let sessionId: String

    var body: some View {
        if LiveTerminalView.isAvailable {
            LiveTerminalTab(client: client, sessionId: sessionId)
        } else {
            SnapshotTerminalTab(client: client, sessionId: sessionId)
        }
    }
}

struct LiveTerminalTab: View {
    let client: FlowClient
    let sessionId: String
    @State private var live = false
    @State private var ctrlLatched = false
    @State private var handle = TerminalHandle()
    @State private var written = ""
    @State private var isKeyboardUp = false
    @AppStorage private var writes: Bool

    /// Agents are written to in sentences. In a shell a corrected command is a wrong one.
    init(client: FlowClient, sessionId: String) {
        self.client = client
        self.sessionId = sessionId
        let isShell = client.store.session(sessionId)?.kind == "shell"
        _writes = AppStorage(wrappedValue: !isShell, isShell ? "terminal.writes.shell" : "terminal.writes.agent")
    }

    /// Said when nothing is drawn for a while.
    @State private var silence: String?

    private var isAgent: Bool { sessionId.hasPrefix("agent:") }
    private var snapshot: String { client.store.screens[sessionId]?.text ?? silence ?? "" }

    var body: some View {
        VStack(spacing: FlowTheme.Space.sm) {
            ZStack(alignment: .topLeading) {
                LiveTerminalView(client: client, sessionId: sessionId, snapshot: snapshot, handle: handle,
                                 onLive: { live = true }, onCtrlLatch: { ctrlLatched = $0 })
                if !live {
                    ScrollView([.vertical, .horizontal]) {
                        Text(snapshot.isEmpty ? "…" : snapshot)
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(FlowTheme.ink)
                            .frame(maxWidth: .infinity, alignment: .topLeading)
                            .padding(10)
                    }
                    .background(FlowTheme.ground)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                }
            }
            .background(FlowTheme.ground)
            .clipShape(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
            .padding(.horizontal, FlowTheme.Space.lg)
            .padding(.top, FlowTheme.Space.sm)
            keyBar
            AttachedRow(files: files)
            if writes { writer }
        }
        .padding(.bottom, FlowTheme.Space.sm)
        // Without a line to write in, a path goes to where the cursor is.
        .onChange(of: files.paths) { _, _ in typePaths() }
        .onChange(of: live) { _, _ in typePaths() }
        .task {
            if isAgent {
                // The Mac has no plain-text screen of these.
                try? await Task.sleep(for: .seconds(10))
                if !live { silence = "Your Mac doesn't show this terminal.\nUpdate Smooth on it, then come back." }
                return
            }
            while !Task.isCancelled, !live {
                client.snapshot(sessionId: sessionId)
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    /// The same as in its chat, so a photo added there can go from here.
    private var files: PhoneFiles { client.board.files(for: isAgent ? sessionId : "session:\(sessionId)") }

    private func typePaths() {
        guard live, !writes, files.isReady else { return }
        handle.view?.pasteText(files.message("", separator: " ") + " ")
        files.clear()
    }

    private var writer: some View {
        HStack(alignment: .bottom, spacing: FlowTheme.Space.sm) {
            AttachButton(files: files, id: "session.terminal.attach")
            TerminalWriter(text: $written, handle: handle, send: sendWritten)
                .overlay(alignment: .topLeading) {
                    if written.isEmpty {
                        Text("Write, then send")
                            .font(.subheadline)
                            .foregroundStyle(FlowTheme.muted)
                            .padding(.leading, 13)
                            .padding(.top, 11)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                }
                .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
            Button(action: sendWritten) {
                Image(systemName: hasNothing ? "return" : "arrow.up")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(hasNothing ? FlowTheme.ink : .white)
                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                    .background(hasNothing ? FlowTheme.surfaceElevated : FlowTheme.coral, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(!live || !(files.items.isEmpty || files.isReady))
            .accessibilityLabel(hasNothing ? "Return" : "Send")
            .accessibilityIdentifier("session.terminal.writer.send")
        }
        .padding(.horizontal, FlowTheme.Space.lg)
    }

    private var hasNothing: Bool { written.isEmpty && files.items.isEmpty }

    private func sendWritten() {
        // Until the terminal is connected nothing would arrive.
        guard live, files.items.isEmpty || files.isReady else { return }
        // On one line: in a shell a second one would be a command.
        handle.write(files.message(written, separator: " "))
        written = ""
        files.clear()
    }

    private var writesKey: some View {
        Button { writes.toggle() } label: {
            Text("Aa")
                .font(FlowTheme.TextStyle.label)
                .foregroundStyle(writes ? FlowTheme.ground : FlowTheme.ink)
                .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                .background(writes ? FlowTheme.ink : FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(writes ? FlowTheme.ink : FlowTheme.border, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Write with autocorrect")
        .accessibilityValue(writes ? "on" : "off")
        .accessibilityIdentifier("session.terminal.writes")
    }

    private var keyBar: some View {
        HStack(spacing: FlowTheme.Space.xs) {
            keys
            keyboardKey.padding(.trailing, FlowTheme.Space.lg)
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in isKeyboardUp = true }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in isKeyboardUp = false }
    }

    /// Beside the keys that scroll, so that the way to put the keyboard away is always there.
    private var keyboardKey: some View {
        Button { handle.toggleKeyboard() } label: {
            Image(systemName: isKeyboardUp ? "keyboard.chevron.compact.down" : "keyboard")
                .font(.footnote.weight(.medium))
                .foregroundStyle(FlowTheme.ink)
                .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(isKeyboardUp ? "Hide keyboard" : "Show keyboard")
        .accessibilityIdentifier("session.terminal.key.keyboard")
    }

    private var keys: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: FlowTheme.Space.xs) {
                writesKey
                if !writes { AttachButton(files: files, id: "session.terminal.attach") }
                ForEach(TerminalAccessoryKey.allCases) { key in
                    let active = key == .ctrl && ctrlLatched
                    Button { handle.press(key) } label: {
                        Text(key.label)
                            .font(FlowTheme.mono.weight(.medium))
                            .foregroundStyle(active ? FlowTheme.ground : FlowTheme.ink)
                            .padding(.horizontal, FlowTheme.Space.md)
                            .frame(minWidth: FlowTheme.touchTarget, minHeight: FlowTheme.touchTarget)
                            .background(active ? FlowTheme.ink : FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(active ? FlowTheme.ink : FlowTheme.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(key.accessibilityLabel)
                    .accessibilityValue(key == .ctrl ? (ctrlLatched ? "on" : "off") : "")
                    .accessibilityIdentifier("session.terminal.key.\(key.rawValue)")
                }

                Button { handle.paste() } label: {
                    Image(systemName: "doc.on.clipboard")
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(FlowTheme.ink)
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                        .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Paste")
                .accessibilityIdentifier("session.terminal.key.paste")
            }
            .padding(.leading, FlowTheme.Space.lg)
        }
    }
}

/// Fallback plain-text terminal pane when libghostty cannot start.
struct SnapshotTerminalTab: View {
    let client: FlowClient
    let sessionId: String
    @State private var line = ""

    var body: some View {
        VStack(spacing: FlowTheme.Space.sm) {
            ScrollView([.vertical, .horizontal]) {
                Text(client.store.screens[sessionId]?.text ?? "…")
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(FlowTheme.ink)
                    .accessibilityIdentifier("session.terminal.screen")
                    .frame(maxWidth: .infinity, alignment: .topLeading)
                    .padding(10)
            }
            .background(FlowTheme.ground)
            .clipShape(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
            .padding(.horizontal, FlowTheme.Space.lg)
            .padding(.top, FlowTheme.Space.sm)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: FlowTheme.Space.xs) {
                    ForEach(TerminalKey.allCases) { key in
                        Button { client.keystroke(sessionId: sessionId, bytes: key.bytes) } label: {
                            Text(key.label)
                                .font(FlowTheme.mono.weight(.medium))
                                .foregroundStyle(FlowTheme.ink)
                                .padding(.horizontal, FlowTheme.Space.md)
                                .frame(minWidth: FlowTheme.touchTarget, minHeight: FlowTheme.touchTarget)
                                .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, FlowTheme.Space.lg)
            }

            HStack(spacing: FlowTheme.Space.sm) {
                TextField("Type a line…", text: $line)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                    .font(FlowTheme.monoBody)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(.horizontal, FlowTheme.Space.md)
                    .padding(.vertical, FlowTheme.Space.sm + 2)
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                    .onSubmit(submit)
                Button(action: submit) {
                    Image(systemName: "return")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.white)
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                        .background(FlowTheme.coral, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Send line")
            }
            .padding(.horizontal, FlowTheme.Space.lg)
            .padding(.bottom, FlowTheme.Space.sm)
        }
        .task {
            while !Task.isCancelled {
                client.snapshot(sessionId: sessionId)
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func submit() {
        client.typeLine(sessionId: sessionId, text: line)
        line = ""
    }
}

enum TerminalKey: String, CaseIterable, Identifiable {
    case enter, ctrlC, esc, up, down, tab
    var id: String { rawValue }
    var label: String {
        switch self {
        case .enter: "⏎"
        case .ctrlC: "^C"
        case .esc: "esc"
        case .up: "↑"
        case .down: "↓"
        case .tab: "⇥"
        }
    }

    var bytes: [UInt8] {
        switch self {
        case .enter: [0x0D]
        case .ctrlC: [0x03]
        case .esc: [0x1B]
        case .up: [0x1B, 0x5B, 0x41]
        case .down: [0x1B, 0x5B, 0x42]
        case .tab: [0x09]
        }
    }
}

/// The Pearl tab: task details, branch/next step, checkpoints, blockers, and resume.
struct PearlTab: View {
    let client: FlowClient
    let sessionId: String

    var body: some View {
        let packet = client.store.handoffs[sessionId]
        let session = client.store.session(sessionId)
        ScrollView {
            VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                FlowSurfaceCard {
                    VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                        Text(packet?.pearl?.title ?? session?.displayName(home: client.store.home) ?? "No task linked")
                            .font(FlowTheme.TextStyle.sectionTitle)
                            .foregroundStyle(FlowTheme.ink)
                        HStack(spacing: FlowTheme.Space.sm) {
                            Text(packet?.pearl?.id ?? session?.pearlId ?? "No pearl")
                                .font(FlowTheme.mono)
                                .foregroundStyle(FlowTheme.muted)
                            if let status = packet?.pearl?.status {
                                Text(status.replacingOccurrences(of: "_", with: " "))
                                    .font(FlowTheme.TextStyle.caption)
                                    .foregroundStyle(FlowTheme.muted)
                                    .padding(.horizontal, FlowTheme.Space.sm)
                                    .padding(.vertical, 2)
                                    .background(FlowTheme.surfaceElevated, in: Capsule())
                            }
                        }
                    }
                }

                if let h = packet?.handoff {
                    FlowSurfaceCard {
                        VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                            Text("Branch")
                                .font(FlowTheme.TextStyle.sectionHeader)
                                .foregroundStyle(FlowTheme.muted)
                                .textCase(.uppercase)
                            if let b = h.branch {
                                Text(b)
                                    .font(FlowTheme.monoBody)
                                    .foregroundStyle(FlowTheme.ink)
                            }
                            if let head = h.head {
                                Text("head \(head.prefix(7))")
                                    .font(FlowTheme.mono)
                                    .foregroundStyle(FlowTheme.muted)
                            }
                            if let next = h.next {
                                FlowHairline().padding(.vertical, 4)
                                Text("Next: \(next)")
                                    .font(FlowTheme.TextStyle.callout)
                                    .foregroundStyle(FlowTheme.ink)
                            }
                        }
                    }
                }

                if let cps = packet?.checkpoints, !cps.isEmpty {
                    FlowSurfaceCard {
                        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                            Text("Checkpoints")
                                .font(FlowTheme.TextStyle.sectionHeader)
                                .foregroundStyle(FlowTheme.muted)
                                .textCase(.uppercase)
                            ForEach(cps) { cp in
                                HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.sm) {
                                    Text(cp.at?.clockLabel ?? "")
                                        .font(FlowTheme.mono)
                                        .foregroundStyle(FlowTheme.faint)
                                    Text(cp.note)
                                        .font(FlowTheme.TextStyle.callout)
                                        .foregroundStyle(FlowTheme.ink)
                                }
                            }
                        }
                    }
                }

                if let blocks = packet?.blocks, !blocks.isEmpty {
                    FlowSurfaceCard {
                        VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                            Text("Blocks")
                                .font(FlowTheme.TextStyle.sectionHeader)
                                .foregroundStyle(FlowTheme.muted)
                                .textCase(.uppercase)
                            Text(blocks.joined(separator: " · "))
                                .font(FlowTheme.monoBody)
                                .foregroundStyle(FlowTheme.ink)
                        }
                    }
                }

                if packet == nil {
                    HStack(spacing: FlowTheme.Space.sm) {
                        AuroraSpinner()
                        Text("Loading…")
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.muted)
                    }
                    .padding(.vertical, FlowTheme.Space.sm)
                }

                if let session, session.state == .dead || session.state == .done {
                    Button("Resume session") { client.kill(sessionId: sessionId, resume: true) }
                        .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                }
            }
            .padding(FlowTheme.Space.lg)
        }
        .refreshable { client.requestHandoff(sessionId: sessionId) }
    }
}
