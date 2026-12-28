import AppKit
import Combine
import os
import UserNotifications

/// One `flow.close` the shell sent (th-883ce9).
struct CloseRequest: Equatable {
    var sessionId: String
    var closePearl: Bool
    var removeWorktree: Bool
    var force: Bool
}

/// The engine said no (dirty / unmerged worktree): what was asked, and why not.
struct CloseRefusal: Equatable {
    var request: CloseRequest
    var message: String
}

/// The coordinator: wires store ↔ client ↔ surfaces ↔ windows ↔ notifications.
/// Holds no session facts of its own — those live in `FlowStore`, fed by frames.
@MainActor
final class AppController: NSObject, ObservableObject, UNUserNotificationCenterDelegate {
    let store = FlowStore()
    /// Projects and the agents `th` runs on them.
    let board = BoardStore()
    private(set) lazy var boardActions = BoardActions(store: board, open: { [weak self] in self?.open($0) }, showNew: { [weak self] in self?.startNew(in: $0) },
                                                         showFolder: { [weak self] in self?.showBoard(.folder($0)) }, openShell: { [weak self] in self?.mainWindow?.center.newShell(in: $0) })
    let daemon = DaemonManager()
    /// The live keyboard map (Settings ▸ Keyboard + ~/.smooth/smoothflow/keybindings.toml).
    let keymap = KeymapStore()
    let permissions = Permissions()
    let login = LoginItem()
    private(set) lazy var client = FlowClient(store: store)

    /// Opens the search over everything; the menus own it.
    var search: () -> Void = {}

    @Published private(set) var handoffs: [String: Handoff] = [:]
    /// Every harness incl. hidden (Settings ▸ Harnesses); the pickers read
    /// `store.harnesses` (visible only) instead.
    @Published private(set) var allHarnesses: [HarnessInfo] = []
    @Published var thOutput: String?
    /// Settings ▸ Phones (th-d98fde): the paired phones, the QR on screen, and
    /// what the last scan produced.
    @Published private(set) var pairedPhones: PairingsList?
    /// Tailscale is being asked right now / why it said no.
    @Published private(set) var isSharingWithPhones = false
    @Published private(set) var tailnetRefusal: TailnetRefusal?
    @Published private(set) var pendingPairing: PairingBegin?
    @Published private(set) var pairingMessage: String?
    private var pairingPoll: Task<Void, Never>?
    /// th-883ce9: `flow.close` in flight, keyed by the `seq` the frame carried,
    /// and the engine's refusal per session (the card shows it with "Force close").
    private var pendingCloses: [Int: CloseRequest] = [:]
    @Published private(set) var closeRefusals: [String: CloseRefusal] = [:]
    /// th-fe75ca: sessions whose close was started somewhere with no card to
    /// land a refusal on (the sidebar menu, Session ▸ Close Out…). The engine's
    /// reason gets its own sheet instead of disappearing into the rail.
    private var announceRefusals: Set<String> = []
    private var nextSeq = 1
    /// th-26f5b9: diff requests and actions in flight, by `seq` → session id,
    /// so an engine refusal (`stale`, `blocked`) lands in the Diff tab.
    private var pendingDiffs: [Int: String] = [:]
    var notifySettings = NotifySettings.load()

    private(set) var surfaces: [String: TerminalSurfaceView] = [:]
    /// One connection per agent on screen, however many tabs come and go.
    private var agentTerminals: [String: AgentTerminal] = [:]
    /// What the window shows; the center says so when it changes.
    @Published private(set) var shown: Shown = .session
    /// The agent's terminal the keyboard is in, on a tab of agents.
    @Published private(set) var shownChild: String?
    /// Terminals split off from an agent: session → agent. Kept across
    /// relaunches, as the terminals are.
    @Published private(set) var children: [String: String] = UserDefaults.standard.dictionary(forKey: AppController.childrenKey) as? [String: String] ?? [:]
    static let childrenKey = "agentTerminals"

    enum Shown: Equatable {
        case home, pearls, new
        case folder(String)
        case team(BoardPlace)
        case agent(String)
        case session
    }
    /// nil until `start()` (an inert test host never creates it).
    private(set) var mainWindow: MainWindowController!
    private var inboxWindow: InboxWindowController?
    private var settingsWindow: SettingsWindowController?
    private var subscriptions: Set<AnyCancellable> = []
    /// SMOODEV-4127: ⌘N → first byte on screen, per stage, for shells this
    /// app asked for (`log stream --predicate 'category == "latency"'`).
    private let latency = Logger(subsystem: "ai.smoo.smoothflow", category: "latency")
    private var shellStarted: [String: ContinuousClock.Instant] = [:]

