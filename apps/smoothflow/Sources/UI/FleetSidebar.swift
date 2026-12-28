import SwiftUI

/// Left rail: projects and sessions on a warm Presence ground, with shape + colour
/// state indicators and breathing room for longer names.
struct FleetSidebar: View {
    @ObservedObject var store: FlowStore
    @ObservedObject var app: AppController
    @State private var renaming: Renaming?
    @State private var typed = ""
    @State private var showsEnded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            PresenceDivider()
            ScrollView(.vertical) {
                // Not a LazyVStack: it guesses the height of rows out of view, and a
                // picked row growing at the bottom edge kept changing the guess
                // until the app stopped answering.
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    let own = Set(store.ordered.filter { $0.state != .done && $0.state != .dead }.compactMap(\.agentSessionId))
                    let below = childrenByAgent(own)
                    let nested = Set(below.values.flatMap { $0 }.map(\.id))
                    BoardSidebar(store: app.board, app: app, shownSessions: own, terminals: below, terminal: { AnyView(sessionRow($0)) }) { typed = $0.name; renaming = $0 }
                    let ended = store.ended()
                    ForEach(store.grouped, id: \.project) { group in
                        let sessions = group.sessions.filter { s in !nested.contains(s.id) && !ended.contains { $0.id == s.id } }
                        if !sessions.isEmpty {
                            title(group.project == "shells" ? "terminals" : group.project)
                            ForEach(sessions) { sessionRow($0) }
                        }
                    }
                    if !ended.isEmpty {
                        Button { showsEnded.toggle() } label: {
                            title("\(showsEnded ? "▾" : "▸") Ended earlier · \(ended.count)").contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("sidebar.ended")
                        if showsEnded { ForEach(ended) { sessionRow($0) } }
                    }
                }
                .padding(.horizontal, Theme.Space.sm)
                .padding(.vertical, Theme.Space.sm)
            }
            NotificationsStrip(permissions: app.permissions)
            PresenceDivider()
            footer
        }
        .frame(minWidth: Theme.Chrome.sidebarMinWidth)
        .background(Color(Theme.sidebarGround))
        .alert("Rename", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } }), presenting: renaming) { r in
            TextField("Name", text: $typed).accessibilityIdentifier("sidebar.rename.field")
            Button("Rename") { r.commit(TabRename.requested(typed)) }
            Button("Cancel", role: .cancel) {}
        } message: { r in
            if let hint = r.hint { Text(hint) }
        }
    }

    /// An agent's terminals stand under it, as long as it has a row above.
    private func childrenByAgent(_ own: Set<String>) -> [String: [Session]] {
        var found: [String: [Session]] = [:]
        for c in app.liveChildren(of: nil) {
            guard let s = store.sessions[c.session], let a = app.board.board?.agent(c.agent), a.session.map(own.contains) != true else { continue }
            found[c.agent, default: []].append(s)
        }
        return found
    }

    private func title(_ text: String) -> some View {
        Text(text.uppercased())
            .font(Theme.TextStyle.sectionHeader)
            .tracking(0.7)
            .foregroundStyle(Color(Theme.faint))
            .padding(.horizontal, Theme.Space.sm)
            .padding(.top, Theme.Space.lg)
            .padding(.bottom, Theme.Space.xxs)
    }

    private func sessionRow(_ s: Session) -> some View {
        FleetSessionRow(session: s,
                        isSelected: app.shownChild == s.id || (app.shown == .session && store.focusedId == s.id),
                        store: store,
                        app: app,
                        onRename: { title in
                            typed = title
                            renaming = Renaming(name: typed, hint: "Leave it empty for the automatic name.") { app.rename(s.id, to: $0) }
                        })
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            HStack(spacing: Theme.Space.xs) {
                Text(store.order.isEmpty ? "FLEET" : "FLEET · \(counted(store.order.count, "session"))")
                    .font(Theme.TextStyle.sectionHeader)
                    .tracking(0.6)
                    .foregroundStyle(Color(Theme.faint))
                    .accessibilityIdentifier("sidebar.header")
                Spacer()
                if store.counts.needsYou > 0 {
                    Button { app.toggleInbox() } label: {
                        Text("Needs you · \(store.counts.needsYou)")
                            .font(Theme.TextStyle.micro.weight(.semibold))
                            .foregroundStyle(Color(Theme.amber))
                            .padding(.horizontal, Theme.Space.sm)
                            .padding(.vertical, 3)
                            .background(Color(Theme.amberWash), in: Capsule())
                            .overlay(Capsule().strokeBorder(Color(Theme.amberBorder), lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sidebar.needsYou")
                }
            }
            newMenu.controlSize(.small)
        }
        .padding(.horizontal, Theme.Space.md)
        .padding(.vertical, Theme.Space.md)
    }

    /// The + split button (SMOODEV-4111): a click is a plain shell, like ⌘N;
    /// the arrow holds the opt-in paths. No `.keyboardShortcut` here — the
    /// menu bar owns every chord, and a second ⌘N binding would fight it.
    private var newMenu: some View {
        Menu {
            Button("New Shell") { app.newShell() }
            Button("New Shell in Directory…") { app.showNewShellInDirectory() }.accessibilityIdentifier("sidebar.new.directory")
            Divider()
            Button("New Agent Session…") { app.showNewSession() }.accessibilityIdentifier("sidebar.new.agent")
            Button("Fan Out…") { app.showFanOut() }.accessibilityIdentifier("sidebar.new.fanout")
        } label: {
            Label("New shell", systemImage: "plus")
        } primaryAction: {
            app.newShell()
        }
        .menuStyle(.button)
        .buttonStyle(.bordered)
        .fixedSize()
        .help("New shell (\(app.keymap.chord(for: .newShell)?.display ?? "⌘N")) — the arrow has agent sessions and fan-out")
        .accessibilityIdentifier("sidebar.new")
    }

    private var footer: some View {
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            HStack(spacing: Theme.Space.xs) {
                Circle().fill(Color(connectionDotColor)).frame(width: 7, height: 7)
                Text(connectionText)
                    .font(Theme.TextStyle.caption.weight(.medium))
                    .foregroundStyle(Color(Theme.ink))
                    .lineLimit(1)
                    .accessibilityIdentifier("sidebar.connection")
            }
            Running(store: store, board: app.board)
        }
        .padding(.horizontal, Theme.Space.md)
        .padding(.vertical, Theme.Space.sm + 2)
    }

    private var connectionDotColor: NSColor {
        switch store.connection {
        case .connected: Theme.online
        case .connecting: Theme.faint
        case .disconnected: Theme.danger
        }
    }

    private var connectionText: String {
        switch store.connection {
        case .connected(let d): "daemon connected · \(d.machineLabel.isEmpty ? d.version : d.machineLabel)"
        case .connecting: "connecting…"
        case .disconnected(let r): "disconnected" + (r.map { " · \($0)" } ?? "")
        }
    }
}

