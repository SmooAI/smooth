import SwiftUI

/// Left rail: every session grouped by project, state dot + unread badge.
struct FleetSidebar: View {
    @ObservedObject var store: FlowStore
    @ObservedObject var app: AppController
    @State private var renaming: Renaming?
    @State private var typed = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            List(selection: Binding(get: { app.shown == .session ? store.focusedId : nil }, set: { if let id = $0 { app.focus(id) } })) {
                BoardSidebar(store: app.board, app: app) { typed = $0.name; renaming = $0 }
                ForEach(store.grouped, id: \.project) { group in
                    Section(group.project) {
                        ForEach(group.sessions) { s in
                            row(s).tag(s.id)
                        }
                    }
                }
            }
            .listStyle(.sidebar)
            footer
        }
        .frame(minWidth: 220)
        .alert("Rename", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } }), presenting: renaming) { r in
            TextField("Name", text: $typed).accessibilityIdentifier("sidebar.rename.field")
            Button("Rename") { r.commit(TabRename.requested(typed)) }
            Button("Cancel", role: .cancel) {}
        } message: { r in
            if let hint = r.hint { Text(hint) }
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(store.order.isEmpty ? "FLEET" : "FLEET · \(counted(store.order.count, "session"))").font(.caption).foregroundStyle(Color(Theme.muted)).accessibilityIdentifier("sidebar.header")
                Spacer()
                if store.counts.needsYou > 0 {
                    Button { app.toggleInbox() } label: {
                        Text("Needs you · \(store.counts.needsYou)").font(.caption.bold())
                            .padding(.horizontal, 8).padding(.vertical, 3)
                            .background(Color(Theme.amberWash)).foregroundStyle(Color(Theme.amber)).clipShape(Capsule())
                    }.buttonStyle(.plain).accessibilityIdentifier("sidebar.needsYou")
                }
            }
            newMenu.controlSize(.small)
        }
        .padding(12)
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

    private func row(_ s: Session) -> some View {
        HStack(spacing: 8) {
            StateDot(session: s)
            VStack(alignment: .leading, spacing: 1) {
                Text(s.tabTitle(home: store.home)).lineLimit(1).help(s.title).accessibilityIdentifier("sidebar.title.\(s.id)")
                HStack(spacing: 6) {
                    Text(Theme.stateLabel(s) + (s.state == .done && app.handoffs[s.id]?.pr?.number != nil ? " · PR #\(app.handoffs[s.id]!.pr!.number!)" : ""))
                        .font(.caption).foregroundStyle(s.needsYou ? Color(Theme.amber) : Color(Theme.muted))
                        .fixedSize()
                        .accessibilityIdentifier("sidebar.state.\(s.id)")
                    if !s.reference.isEmpty {
                        Text(s.reference).font(Theme.mono(.caption2)).foregroundStyle(Color(Theme.faint)).lineLimit(1).truncationMode(.middle)
                            .accessibilityIdentifier("sidebar.branch.\(s.id)")
                    }
                }
                if s.state == .needsYou, let since = s.attention?.since {
                    TimelineView(.periodic(from: .now, by: 30)) { context in
                        Text(Theme.waited(since, now: context.date))
                            .font(.caption2).foregroundStyle(Color(Theme.faint))
                            .accessibilityIdentifier("sidebar.waited.\(s.id)")
                    }
                }
                if let note = s.sidebarNote {
                    Text(note).font(.caption2).foregroundStyle(Color(Theme.muted)).lineLimit(1).truncationMode(.tail)
                        .help(note)
                        .accessibilityIdentifier("sidebar.note.\(s.id)")
                }
            }
            Spacer()
            if let remote = s.remote {
                Label(remote.host, systemImage: "network")
                    .labelStyle(.titleAndIcon)
                    .font(.caption2)
                    .foregroundStyle(Color(Theme.muted))
                    .lineLimit(1)
                    .help("Over ssh to \(remote.label). \(RemoteTarget.survivalNote)")
                    .accessibilityIdentifier("sidebar.remote.\(s.id)")
            }
            if s.unread { UnreadBadge() }
        }
        .padding(.vertical, 2)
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
                typed = s.tabTitle(home: store.home)
                renaming = Renaming(name: typed, hint: "Leave it empty for the automatic name.") { app.rename(s.id, to: $0) }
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

    private var footer: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 6) {
                Circle().fill(store.connection.isConnected ? Color(Theme.teal) : Color(.systemRed)).frame(width: 7, height: 7)
                Text(connectionText).font(.caption).accessibilityIdentifier("sidebar.connection")
            }
            Running(store: store, board: app.board)
        }
        .padding(12)
    }

    private var connectionText: String {
        switch store.connection {
        case .connected(let d): "daemon connected · \(d.machineLabel.isEmpty ? d.version : d.machineLabel)"
        case .connecting: "connecting…"
        case .disconnected(let r): "disconnected" + (r.map { " · \($0)" } ?? "")
        }
    }
}

/// What everything here is doing, sessions and the projects' agents together.
struct Running: View {
    @ObservedObject var store: FlowStore
    @ObservedObject var board: BoardStore

    var body: some View {
        Text(Self.words(store.counts, agents: board.board?.agents ?? []))
            .font(.caption2).foregroundStyle(Color(Theme.muted)).accessibilityIdentifier("sidebar.running")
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