    static let onboardedKey = "onboarded"

    // MARK: lifecycle

    /// Whether this process should bring the fleet up at all (th-dccc80).
    ///
    /// The unit-test bundle is hosted INSIDE the app (`TEST_HOST`), so every
    /// `xcodebuild test` ran the real `applicationDidFinishLaunching`: in spawn
    /// mode that meant `tmux -L smoothflow kill-server` and a `smooth-daemon`
    /// child against the developer's real HOME — stray daemons, and before
    /// #546 a rewritten `~/.smooth/daemon.addr`. Under XCTest the app stays
    /// inert unless a test opts in with `SMOOTHFLOW_TEST_START=1`. The XCUITest
    /// lane is unaffected: the app under test is a separate process with none
    /// of the XCTest variables.
    nonisolated static func shouldStart(env: [String: String]) -> Bool {
        if env["SMOOTHFLOW_TEST_START"] == "1" { return true }
        return ["XCTestConfigurationFilePath", "XCTestBundlePath", "XCTestSessionIdentifier"].allSatisfy { env[$0] == nil }
    }

    /// True once `start()` ran; `shutdown()` is a no-op before that, so an
    /// inert test host never touches tmux or a daemon on the way out.
    private(set) var started = false

    func start() {
        started = true
        mainWindow = MainWindowController(app: self)
        mainWindow.showWindow(nil)
        mainWindow.window?.makeKeyAndOrderFront(nil)

        UNUserNotificationCenter.current().delegate = self
        AttentionNotifier.registerCategories()
        permissions.refresh()
        // A UI test must not take the socket of the app the person has open.
        if ProcessInfo.processInfo.environment["SMOOTHFLOW_UI_TEST"] != "1" { permissions.helper.start() }

        client.onEffects = { [weak self] effects in self?.handle(effects) }
        store.$focusedId.removeDuplicates().sink { [weak self] id in
            guard let self, let id else { return }
            // The fleet picks a session by itself; it must not cover a project.
            if self.shown == .session { self.mainWindow.center.showSession(id) }
            self.mainWindow.center.refreshHeaders()
            self.prewarmNextShell()
            // The packet's HEAD/branch decide Diff and PR for this session (th-68d10a).
            Task { await self.loadHandoff(for: id) }
        }.store(in: &subscriptions)
        $handoffs.receive(on: DispatchQueue.main).sink { [weak self] _ in self?.mainWindow.center.refreshTabGate() }.store(in: &subscriptions)
        store.$harnesses.receive(on: DispatchQueue.main).sink { [weak self] _ in self?.mainWindow.center.refreshTabGate() }.store(in: &subscriptions)
        // @Published fires on willSet; hop once so the headers read the new value.
        store.$sessions.receive(on: DispatchQueue.main).sink { [weak self] live in
            guard let self else { return }
            self.mainWindow.center.refreshHeaders()
            self.mainWindow.center.sessionsChanged()
            self.pruneCloses(live)
        }.store(in: &subscriptions)
        daemon.onRestart = { [weak self] ep in self?.client.connect(to: ep) }

        board.address = { [weak self] in self?.client.address }
        // @Published fires on willSet, as above.
        board.$board.receive(on: DispatchQueue.main).sink { [weak self] now in
            self?.tellNews(now)
            self?.mainWindow.center.boardChanged()
            self?.updateBadge()
        }.store(in: &subscriptions)

        connect()
        board.start { [weak self] in self?.mainWindow.window?.occlusionState.contains(.visible) == true }

        if !UserDefaults.standard.bool(forKey: Self.onboardedKey) {
            UserDefaults.standard.set(true, forKey: Self.onboardedKey)
            mainWindow.contentViewController?.presentSheet { dismiss in OnboardingView(permissions: self.permissions, daemon: self.daemon, login: self.login, dismiss: dismiss) }
        } else if ProcessInfo.processInfo.environment["SMOOTHFLOW_UI_TEST"] != "1" {
            // Set up before this existed.
            Task { await login.decide(true) }
        }
    }