private struct FleetSessionRow: View {
    let session: Session
    let isSelected: Bool
    @ObservedObject var store: FlowStore
    @ObservedObject var app: AppController
    let onRename: (String) -> Void
    @State private var isHovered = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let s = session
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        let isHeld = s.state == .idle && s.attention?.reason == .held
        let urgent = s.needsYou && !isHeld
        let stateText = Theme.stateLabel(s) + (s.state == .done && app.handoffs[s.id]?.pr?.number != nil ? " · PR #\(app.handoffs[s.id]!.pr!.number!)" : "")
        let tooltip = [s.title, s.reference, s.sidebarNote ?? ""].filter { !$0.isEmpty }.joined(separator: " · ")

        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            HStack(alignment: .center, spacing: Theme.Space.sm) {
                StateDot(session: s)
                Text(s.tabTitle(home: store.home))
                    .font(Theme.TextStyle.body.weight(isSelected || urgent ? .medium : .regular))
                    .foregroundStyle(Color(isSelected || urgent ? Theme.ink : Theme.muted))
                    .lineLimit(1)
                    .help(tooltip)
                    .accessibilityIdentifier("sidebar.title.\(s.id)")
                Spacer(minLength: Theme.Space.xs)
                Text(stateText)
                    .font(Theme.TextStyle.micro.weight(urgent ? .semibold : .regular))
                    .foregroundStyle(urgent ? Color(Theme.amber) : Color(Theme.faint))
                    .fixedSize()
                    .accessibilityIdentifier("sidebar.state.\(s.id)")
                if s.unread {
                    UnreadBadge()
                }
            }

            // Branch, wait timer, command detail and SSH host stay quiet until you look at this session.
            if isSelected {
                VStack(alignment: .leading, spacing: 2) {
                    if !s.reference.isEmpty || s.remote != nil {
                        HStack(spacing: Theme.Space.xs) {
                            if !s.reference.isEmpty {
                                Text(s.reference)
                                    .font(Theme.mono(.caption2))
                                    .foregroundStyle(Color(Theme.faint))
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .accessibilityIdentifier("sidebar.branch.\(s.id)")
                            }
                            if let remote = s.remote {
                                Label(remote.host, systemImage: "network")
                                    .labelStyle(.titleAndIcon)
                                    .font(Theme.TextStyle.micro)
                                    .foregroundStyle(Color(Theme.muted))
                                    .lineLimit(1)
                                    .help("Over ssh to \(remote.label). \(RemoteTarget.survivalNote)")
                                    .accessibilityIdentifier("sidebar.remote.\(s.id)")
                            }
                        }
                    }
                    if s.state == .needsYou, let since = s.attention?.since {
                        TimelineView(.periodic(from: .now, by: 30)) { context in
                            Text(Theme.waited(since, now: context.date))
                                .font(Theme.TextStyle.micro)
                                .foregroundStyle(Color(Theme.faint))
                                .accessibilityIdentifier("sidebar.waited.\(s.id)")
                        }
                    }
                    if let note = s.sidebarNote {
                        Text(note)
                            .font(Theme.TextStyle.micro)
                            .foregroundStyle(Color(Theme.muted))
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .help(note)
                            .accessibilityIdentifier("sidebar.note.\(s.id)")
                    }
                }
                .padding(.leading, 20)
            }
        }
        .padding(.horizontal, Theme.Space.sm + 2)
        .padding(.vertical, Theme.Space.xs + 1)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .background(isSelected ? Color(Theme.selection) : isHovered ? Color(Theme.hover) : .clear, in: shape)
        .overlay(shape.strokeBorder(isSelected ? Color(Theme.border) : .clear, lineWidth: 1))
        .overlay(alignment: .leading) {
            if urgent && !isSelected {
                Capsule()
                    .fill(Color(Theme.amber))
                    .frame(width: 2.5)
                    .padding(.vertical, Theme.Space.xs)
            }
        }
        .onHover { isHovered = $0 }
        .animation(Theme.transition(reduceMotion: reduceMotion), value: isHovered)
        .onTapGesture { app.focus(s.id) }
        // th-f958f2: middle-click closes the row's session out — the same
        // Close Out sheet as ⌘⌥W and the menu below, never a silent close.
        .background(FleetRowMouse { action in
            if action == .closeOut { app.showCloseOut(s.id) }
        })
        // th-fe75ca: close-out is reachable from the row itself — a running
        // session included (the engine kills it first, and the sheet says so).
        // Right-click was the only gesture that did nothing here.
        .contextMenu {
            Button("Open") { app.focus(s.id) }
            Button("Rename…") {
                onRename(s.tabTitle(home: store.home))
            }.accessibilityIdentifier("sidebar.rename.\(s.id)")
            if s.isLive {
                Button(s.remote == nil ? "Kill & Resume" : "Reconnect") { app.kill(s, resume: true) }
                Button("Kill") { app.kill(s, resume: false) }
            } else if let remote = s.remote {
                // A finished row stays finished: this is a new session there.
                Button("New Shell on \(remote.host)") { app.mainWindow?.center.newShell(on: remote) }
            }
            Divider()
            Button("Close Out…") { app.showCloseOut(s.id) }.accessibilityIdentifier("sidebar.closeOut.\(s.id)")
        }
        // No identifier on the row itself: SwiftUI would stamp it onto both Texts,
        // hiding sidebar.title.* / sidebar.state.* from XCUITest.
    }
}

/// Quiet strip shown while macOS notifications are off, dismissible for good.
private struct NotificationsStrip: View {
    @ObservedObject var permissions: Permissions
    @AppStorage("sidebar.hideNotificationsStrip") private var isDismissed = false

    var body: some View {
        if !isDismissed, let st = permissions.status[.notifications], st != .granted {
            let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                HStack(alignment: .top, spacing: Theme.Space.xs) {
                    Text("You won't hear when an agent needs you")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: Theme.Space.xxs)
                    Button { isDismissed = true } label: {
                        Image(systemName: "xmark")
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(Color(Theme.faint))
                            .frame(width: 16, height: 16)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Dismiss notifications reminder")
                }
                Button("Turn on") {
                    if st == .denied {
                        permissions.openSettings(.notifications)
                    } else {
                        permissions.request(.notifications)
                    }
                }
                .buttonStyle(PresenceSecondaryButtonStyle())
                .controlSize(.small)
            }
            .padding(Theme.Space.sm + 2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(Theme.surface), in: shape)
            .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
            .padding(.horizontal, Theme.Space.sm)
            .padding(.vertical, Theme.Space.xs)
            .accessibilityIdentifier("sidebar.notificationsStrip")
        }
    }
}

/// What everything here is doing, sessions and the projects' agents together.
struct Running: View {
    @ObservedObject var store: FlowStore
    @ObservedObject var board: BoardStore

    var body: some View {
        Text(Self.words(store.counts, agents: board.board?.agents ?? []))
            .font(Theme.TextStyle.micro)
            .monospacedDigit()
            .foregroundStyle(Color(Theme.faint))
            .accessibilityIdentifier("sidebar.running")
    }

    /// Only agents `th` runs in the background: the others may be a session
    /// that is counted already.
    static func words(_ c: (working: Int, needsYou: Int, done: Int, idle: Int), agents: [Agent]) -> String {
        let own = agents.filter { $0.isLive && $0.hasTerminal }
        let asking = own.filter(\.needsYou).count
        let working = own.filter { $0.isWorking && !$0.needsYou }.count
        let all = [(c.needsYou + asking, "need you"), (c.working + working, "working"), (c.idle + own.count - asking - working, "idle"), (c.done, "done")]
        let said = all.filter { $0.0 > 0 }.map { n, what in "\(n) \(n == 1 && what == "need you" ? "needs you" : what)" }
        return said.isEmpty ? "Nothing running" : said.joined(separator: " · ")
    }
}