    private func connect() {
        switch DaemonAddress.resolve(env: ProcessInfo.processInfo.environment, setting: UserDefaults.standard.string(forKey: DaemonAddress.defaultsKey)) {
        case var .external(ep):
            daemon.stop()
            let file = try? String(contentsOf: FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".smooth/operator-token"), encoding: .utf8)
            ep.token = DaemonAddress.token(env: ProcessInfo.processInfo.environment, tokenFile: file)
            client.connect(to: ep)
        case .spawn:
            if UserDefaults.standard.object(forKey: "tmuxOwnedByApp") as? Bool ?? true { daemon.startTmuxServer() }
            if let ep = daemon.start() { client.connect(to: ep) } else { store.connection = .disconnected(reason: daemon.status) }
        }
    }

    func restartConnection() {
        client.disconnect()
        daemon.stop()
        connect()
    }

    /// Take the fleet down with the app: disconnect, stop the child daemon
    /// (bounded — see `DaemonManager.stop`), kill the app-owned tmux server.
    /// Idempotent: `applicationShouldTerminate` runs it, and
    /// `applicationWillTerminate` runs it again for the paths that skip the
    /// former (a SIGTERM to the app, a forced logout).
    private(set) var didShutdown = false
    func shutdown() {
        guard started, !didShutdown else { return }
        didShutdown = true
        mainWindow?.center.saveLayout()
        permissions.helper.end()
        board.stop()
        keepTerminals(of: [])
        client.disconnect()
        daemon.stop()
        if UserDefaults.standard.object(forKey: "tmuxOwnedByApp") as? Bool ?? true { daemon.stopTmuxServer() }
    }

    func activated() { permissions.refresh() }

    // MARK: effects

    private func handle(_ effects: [StoreEffect]) {
        for e in effects {
            switch e {
            case let .output(id, data):
                surfaces[id]?.feed(data)
                if let t0 = shellStarted.removeValue(forKey: id) {
                    latency.info("shell \(id, privacy: .public): first output on screen \(Self.ms(since: t0), privacy: .public) ms after ⌘N")
                }
            case let .attention(s):
                if let n = AttentionNotifier.notification(for: s, settings: notifySettings) {
                    AttentionNotifier.post(n, requestId: s.attention?.requestId, sound: notifySettings.sound)
                }
                updateBadge()
            case let .finished(s):
                if let n = AttentionNotifier.notification(for: s, settings: notifySettings) {
                    AttentionNotifier.post(n, requestId: nil, sound: notifySettings.sound)
                }
                Task { await loadHandoff(for: s.id) }
            case .screen:
                break
            case .connected:
                reattachSurfaces()
                prewarmNextShell()
                Task { await board.refresh() }
            case let .relaunched(id):
                if let v = surfaces[id] { client.send(.attach(id: id, cols: v.gridSize.cols, rows: v.gridSize.rows)) }
            case let .handoff(id, h):
                handoffs[id] = h
            case let .diff(id, base, path, payload):
                mainWindow.center.diffView.receive(sessionId: id, base: base, path: path, payload)
            case let .diffResult(r):
                mainWindow.center.diffView.actionDone(r)
            case let .diffChanged(id):
                mainWindow.center.diffView.changed(sessionId: id)
            case let .error(ref, msg):
                if let ref, let sid = pendingDiffs.removeValue(forKey: ref) {
                    mainWindow.center.diffView.failed(sessionId: sid, message: msg)
                } else if let ref, let req = pendingCloses.removeValue(forKey: ref) {
                    let refusal = CloseRefusal(request: req, message: msg)
                    closeRefusals[req.sessionId] = refusal
                    if announceRefusals.contains(req.sessionId), let s = store.sessions[req.sessionId] { showCloseRefusal(s, refusal) }
                } else {
                    thOutput = msg
                }
            }
        }
        updateBadge()
    }

    /// Some sessions are on the board as well, so the counts are not added up.
    /// The board as it was last looked at for news. The first one only sets the
    /// stage: what waited before the app opened is on screen already.
    private var toldBoard: Board?

    private func tellNews(_ now: Board?) {
        guard let now else { return }
        defer { toldBoard = now }
        guard let old = toldBoard, old != now else { return }
        let stale = BoardNotification.settled(from: old, to: now)
        if !stale.isEmpty { UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: stale) }
        for n in BoardNotification.news(from: old, to: now, settings: notifySettings, sessionsWait: store.counts.needsYou > 0) {
            n.post(sound: notifySettings.sound)
        }
    }

    /// Send what was typed into a notification. When it doesn't arrive, say so
    /// the same way, and keep the text in the answer field.
    private func answer(_ name: String, _ said: String) async {
        let failed: String
        if let now = board.board, let who = now.agent(name), let root = now.job(of: who).root ?? now.repos.first?.root {
            let body = BoardStore.SendBody(root: root, to: name, body: said, about: now.job(of: who).about?.id)
            guard case let .failure(why) = await board.act("send", body) else { return }
            failed = why.text
        } else {
            failed = "\(name) is not running any more."
        }
        board.stories.drafts["answer:\(name)"] = said
        BoardNotification(id: "unsent:\(name)", title: "Your answer didn't reach \(name)", body: failed, place: .agent(name)).post(sound: notifySettings.sound)
    }

    private func updateBadge() {
        let waiting = max(store.counts.needsYou, board.board?.agents.filter(\.needsYou).count ?? 0)
        NSApp.dockTile.badgeLabel = waiting > 0 ? String(waiting) : nil
    }

    /// A close that succeeded ends in `flow.session.removed` (no effect of its
    /// own): forget the request, and any stale refusal, once the row is gone.
    private func pruneCloses(_ live: [String: Session]) {
        let pending = pendingCloses.filter { live[$0.value.sessionId] != nil }
        if pending.count != pendingCloses.count { pendingCloses = pending }
        let refusals = closeRefusals.filter { live[$0.key] != nil }
        if refusals.count != closeRefusals.count { closeRefusals = refusals }
        announceRefusals = announceRefusals.filter { live[$0] != nil }
    }

    // MARK: surfaces

    /// One surface per session, created on first focus and attached for the
    /// rest of its life (scrollback lives in the surface, not the engine).
    /// The surface for `id` if one already exists — never creates one, so a
    /// focus call cannot attach a session by accident.
    func surfaceIfLoaded(_ id: String) -> TerminalSurfaceView? { surfaces[id] }

    /// A ⌘-clicked terminal link, already judged by `TerminalLink`: a web page
    /// opens in a browser pane unless Settings says otherwise, and everything
    /// else keeps `TerminalLink.perform`'s handling.
    private func performLink(_ target: TerminalLink.Target) {
        if let center = mainWindow?.center, let url = BrowserURL.paneLink(for: target, enabled: BrowserSettings.opensTerminalLinks()) {
            center.openLink(url)
        } else {
            TerminalLink.perform(target)
        }
    }

    func surface(for id: String) -> TerminalSurfaceView {
        if let v = surfaces[id] { return v }
        let v = TerminalSurfaceView(sessionId: id, mirrorsReplies: store.sessions[id]?.hostAnswersQueries ?? false)
        // A done/dead row keeps its surface for scrollback; input and the
        // layout-driven resize must not reach the engine (it answers
        // "not running" for each, which used to land in the rail).
        v.onInput = { [weak self] data in
            guard let self, self.store.sessions[id]?.isLive == true else { return }
            self.client.send(.input(id: id, data: data))
        }
        v.onResize = { [weak self] cols, rows in
            guard let self, self.store.sessions[id]?.isLive == true else { return }
            self.client.send(.resize(id: id, cols: cols, rows: rows))
        }
        v.onFocus = { [weak self] focused in if focused { self?.markRead(id) } }
        v.opensFilesHere = { [weak self] in self?.store.sessions[id]?.remote == nil }
        v.fallbackDirectory = { [weak self] in self?.store.sessions[id]?.worktree }
        v.performLink = { [weak self] in self?.performLink($0) }
        v.onPwd = { [weak self] _ in
            self?.mainWindow?.center.refreshHeaders()
            if self?.store.focusedId == id { self?.prewarmNextShell() }
        }
        surfaces[id] = v
        if store.sessions[id]?.isLive == true {
            let g = v.gridSize
            client.send(.attach(id: id, cols: g.cols, rows: g.rows))
            if let t0 = shellStarted[id] {
                latency.info("shell \(id, privacy: .public): surface up, attach sent \(Self.ms(since: t0), privacy: .public) ms after ⌘N")
            }
        }
        return v
    }

    /// After every (re)connect the engine has no attachments for us: re-attach
    /// every surface whose session still exists and drop the rest. Also runs
    /// after a daemon restart — the tmux sessions outlive it, so the surfaces
    /// get a fresh redraw rather than a blank pane.
    private func reattachSurfaces() {
        for (id, v) in surfaces {
            guard let s = store.sessions[id] else { surfaces[id] = nil; continue }
            guard s.isLive else { continue }
            let g = v.gridSize
            client.send(.attach(id: id, cols: g.cols, rows: g.rows))
        }
    }

    // MARK: projects and their agents

    /// Everybody on a project, or one agent when that is what `place` names.
    func open(_ place: BoardPlace) {
        if case let .agent(name) = place { return open(agent: name) }
        mainWindow.center.open(place, only: nil)
    }

    /// A pearl that was searched for: where it is worked on, else its own sheet.
    func open(_ pearl: PearlsPage.Opened) {
        if let place = board.board?.place(ofPearl: pearl.id) { return open(place) }
        board.asked = pearl
        showBoard(.pearls)
    }

    /// One agent, with the whole tab to itself.
    func open(agent name: String) {
        let home = board.board?.home(of: name) ?? .agent(name)
        mainWindow.center.open(home, only: home == .agent(name) ? nil : name)
    }

    func startNew(in folder: String? = nil) {
        if let folder { boardActions.form.use(folder: folder) }
        showBoard(.new)
    }

    func showBoard(_ page: CenterViewController.Page) { mainWindow.center.show(page: page) }

    /// The center moved to something else, or the daemon did.
    func shownChanged(_ next: Shown, child: String? = nil) {
        if shown != next { shown = next }
        if shownChild != child { shownChild = child }
        mainWindow?.showBeside(next)
    }

    func keep(_ session: String, under agent: String) {
        // One that is gone for good needs no place any more.
        if !store.sessions.isEmpty { children = children.filter { store.sessions[$0.key] != nil } }
        children[session] = agent
        UserDefaults.standard.set(children, forKey: Self.childrenKey)
    }

    /// The running terminals of these agents (of any, for nil), oldest first.
    func liveChildren(of agents: Set<String>?) -> [(session: String, agent: String)] {
        store.ordered.compactMap { s in
            guard s.isLive, let agent = children[s.id], agents?.contains(agent) != false else { return nil }
            return (s.id, agent)
        }
    }

    func agentTerminal(_ name: String) -> AgentTerminal {
        if let t = agentTerminals[name] { return t }
        let t = AgentTerminal(name: name, address: { [weak self] in self?.client.address }, isRunning: { [weak self] in self?.board.board?.agent(name) != nil })
        t.surface.performLink = { [weak self] in self?.performLink($0) }
        agentTerminals[name] = t
        return t
    }

    func agentSurfaceIfLoaded(_ name: String) -> TerminalSurfaceView? { agentTerminals[name]?.surface }

    /// Hang up on everybody no tab shows any more. They keep running.
    func keepTerminals(of names: Set<String>) {
        for (name, t) in agentTerminals where !names.contains(name) {
            t.close()
            agentTerminals[name] = nil
        }
    }

    // MARK: actions (all flow frames)

    func focus(_ id: String) {
        guard store.sessions[id] != nil else { return }
        store.focusedId = id
        mainWindow.center.reveal(session: id)
        markRead(id)
        NSApp.activate(ignoringOtherApps: true)
        mainWindow.window?.makeKeyAndOrderFront(nil)
    }

    func focus(index: Int) {
        if let s = store.session(atIndex: index) { focus(s.id) }
    }

    func markRead(_ id: String) {
        guard store.sessions[id]?.unread == true else { AttentionNotifier.clear(sessionId: id); return }
        store.markReadLocally(id)
        client.send(.markRead(id: id))
        AttentionNotifier.clear(sessionId: id)
    }

    func steer(_ text: String, toAll: Bool) {
        let targets = toAll ? store.working.map(\.id) : [store.focusedId].compactMap { $0 }
        for id in targets { client.send(.send(id: id, text: text)) }
    }

    func approve(_ s: Session, _ decision: ApproveDecision) {
        guard let rid = s.attention?.requestId else { thOutput = "no request_id on \(s.id)"; return }
        client.send(.approve(id: s.id, requestId: rid, decision: decision))
        AttentionNotifier.clear(sessionId: s.id)
    }

    func kill(_ s: Session, resume: Bool) { client.send(.kill(id: s.id, resume: resume)) }

    /// ⌘⇧R (SMOODEV-4127): `nil` goes back to the automatic name. The engine
    /// broadcasts the renamed row, which retitles the tab.
    func rename(_ id: String, to name: String?) { client.send(.rename(id: id, title: name)) }

    /// SMOODEV-4127: tell the engine where the next ⌘N would open, so a shell
    /// is already sitting at a prompt there. Cheap and idempotent: the engine
    /// keeps one spare per directory.
    func prewarmNextShell() {
        let source = store.focused.flatMap { $0.isLive ? $0 : nil }
        client.send(ShellLaunch.prewarm(source: source, last: LastDirectory.load(),
                                        home: FileManager.default.homeDirectoryForCurrentUser.path))
    }

    /// th-883ce9: `flow.close` for a session — finished or live (the engine
    /// kills a running one first). Tagged with a `seq` so the engine's refusal
    /// (`flow.error.ref`) lands on THIS session as a "Force close" offer
    /// instead of in the rail's generic output: on its Inbox card, or — with
    /// `announceRefusal`, for a close started where there is no card — in a
    /// sheet of its own (th-fe75ca).
    func close(_ s: Session, closePearl: Bool, removeWorktree: Bool, force: Bool = false, announceRefusal: Bool = false) {
        let seq = nextSeq
        nextSeq += 1
        if announceRefusal { announceRefusals.insert(s.id) } else { announceRefusals.remove(s.id) }
        let req = CloseRequest(sessionId: s.id, closePearl: closePearl, removeWorktree: removeWorktree, force: force)
        pendingCloses[seq] = req
        closeRefusals[s.id] = nil
        client.send(.close(id: s.id, closePearl: closePearl, removeWorktree: removeWorktree, force: force), seq: seq)
    }

    /// Resend the refused close with `force` — the user read the reason.
    func forceClose(_ s: Session) {
        guard let r = closeRefusals[s.id] else { return }
        close(s, closePearl: r.request.closePearl, removeWorktree: r.request.removeWorktree, force: true, announceRefusal: announceRefusals.contains(s.id))
    }

    func dismissCloseRefusal(_ id: String) { closeRefusals[id] = nil }
    func newSession(_ n: NewSession) {
        LastDirectory.remember(n.worktree)
        if let host = n.remote?.host { RecentHosts.remember(host) }
        client.send(.new(n))
    }

    // MARK: shells (SMOODEV-4111)

    /// Start a plain shell — ⌘N, a split, New Shell in Directory… — and return
    /// it once the engine has made it, so the caller can put it in the pane
    /// that asked. `source` is the session whose live cwd it opens in;
    /// `picked` a directory the user chose. See `ShellLaunch.request`.
    func openShell(source: Session?, picked: String? = nil, remote: RemoteTarget? = nil) async -> Session? {
        if let host = remote?.host { RecentHosts.remember(host) }
        let req = ShellLaunch.request(source: source, picked: picked, remote: remote, last: LastDirectory.load(),
                                      home: FileManager.default.homeDirectoryForCurrentUser.path)
        let t0 = ContinuousClock.now
        do {
            let s = try await client.createSession(req)
            latency.info("shell \(s.id, privacy: .public): engine answered \(Self.ms(since: t0), privacy: .public) ms after ⌘N")
            shellStarted[s.id] = t0
            LastDirectory.remember(s.worktree)
            // Known now, not one broadcast later: the pane can host it at once.
            handle(store.apply(.session(s)))
            return s
        } catch {
            thOutput = "new shell: \(error.localizedDescription)"
            return nil
        }
    }

    private static func ms(since t0: ContinuousClock.Instant) -> Int {
        let d = ContinuousClock.now - t0
        return Int(d.components.seconds * 1000 + d.components.attoseconds / 1_000_000_000_000_000)
    }

    /// Where the program in `id`'s terminal says it is (OSC 7), if it said.
    func reportedPwd(_ id: String) -> String? { surfaces[id]?.reportedPwd }

    /// th-c103c1: the context a new session would inherit. Seeded from the
    /// focused session's worktree (you are almost always starting a second
    /// agent on the work you are looking at), else the daemon's workspace.
    @Published private(set) var inferred: InferredContext?

    /// The directory the New Session dialog infers from.
    var inferSeedCwd: String? { store.focused?.worktree }

    /// Load the inferred context for `cwd` (nil ⇒ the daemon's workspace).
    /// A failure simply leaves the dialog with no context to show.
    func loadInference(cwd: String?) async {
        inferred = try? await client.infer(cwd: cwd)
    }

    /// The directory picker's matches (th-145e6b). A failure is an empty list.
    func searchRepos(_ query: String) async -> RepoList {
        (try? await client.repos(query: query)) ?? RepoList()
    }

    func rescanRepos() async { try? await client.rescanRepos() }
    func fanoutNew(prompt: String, pearlId: String?, candidates: [FanOutCandidate]) {
        client.send(.fanoutNew(prompt: prompt, pearlId: pearlId, candidates: candidates))
    }
    func fanoutPick(fanOutId: String, winner: String) { client.send(.fanoutPick(fanOutId: fanOutId, winnerSessionId: winner)) }

    func loadAllHarnesses() async {
        if let h = try? await client.allHarnesses() { allHarnesses = h }
    }

    /// Persist a reorder / hide in the engine; the reply is the full list and
    /// the engine's `flow.harnesses` updates every picker.
    func setHarnessPrefs(order: [String]? = nil, hidden: [String]? = nil) async {
        do { allHarnesses = try await client.putHarnessPrefs(order: order, hidden: hidden) } catch { thOutput = "harness prefs: \(error.localizedDescription)" }
    }

    // ── phone pairing (th-d98fde) ────────────────────────────────────────────

    func loadPairings() async {
        do { pairedPhones = try await client.pairings() } catch { pairingMessage = "pairings: \(error.localizedDescription)" }
    }

    /// While the phones screen is open: phones can find this Mac, and may ask.
    func watchForPhones() async {
        while !Task.isCancelled {
            // Closing the window only hides it; this keeps running, the phones must not.
            if settingsWindow?.window?.isVisible == true, let list = try? await client.pairings(findable: true), list != pairedPhones {
                pairedPhones = list
            }
            try? await Task.sleep(for: .seconds(2))
        }
    }

    func answerKnock(_ knock: PhoneKnock, allow: Bool) async {
        do {
            try await client.answerKnock(knock.id, allow: allow)
            pairedPhones?.knock = nil
        } catch { pairingMessage = "Couldn't answer the phone: \(error.localizedDescription)" }
    }

    func shareWithPhones(_ on: Bool) async {
        isSharingWithPhones = true
        tailnetRefusal = nil
        do {
            try await client.shareWithPhones(on)
        } catch {
            tailnetRefusal = error as? TailnetRefusal ?? TailnetRefusal(error: error.localizedDescription)
        }
        await loadPairings()
        isSharingWithPhones = false
        // A code on screen carries the address: show one that fits.
        if pendingPairing != nil { await beginPairing() }
    }

    /// Mint a QR and poll until a phone scans it (or it expires). One at a time.
    func beginPairing() async {
        pairingPoll?.cancel()
        pairingMessage = nil
        do {
            let begin = try await client.beginPairing()
            pendingPairing = begin
            pairingPoll = Task { [weak self] in
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(1))
                    guard let self, let pending = self.pendingPairing, pending.pairingId == begin.pairingId else { return }
                    guard let poll = try? await self.client.pairingStatus(begin.pairingId) else { continue }
                    if poll.isPaired {
                        self.pairingMessage = "Paired \(poll.label ?? "phone") (\(poll.platform ?? "?"))"
                        self.pendingPairing = nil
                        await self.loadPairings()
                        return
                    }
                    if poll.isGone {
                        self.pairingMessage = "The link expired before it was scanned — show a new one."
                        self.pendingPairing = nil
                        return
                    }
                }
            }
        } catch {
            pairingMessage = "pair: \(error.localizedDescription)"
        }
    }

    func cancelPairing() {
        pairingPoll?.cancel()
        pendingPairing = nil
    }

    func revokePairing(_ device: String) async {
        do {
            _ = try await client.revokePairing(device)
            await loadPairings()
        } catch { pairingMessage = "revoke: \(error.localizedDescription)" }
    }

    func loadHandoff(for id: String) async {
        guard let h = try? await client.handoff(for: id) else { return }
        handoffs[id] = h
    }

    /// "Merge" on a finished session opens its PR — merging is a PR-review act,
    /// not something the shell does blind.
    func merge(_ s: Session) {
        if let u = handoffs[s.id]?.pr?.url, let url = URL(string: u) { NSWorkspace.shared.open(url) }
    }

    /// Pearl-rail buttons shell `th` in the worktree; output goes under the rail.
    func runTh(_ args: [String], in worktree: String) {
        guard let th = Shell.which("th") else { thOutput = "th not found"; return }
        thOutput = "$ th \(args.joined(separator: " "))…"
        Task.detached { [weak self] in
            let out = Shell.run(th, args, cwd: worktree)
            await MainActor.run { self?.thOutput = out.trimmingCharacters(in: .whitespacesAndNewlines) }
        }
    }

    // MARK: windows

    func toggleInbox() {
        if inboxWindow == nil { inboxWindow = InboxWindowController(app: self) }
        guard let w = inboxWindow?.window else { return }
        if w.isVisible { w.orderOut(nil) } else { w.makeKeyAndOrderFront(nil) }
    }

    func showSettings() {
        if settingsWindow == nil { settingsWindow = SettingsWindowController(app: self) }
        settingsWindow?.window?.makeKeyAndOrderFront(nil)
    }

    func showNewSession() {
        mainWindow.contentViewController?.presentSheet { dismiss in NewSessionSheet(app: self, dismiss: dismiss) }
    }

    /// ⌘N and the sidebar's + button: a shell in a new tab, no sheet.
    func newShell() { mainWindow?.center.newShell() }

    /// New Shell in Directory…: the repo search / Browse… field, then a shell
    /// there in a new tab. The pick becomes the next ⌘N's fallback.
    func showNewShellInDirectory() {
        mainWindow.contentViewController?.presentSheet { dismiss in
            NewShellSheet(app: self,
                          start: { dir in self.mainWindow?.center.newShell(in: dir) },
                          startRemote: { target in self.mainWindow?.center.newShell(on: target) },
                          dismiss: dismiss)
        }
    }

    /// th-fe75ca: close-out, from wherever you are — the sidebar row's context
    /// menu, Session ▸ Close Out…, or the Inbox card. A live session is closed
    /// the same way (the engine kills it first); the sheet says so.
    ///
    /// The handoff is read BEFORE the sheet goes up so branch, dirty count and
    /// pearl title are on screen the first time you see it, not a beat later.
    func showCloseOut(_ id: String) {
        Task {
            await loadHandoff(for: id)
            guard let s = store.sessions[id] else { return }
            mainWindow?.contentViewController?.presentSheet { dismiss in
                CloseSessionSheet(session: s, handoff: self.handoffs[id], onDismiss: dismiss) { closePearl, removeWorktree in
                    self.close(s, closePearl: closePearl, removeWorktree: removeWorktree, announceRefusal: true)
                }
            }
        }
    }

    /// The engine refused a close that had no card to land on: its reason,
    /// verbatim, with force offered only now — after it has been read.
    private func showCloseRefusal(_ s: Session, _ r: CloseRefusal) {
        mainWindow?.contentViewController?.presentSheet { dismiss in
            CloseRefusedSheet(session: s, refusal: r,
                              force: { dismiss(); self.forceClose(s) },
                              keep: { dismiss(); self.dismissCloseRefusal(s.id) })
        }
    }

    func showFanOut(existing: String? = nil) {
        mainWindow.contentViewController?.presentSheet { dismiss in FanOutSheet(store: self.store, app: self, existingId: existing, dismiss: dismiss) }
    }

    func showTab(_ t: CenterTab) { mainWindow.center.tab = t }

    // MARK: diff (th-26f5b9)

    /// Send a diff frame tagged with a fresh `seq`, so its `flow.error` finds
    /// the Diff tab. The engine's success replies carry the session id.
    func sendDiff(_ frame: ClientFrame, sessionId: String) {
        let seq = nextSeq
        nextSeq += 1
        pendingDiffs[seq] = sessionId
        if pendingDiffs.count > 256, let oldest = pendingDiffs.keys.min() { pendingDiffs[oldest] = nil }
        client.send(frame, seq: seq)
    }

    // MARK: notifications → focus / approve

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let info = response.notification.request.content.userInfo
        let sessionId = info[AttentionNotifier.sessionKey] as? String ?? ""
        let action = response.actionIdentifier
        if let place = (info[AttentionNotifier.placeKey] as? Data).flatMap({ try? JSONDecoder().decode(BoardPlace.self, from: $0) }) {
            if let typed = (response as? UNTextInputNotificationResponse)?.userText.trimmed, let agent = info[AttentionNotifier.agentKey] as? String {
                if !typed.isEmpty { await answer(agent, typed) }
            } else if action == UNNotificationDefaultActionIdentifier {
                await MainActor.run {
                    open(place)
                    NSApp.activate(ignoringOtherApps: true)
                    mainWindow.window?.makeKeyAndOrderFront(nil)
                }
            }
            return
        }
        await MainActor.run {
            guard let s = store.sessions[sessionId] else { return }
            switch action {
            case "allow": approve(s, .allow)
            case "deny": approve(s, .deny)
            default: focus(sessionId)
            }
        }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        [.banner, .sound, .list]
    }
}
