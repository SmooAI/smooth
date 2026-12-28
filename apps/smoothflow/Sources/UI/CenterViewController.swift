import AppKit
import os
import SwiftUI

enum CenterTab: Int { case terminal, diff, pr, activity }

/// Center column: tab strip (terminal / diff / PR / activity), a splittable
/// surface area, and the steer bar. Surfaces are owned by `AppController` and
/// merely hosted here. Which tabs the focused session can use is
/// `CenterTabGate` (th-68d10a): Diff/PR follow the worktree, Activity the harness.
@MainActor
final class CenterViewController: NSViewController, NSTextFieldDelegate {
    unowned let app: AppController

    private let tabs = PresenceSegmentedControl(labels: ["terminal", "diff", "PR", "activity"])
    private let pathLabel = NSTextField(labelWithString: "")
    /// Surface tabs (⌘T) over a pane tree (⌘D and friends). Never empty.
    private let tabBar = SurfaceTabBar()
    /// One pane tree per surface tab, stacked in `treeArea` with only the
    /// active one shown: switching tabs is a hide and a show, not a rebuild
    /// of split views and a re-parent of every surface (SMOODEV-4127).
    private var trees: [Int: PaneTreeView] = [:]
    private let treeArea = NSView()
    /// The active tab's tree.
    private var treeView: PaneTreeView { tree(for: activeTab?.id ?? 0) }
    private let surfaceArea = NSStackView()
    private var surfaceTabs: [SurfaceTab] = [] { didSet { layoutChanged() } }
    private var activeTabIndex = 0 { didSet { layoutChanged() } }
    private var nextTabId = 1
    /// th-26f5b9: the native review viewer (engine-computed structured diffs).
    private(set) lazy var diffView = DiffView(app: app)
    private var prHost: NSHostingView<PRView>?
    private var activityHost: NSHostingView<ActivityView>?
    private let steerField = NSTextField()
    private let steerHint = NSTextField(labelWithString: "")
    private let content = NSView()
    /// The two rows that belong to a session, not to a project.
    private var sessionRows: [NSView] = []

    /// The overview, a folder or a new project over the whole center, in place of the tabs.
    enum Page: Equatable { case home, pearls, new, folder(String) }
    private(set) var page: Page?
    private let shownPage = BoardPage.Shown()
    private lazy var pageView: NSView = {
        let v = NSHostingView(rootView: BoardPage(shown: shownPage, store: app.board, actions: app.boardActions, leave: { [weak self] in self?.show(page: .home) }))
        // The window decides how large it is, not the text in it.
        v.sizingOptions = []
        return v
    }()
    /// What the focused session can use; disabled segments, never hidden ones.
    private(set) var gate = CenterTabGate.nothingFocused

    init(app: AppController) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func loadView() {
        let root = ThemedView(fill: Theme.ground)
        root.translatesAutoresizingMaskIntoConstraints = false

        tabs.selectedSegment = 0
        tabs.setAccessibilityIdentifier("center.tabs")
        diffView.setAccessibilityIdentifier("center.diff")
        applyGate()
        pathLabel.setAccessibilityIdentifier("center.path")
        steerField.setAccessibilityIdentifier("steer.field")
        tabs.onSelect = { [weak self] i in self?.tab = CenterTab(rawValue: i) ?? .terminal }
        pathLabel.font = Theme.monoNSFont(size: 11.5)
        pathLabel.textColor = Theme.muted
        pathLabel.lineBreakMode = .byTruncatingMiddle
        // A long command is cut short; it must never make the window wider than the screen.
        pathLabel.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let top = NSStackView(views: [tabs, pathLabel])
        top.orientation = .horizontal
        top.spacing = Theme.Space.md
        top.edgeInsets = NSEdgeInsets(top: Theme.Space.sm, left: Theme.Space.md, bottom: Theme.Space.sm, right: Theme.Space.md)
        let topBar = ThemedView(fill: Theme.panelGround)
        topBar.translatesAutoresizingMaskIntoConstraints = false
        top.translatesAutoresizingMaskIntoConstraints = false
        let topHairline = ThemedView(fill: Theme.border)
        topHairline.translatesAutoresizingMaskIntoConstraints = false
        topBar.addSubview(top)
        topBar.addSubview(topHairline)
        NSLayoutConstraint.activate([
            top.leadingAnchor.constraint(equalTo: topBar.leadingAnchor), top.trailingAnchor.constraint(equalTo: topBar.trailingAnchor),
            top.topAnchor.constraint(equalTo: topBar.topAnchor), top.bottomAnchor.constraint(equalTo: topBar.bottomAnchor),
            topHairline.leadingAnchor.constraint(equalTo: topBar.leadingAnchor), topHairline.trailingAnchor.constraint(equalTo: topBar.trailingAnchor),
            topHairline.bottomAnchor.constraint(equalTo: topBar.bottomAnchor), topHairline.heightAnchor.constraint(equalToConstant: 1),
        ])

        content.translatesAutoresizingMaskIntoConstraints = false
        buildSurfaceArea()
        show(surfaceArea)

        steerField.placeholderString = "Steer the focused session…"
        steerField.delegate = self
        steerField.font = Theme.NSFontStyle.uiBody
        // The system's own field takes on the colour of the desktop picture.
        steerField.isBezeled = false
        steerField.drawsBackground = false
        steerField.focusRingType = .none
        let steerWell = ThemedView(fill: Theme.surface)
        steerWell.layer?.cornerRadius = Theme.Radius.sm
        steerWell.addSubview(steerField)
        steerField.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            steerField.leadingAnchor.constraint(equalTo: steerWell.leadingAnchor, constant: Theme.Space.sm),
            steerField.trailingAnchor.constraint(equalTo: steerWell.trailingAnchor, constant: -Theme.Space.sm),
            steerField.topAnchor.constraint(equalTo: steerWell.topAnchor, constant: 5),
            steerField.bottomAnchor.constraint(equalTo: steerWell.bottomAnchor, constant: -5),
        ])
        // The hint names whatever the keymap currently says, or it becomes the
        // one place in the app still advertising the old ⌘⇧↩.
        let focusedChord = app.keymap.chord(for: .steerFocused)?.display ?? "↵"
        let allChord = app.keymap.chord(for: .steerAll)?.display
        steerHint.stringValue = "\(focusedChord) send" + (allChord.map { " · \($0) send to all working" } ?? "")
        steerHint.font = Theme.NSFontStyle.uiMicro
        steerHint.textColor = Theme.faint
        steerHint.lineBreakMode = .byTruncatingTail
        steerHint.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let steer = NSStackView(views: [steerWell, steerHint])
        steer.orientation = .horizontal
        steer.spacing = Theme.Space.sm
        steer.edgeInsets = NSEdgeInsets(top: Theme.Space.sm, left: Theme.Space.md, bottom: Theme.Space.sm, right: Theme.Space.md)
        steerWell.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let steerBar = ThemedView(fill: Theme.panelGround)
        steerBar.translatesAutoresizingMaskIntoConstraints = false
        steer.translatesAutoresizingMaskIntoConstraints = false
        let steerHairline = ThemedView(fill: Theme.border)
        steerHairline.translatesAutoresizingMaskIntoConstraints = false
        steerBar.addSubview(steer)
        steerBar.addSubview(steerHairline)
        NSLayoutConstraint.activate([
            steer.leadingAnchor.constraint(equalTo: steerBar.leadingAnchor), steer.trailingAnchor.constraint(equalTo: steerBar.trailingAnchor),
            steer.topAnchor.constraint(equalTo: steerBar.topAnchor), steer.bottomAnchor.constraint(equalTo: steerBar.bottomAnchor),
            steerHairline.leadingAnchor.constraint(equalTo: steerBar.leadingAnchor), steerHairline.trailingAnchor.constraint(equalTo: steerBar.trailingAnchor),
            steerHairline.topAnchor.constraint(equalTo: steerBar.topAnchor), steerHairline.heightAnchor.constraint(equalToConstant: 1),
        ])

        sessionRows = [topBar, steerBar]
        let column = NSStackView(views: [topBar, content, steerBar])
        column.orientation = .vertical
        // The default leaves the content its own height once the other rows hide.
        column.distribution = .fill
        column.spacing = 0
        column.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(column)
        NSLayoutConstraint.activate([
            column.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            column.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            column.topAnchor.constraint(equalTo: root.topAnchor),
            column.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            topBar.widthAnchor.constraint(equalTo: column.widthAnchor),
            steerBar.widthAnchor.constraint(equalTo: column.widthAnchor),
            content.widthAnchor.constraint(equalTo: column.widthAnchor),
        ])
        content.setContentHuggingPriority(.defaultLow, for: .vertical)
        view = root
    }

    private func show(_ v: NSView) {
        content.subviews.forEach { $0.removeFromSuperview() }
        v.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(v)
        NSLayoutConstraint.activate([
            v.leadingAnchor.constraint(equalTo: content.leadingAnchor), v.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            v.topAnchor.constraint(equalTo: content.topAnchor), v.bottomAnchor.constraint(equalTo: content.bottomAnchor),
        ])
    }

    // MARK: tabs

    var tab: CenterTab = .terminal {
        didSet {
            // A menu chord or the inbox may ask for a tab this session can't
            // use; land on the terminal instead of an empty pane.
            let allowed = activeTab?.board == nil ? gate.resolve(tab) : .terminal
            if allowed != tab { tab = allowed }
            tabs.selectedSegment = tab.rawValue
            guard page == nil else { return }
            switch tab {
            case .terminal: show(surfaceArea)
            case .diff:
                show(diffView)
                diffView.show(session: app.store.focused)
                diffView.focusContent()
            case .pr:
                let host = NSHostingView(rootView: PRView(app: app, store: app.store))
                prHost = host
                show(host)
            case .activity:
                let host = NSHostingView(rootView: ActivityView(store: app.store, depth: gate.activity))
                activityHost = host
                show(host)
            }
        }
    }

    /// Re-derive the gate from the focused session, its handoff packet and the
    /// harness list — on focus, on a new packet, on a session update.
    func refreshTabGate() {
        let s = app.store.focused
        let next = CenterTabGate.of(session: s, packet: s.flatMap { app.handoffs[$0.id]?.handoff }, harnesses: app.store.harnesses)
        guard next != gate else { return }
        let depthChanged = next.activity != gate.activity
        gate = next
        applyGate()
        if !gate.allows(tab) {
            tab = .terminal
        } else if tab == .activity, depthChanged {
            tab = .activity
        }
    }

    private func applyGate() {
        for t in [CenterTab.diff, .pr, .activity] {
            tabs.setEnabled(gate.allows(t), forSegment: t.rawValue)
            tabs.setToolTip(gate.whyNot(t), forSegment: t.rawValue)
        }
    }

    // MARK: tabs + panes

    private func buildSurfaceArea() {
        surfaceArea.orientation = .vertical
        surfaceArea.distribution = .fill
        surfaceArea.spacing = 0
        surfaceArea.alignment = .leading
        surfaceArea.addArrangedSubview(tabBar)
        surfaceArea.addArrangedSubview(treeArea)
        treeArea.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            tabBar.widthAnchor.constraint(equalTo: surfaceArea.widthAnchor),
            treeArea.widthAnchor.constraint(equalTo: surfaceArea.widthAnchor),
        ])
        tabBar.onSelect = { [weak self] i in TabLatency.measure("click tab") { self?.selectTab(i) } }
        tabBar.onClose = { [weak self] i in TabLatency.measure("click close") { self?.closeTab(at: i) } }
        tabBar.onNew = { [weak self] in TabLatency.measure("click new") { self?.newTab() } }
        if let saved = LayoutPersistence.load(), let restored = saved.restore(firstTabId: nextTabId) {
            // SMOODEV-4238: every tab and split comes back where it was; the
            // panes fill as the engine's hello names their sessions.
            surfaceTabs = restored.tabs
            activeTabIndex = restored.active
            nextTabId += restored.tabs.count
            awaitingSessions = saved.sessionIds
        } else {
            surfaceTabs = [SurfaceTab(id: nextTabId, pane: PaneID.next())]
            nextTabId += 1
        }
        renderTabs()
    }

    // MARK: layout persistence (SMOODEV-4238)

    /// Sessions a restored pane shows that the engine has not named yet.
    private var awaitingSessions: Set<String> = []
    private var pendingSave: DispatchWorkItem?
    private var knownChildren: Set<String> = []

    /// The tabs changed: write them out soon, coalescing a burst of edits.
    private func layoutChanged() {
        pendingSave?.cancel()
        let work = DispatchWorkItem { [weak self] in self?.saveLayout() }
        pendingSave = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5, execute: work)
    }

    /// Write the layout now (quit runs this so the last edit is never lost).
    func saveLayout() {
        pendingSave?.cancel()
        pendingSave = nil
        guard !surfaceTabs.isEmpty else { return }
        LayoutPersistence.save(SavedLayout(surfaceTabs, active: activeTabIndex))
    }

    /// The fleet changed: a restored pane whose session just arrived gets its
    /// surface. Nothing to do once every restored session has been seen.
    func sessionsChanged() {
        // An agent's terminal can arrive after its agent, or be closed out.
        let children = Set(app.children.keys.filter { app.store.sessions[$0] != nil })
        if children != knownChildren {
            knownChildren = children
            boardChanged()
        }
        guard !awaitingSessions.isEmpty else { return }
        let arrived = awaitingSessions.filter { app.store.sessions[$0] != nil }
        guard !arrived.isEmpty else { return }
        awaitingSessions.subtract(arrived)
        renderTabs()
    }

    /// Tab `id`'s tree, made (hidden) the first time it is asked for.
    private func tree(for id: Int) -> PaneTreeView {
        if let v = trees[id] { return v }
        let v = PaneTreeView()
        v.isHidden = true
        v.onPaneActivated = { [weak self] pane in self?.paneActivated(pane) }
        v.onFractionChanged = { [weak self] f, a, b in
            guard let self, let i = self.surfaceTabs.firstIndex(where: { $0.id == id }) else { return }
            self.surfaceTabs[i].root = self.surfaceTabs[i].root.settingFraction(f, between: a, and: b)
        }
        v.translatesAutoresizingMaskIntoConstraints = false
        treeArea.addSubview(v)
        // Start at the area's size: the first `apply` builds its split views
        // and pushes the model's fractions, which needs a size to divide.
        v.frame = treeArea.bounds
        NSLayoutConstraint.activate([
            v.leadingAnchor.constraint(equalTo: treeArea.leadingAnchor), v.trailingAnchor.constraint(equalTo: treeArea.trailingAnchor),
            v.topAnchor.constraint(equalTo: treeArea.topAnchor), v.bottomAnchor.constraint(equalTo: treeArea.bottomAnchor),
        ])
        trees[id] = v
        return v
    }

    /// Show the active tab's tree, hide the rest, drop closed tabs' trees.
    private func showActiveTree() {
        let live = Set(surfaceTabs.map(\.id))
        for (id, v) in trees where !live.contains(id) {
            v.removeFromSuperview()
            trees.removeValue(forKey: id)
        }
        let active = treeView
        for v in trees.values where v !== active && !v.isHidden { v.isHidden = true }
        if active.isHidden { active.isHidden = false }
    }

    private var activeTab: SurfaceTab? {
        surfaceTabs.indices.contains(activeTabIndex) ? surfaceTabs[activeTabIndex] : nil
    }

    private func replaceActiveTab(_ t: SurfaceTab, relayout: Bool = true, redividing: Bool = false) {
        guard surfaceTabs.indices.contains(activeTabIndex) else { return }
        surfaceTabs[activeTabIndex] = t
        if relayout { renderTabs(redividing: redividing) }
    }

    /// Lay the active tab's tree out, re-host every pane's surface, refresh the
    /// strip. The one place the model reaches the screen.
    private func renderTabs(redividing: Bool = false) {
        guard let t = activeTab else { return }
        var stage = TabLatency.Stages()
        if t.board != nil, tab != .terminal { tab = .terminal }
        showActiveTree()
        treeView.apply(root: t.root, focused: t.focused, zoomed: t.zoomed, redividing: redividing)
        stage.mark("tree")
        for id in t.panes {
            let pane = treeView.pane(id)
            if t.board != nil, t.board?.terminals[id] == nil {
                hostAgent(t.board?.agents[id], in: pane)
            } else if let url = t.browsers[id] {
                let tabId = t.id
                pane.hostBrowser(url: url).onURLChange = { [weak self] in self?.browserNavigated(tab: tabId, pane: id, to: $0) }
            } else if let sid = t.sessions[id], app.store.sessions[sid] != nil {
                pane.host(app.surface(for: sid), id: sid)
            } else {
                pane.showEmpty(launching: launching.contains(id))
            }
        }
        stage.mark("host")
        refreshStrip()
        stage.mark("strip")
        refreshHeaders()
        stage.mark("headers")
        app.keepTerminals(of: Set(surfaceTabs.flatMap { $0.board.map { Array($0.agents.values) } ?? [] }))
        tellShown()
        if let sid = t.sessions[t.focused], app.store.focusedId != sid { app.store.focusedId = sid }
        stage.mark("focus")
        TabLatency.log.debug("renderTabs \(stage.summary, privacy: .public)")
    }

    private func refreshStrip() {
        tabBar.update(titles: surfaceTabs.map { tab in tab.title { self.app.store.sessions[$0]?.tabTitle(home: self.app.store.home) } }, active: activeTabIndex)
    }

    /// A pane took focus (click, or the surface became first responder): it is
    /// now the focused pane, and its session is the focused session.
    private func paneActivated(_ id: PaneID) {
        guard var t = activeTab, t.focused != id || t.zoomed != nil else { return }
        t.focused = id
        replaceActiveTab(t, relayout: false)
        treeView.apply(root: t.root, focused: t.focused, zoomed: t.zoomed)
        if let sid = t.sessions[id] { app.store.focusedId = sid }
        tellShown()
    }

    // MARK: tab actions

    /// ⌘T: another view over the fleet, starting on the focused session.
    /// `empty` leaves its pane for a shell that is on its way (⌘N).
    func newTab(empty: Bool = false) {
        var t = SurfaceTab(id: nextTabId, pane: PaneID.next())
        nextTabId += 1
        if !empty, let sid = app.store.focusedId { t.sessions[t.focused] = sid }
        surfaceTabs.append(t)
        activeTabIndex = surfaceTabs.count - 1
        leavePage()
        renderTabs()
        focusShownTab()
    }

    /// The session in the focused pane of the active tab, if it still exists —
    /// what a new shell inherits its directory from.
    private var focusedPaneSession: Session? {
        guard let t = activeTab, let sid = t.sessions[t.focused] else { return nil }
        return app.store.sessions[sid]
    }

    /// ⌘N (SMOODEV-4111): a plain shell in a new tab, at once — no sheet. It
    /// opens in the focused pane's current directory, else the last one you
    /// opened, else `$HOME` (`ShellLaunch.request`).
    func newShell() {
        let source = focusedPaneSession
        newTab(empty: true)
        guard let t = activeTab else { return }
        launchShell(tab: t.id, pane: t.focused, source: source, picked: nil)
    }

    /// New Shell in Directory…: the same, in `directory`.
    func newShell(in directory: String) {
        newTab(empty: true)
        guard let t = activeTab else { return }
        launchShell(tab: t.id, pane: t.focused, source: nil, picked: directory)
    }

    /// New Shell in Directory… with a host (SMOODEV-4269): over ssh, in a new tab.
    func newShell(on target: RemoteTarget) {
        newTab(empty: true)
        guard let t = activeTab else { return }
        launchShell(tab: t.id, pane: t.focused, source: nil, picked: nil, remote: target)
    }

    /// Panes waiting on a shell the engine is still starting.
    private var launching: Set<PaneID> = []

    /// Ask the engine for a shell and put it in `pane` of tab `tabId` when it
    /// arrives — by the id the engine answered with, so another client's new
    /// session can never land here instead. If the pane was closed, or
    /// filled from the sidebar meanwhile, the shell just stays in the fleet.
    private func launchShell(tab tabId: Int, pane: PaneID, source: Session?, picked: String?, remote: RemoteTarget? = nil) {
        launching.insert(pane)
        renderTabs()
        Task { [weak self] in
            guard let self else { return }
            let made = await self.app.openShell(source: source, picked: picked, remote: remote)
            self.launching.remove(pane)
            guard let i = self.surfaceTabs.firstIndex(where: { $0.id == tabId }) else { return self.renderTabs() }
            let parent = self.surfaceTabs[i].board?.terminals[pane]
            guard let made else {
                // Beside an agent there is no use for an empty pane.
                if parent != nil { self.drop(terminal: pane, fromTab: i) }
                return self.renderTabs()
            }
            guard self.surfaceTabs[i].root.contains(pane) || parent != nil, self.surfaceTabs[i].sessions[pane] == nil, self.surfaceTabs[i].browsers[pane] == nil else {
                self.renderTabs()
                return
            }
            self.surfaceTabs[i].sessions[pane] = made.id
            if let parent, !parent.isEmpty { self.app.keep(made.id, under: parent) }
            self.renderTabs()
            if i == self.activeTabIndex, self.surfaceTabs[i].focused == pane {
                self.app.store.focusedId = made.id
                self.focusActiveSurface()
            }
        }
    }

    private func drop(terminal pane: PaneID, fromTab i: Int) {
        surfaceTabs[i].board?.terminals[pane] = nil
        if let rest = surfaceTabs[i].root.removing(pane) { surfaceTabs[i].root = rest }
        sync(&surfaceTabs[i])
    }

    // MARK: browser panes (SMOODEV-4270)

    /// The browser pane the keyboard is in, if that is what is focused.
    var focusedBrowser: BrowserPaneView? {
        guard tab == .terminal, let t = activeTab, t.browsers[t.focused] != nil else { return nil }
        return treeView.pane(t.focused).browser
    }

    /// ⌘⇧L: a browser pane in the focused pane if it is empty, else beside it,
    /// with the keyboard in its URL bar.
    func openBrowser() {
        leaveBoard()
        if tab != .terminal { tab = .terminal }
        guard var t = activeTab else { return }
        t.openBrowser(url: "", busy: launching.contains(t.focused))
        replaceActiveTab(t)
        focusedBrowser?.focusLocation()
    }

    /// A web link from a terminal: into this tab's browser pane, or a new one
    /// beside the terminal. The keyboard stays in the terminal, which is where
    /// the click came from and where an agent may be waiting for an answer.
    func openLink(_ url: URL) {
        leaveBoard()
        if tab != .terminal { tab = .terminal }
        guard var t = activeTab else { return }
        let origin = t.focused
        let existing = t.panes.first { t.browsers[$0] != nil }
        let pane = existing ?? t.openBrowser(url: url.absoluteString)
        t.browsers[pane] = url.absoluteString
        t.focused = origin
        if let zoomed = t.zoomed, zoomed != pane { t.zoomed = nil }
        replaceActiveTab(t)
        if existing != nil { treeView.pane(pane).browser?.navigate(to: url) }
        focusActiveSurface()
    }

    /// The page moved on: the layout remembers it, and the strip may name it.
    private func browserNavigated(tab tabId: Int, pane: PaneID, to url: String) {
        guard let i = surfaceTabs.firstIndex(where: { $0.id == tabId }), surfaceTabs[i].browsers[pane] != nil, surfaceTabs[i].browsers[pane] != url else { return }
        surfaceTabs[i].browsers[pane] = url
        refreshStrip()
    }

    private let renamer = TabRenamePopover()

    /// ⌘⇧R (SMOODEV-4127): name the focused pane's session — the tab shows
    /// the focused pane's session, so this is the tab's name. Beeps on an
    /// empty pane.
    func renameTab() {
        guard !renamer.isShown else { return }
        if let board = activeTab?.board, page == nil, focusedPaneSession == nil, case .project = board.place {
            renamer.show(current: board.title, over: tabBar.cell(at: activeTabIndex) ?? view) { [weak self] name in
                if let name { Task { await self?.app.board.rename(board.place, to: name) } }
            }
            return
        }
        guard let t = activeTab, let s = focusedPaneSession else { NSSound.beep(); return }
        let anchor = tabBar.cell(at: activeTabIndex) ?? treeView.pane(t.focused).headerView
        renamer.show(current: s.tabTitle(home: app.store.home), over: anchor) { [weak self] name in
            self?.app.rename(s.id, to: name)
            self?.focusActiveSurface()
        }
    }

    func closeTab(at index: Int? = nil) {
        let i = index ?? activeTabIndex
        guard surfaceTabs.indices.contains(i) else { return }
        if surfaceTabs.count == 1 {
            // The last tab stays, but a project can leave it.
            guard surfaceTabs[0].board != nil else { return }
            surfaceTabs[0] = SurfaceTab(id: nextTabId, pane: PaneID.next())
            nextTabId += 1
            return renderTabs()
        }
        surfaceTabs.remove(at: i)
        activeTabIndex = min(activeTabIndex >= i ? max(activeTabIndex - 1, 0) : activeTabIndex, surfaceTabs.count - 1)
        renderTabs()
        focusShownTab()
    }

    func selectTab(_ i: Int) {
        guard surfaceTabs.indices.contains(i), i != activeTabIndex || page != nil else { return }
        leavePage()
        activeTabIndex = i
        renderTabs()
        focusShownTab()
    }

    /// The keyboard follows the tab on screen: the tab just hidden may hold
    /// the first responder, and typing would go nowhere.
    private func focusShownTab() {
        if tab == .terminal { focusActiveSurface() }
    }

    func cycleTab(by delta: Int) {
        guard surfaceTabs.count > 1 else { return selectTab(activeTabIndex) }
        let n = surfaceTabs.count
        selectTab(((activeTabIndex + delta) % n + n) % n)
    }

    // MARK: split actions

    /// ⌘⇧ + arrow (and ⌘D / ⌘⇧D): split the focused pane that way and open
    /// a NEW shell in it, in the focused pane's current directory — the
    /// engine reads it from tmux, so a `cd` in the pane carries over
    /// (SMOODEV-4111). The pane model still starts the new pane on the old
    /// session (Client Spec §5); the controller swaps in the shell.
    func split(_ direction: SplitDirection) {
        guard page == nil else { return newShell() }
        guard var t = activeTab else { return }
        let source = focusedPaneSession
        if let board = t.board {
            // Beside an agent: in its folder, and belonging to it.
            var folder = t.focusedParent.flatMap { app.board.board?.known($0)?.root }
            if folder == nil, case let .project(root, _) = board.place { folder = root }
            let fresh = t.splitTerminal(direction)
            sync(&t)
            replaceActiveTab(t)
            return launchShell(tab: t.id, pane: fresh, source: source, picked: source == nil ? folder : nil)
        }
        let fresh = t.split(direction)
        t.sessions[fresh] = nil
        replaceActiveTab(t)
        launchShell(tab: t.id, pane: fresh, source: source, picked: nil)
    }

    /// ⌘W. Terminal semantics: the focused pane goes, and the container
    /// collapses when it empties — last pane closes the tab. The last pane of
    /// the last tab empties instead of closing the window (th-96fcb7): this is
    /// a single-window fleet console, and ⌘W taking the window was never the
    /// ask. A pane holding a live session asks first, and the alert is
    /// where the two honest answers live: close the view (the session keeps
    /// running in the fleet) or end the session (it does not). See
    /// `PaneClose.decide`.
    func closeFocusedPane() {
        guard page == nil else { return selectTab(activeTabIndex) }
        guard let t = activeTab else { return }
        if t.board != nil, t.board?.terminals[t.focused] == nil { return closeAgentPane(t) }
        let scope = PaneCloseScope.of(panes: t.panes.count, tabs: surfaceTabs.count)
        let sid = t.sessions[t.focused]
        let session = sid.flatMap { app.store.sessions[$0] }
        let decision = PaneClose.decide(session: session,
                                        harnessLabel: session.map { app.store.displayName(forKind: $0.kind) } ?? "",
                                        scope: scope,
                                        shownElsewhere: sid.map { isShownElsewhere($0, than: t.focused) } ?? false,
                                        confirmEnabled: PaneCloseSettings.confirm())
        guard let prompt = decision.prompt, let session, let window = view.window else {
            return performClose(scope: scope, kill: nil)
        }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = prompt.title
        alert.informativeText = prompt.message
        alert.showsSuppressionButton = true
        alert.suppressionButton?.title = "Don’t ask again"
        alert.suppressionButton?.setAccessibilityIdentifier("pane.close.suppress")
        alert.addButton(withTitle: prompt.closeTitle)
        if let kill = prompt.killTitle { alert.addButton(withTitle: kill) }
        alert.addButton(withTitle: "Cancel")
        alert.buttons[0].setAccessibilityIdentifier("pane.close.close")
        alert.buttons[0].keyEquivalent = ""
        if prompt.killTitle != nil {
            alert.buttons[1].setAccessibilityIdentifier("pane.close.kill")
            alert.buttons[1].hasDestructiveAction = true
            alert.buttons[1].keyEquivalent = ""
        }
        // Cancel is the DEFAULT: a stray Return over this sheet must never kill
        // an agent. That is why the buttons are re-keyed rather than ordered
        // Cancel-first, which would put it on the wrong side of the sheet.
        let cancel = alert.buttons[alert.buttons.count - 1]
        cancel.setAccessibilityIdentifier("pane.close.cancel")
        cancel.keyEquivalent = "\r"
        alert.beginSheetModal(for: window) { [weak self] response in
            guard let self else { return }
            if alert.suppressionButton?.state == .on { PaneCloseSettings.setConfirm(false) }
            switch response {
            case .alertFirstButtonReturn: self.performClose(scope: scope, kill: nil)
            case .alertSecondButtonReturn where prompt.killTitle != nil: self.performClose(scope: scope, kill: session)
            default: break
            }
        }
    }

    /// Is this session on screen somewhere other than `pane` — another pane in
    /// this tab, or any pane of another tab? Then closing `pane` is closing one
    /// of several views of it, which destroys nothing.
    private func isShownElsewhere(_ sessionId: String, than pane: PaneID) -> Bool {
        for (i, t) in surfaceTabs.enumerated() {
            for p in t.panes where t.sessions[p] == sessionId {
                if i != activeTabIndex || p != pane { return true }
            }
        }
        return false
    }

    /// Remove the focused pane, taking the tab and then the window with it when
    /// they empty. `kill` ends that pane's session on the way out.
    private func performClose(scope: PaneCloseScope, kill: Session?) {
        if let kill { app.kill(kill, resume: false) }
        switch scope {
        case .pane:
            guard var t = activeTab else { return }
            _ = t.closeFocused()
            if t.board != nil { sync(&t) }
            replaceActiveTab(t)
            // A closed web view hands the keyboard to nobody.
            focusActiveSurface()
        case .tab:
            closeTab()
        case .last:
            // The fleet console has one window and no reason to lose it
            // (th-96fcb7): the last pane empties instead. The session keeps
            // running in the fleet; pick it in the sidebar to see it again.
            guard var t = activeTab else { return }
            if t.board != nil { return closeTab() }
            t.sessions[t.focused] = nil
            t.browsers[t.focused] = nil
            replaceActiveTab(t)
        }
    }

    /// Remove the focused pane with no questions — the tab-bar × and the
    /// internal callers. ⌘W goes through `closeFocusedPane`.
    func closeActivePane() {
        guard var t = activeTab else { return }
        if t.closeFocused() {
            replaceActiveTab(t)
        } else {
            closeTab()
        }
    }

    func focusPane(_ direction: SplitDirection) {
        guard var t = activeTab else { return }
        let before = t.focused
        t.focus(direction, in: treeView.bounds)
        guard t.focused != before else { return }
        replaceActiveTab(t, relayout: false)
        treeView.apply(root: t.root, focused: t.focused, zoomed: t.zoomed)
        if let sid = t.sessions[t.focused] { app.store.focusedId = sid }
        tellShown()
        focusActiveSurface()
    }

    func toggleZoom() {
        guard page == nil, var t = activeTab else { return }
        if let board = t.board, let name = t.focusedAgent, crew(of: t).count > 1 {
            // The agent with its terminals, or everybody.
            let next = board.only == nil ? name : nil
            t.board?.only = next
            t.zoomed = nil
            sync(&t)
        } else {
            t.toggleZoom()
        }
        replaceActiveTab(t)
        focusActiveSurface()
    }

    func equalizePanes() {
        guard var t = activeTab else { return }
        t.equalize()
        replaceActiveTab(t, redividing: true)
    }

    /// ⌘F. Find belongs to the terminal: elsewhere, and on an empty pane,
    /// there is no surface to search.
    func showFind() {
        focusedSurface?.startFind()
    }

    func navigateFind(forward: Bool) {
        focusedSurface?.navigateFind(forward: forward)
    }

    private var focusedSurface: TerminalSurfaceView? {
        guard page == nil, tab == .terminal, let t = activeTab else { return nil }
        if let name = t.focusedAgent { return app.agentSurfaceIfLoaded(name) }
        return t.sessions[t.focused].flatMap(app.surfaceIfLoaded)
    }

    private func focusActiveSurface() {
        if let browser = focusedBrowser {
            browser.focusContent()
            return
        }
        if let surface = focusedSurface { view.window?.makeFirstResponder(surface) }
    }

    // MARK: projects and their agents

    /// The tab of `place`, with everybody on it or only one of them.
    func open(_ place: BoardPlace, only name: String?) {
        leavePage()
        if let i = surfaceTabs.firstIndex(where: { $0.board?.place == place }) {
            activeTabIndex = i
        } else {
            let t = SurfaceTab(id: nextTabId, place: place, title: title(of: place))
            nextTabId += 1
            // A tab with nothing in it yet gives way.
            if let a = activeTab, a.board == nil, a.panes.count == 1, a.sessions.isEmpty, a.browsers.isEmpty, !launching.contains(a.focused) {
                surfaceTabs[activeTabIndex] = t
            } else {
                surfaceTabs.append(t)
                activeTabIndex = surfaceTabs.count - 1
            }
        }
        guard var t = activeTab else { return }
        t.show(only: name)
        if app.board.board != nil { sync(&t) }
        replaceActiveTab(t)
        focusShownTab()
    }

    func show(page next: Page) {
        page = next
        shownPage.page = next
        show(pageView)
        tellShown()
        view.window?.makeFirstResponder(pageView)
    }

    private func leavePage() {
        guard page != nil else { return }
        page = nil
        shownPage.page = nil
        tab = .terminal
    }

    /// Something that needs a tab of its own is coming.
    private func leaveBoard() {
        if page != nil || activeTab?.board != nil { newTab(empty: true) }
    }

    /// Who came, who left, who asks. Every project's tab keeps up, also the
    /// ones out of sight.
    func boardChanged() {
        guard app.board.board != nil else { return }
        let was = activeTab
        for (i, old) in surfaceTabs.enumerated() where old.board != nil {
            var t = old
            t.board?.title = title(of: old.board!.place)
            sync(&t)
            if t != old { surfaceTabs[i] = t }
        }
        guard let t = activeTab, t.board != nil else { return refreshStrip() }
        renderTabs()
        // The one that had the keyboard left.
        if t.focusedAgent != was?.focusedAgent, page == nil { focusActiveSurface() }
    }

    private func sync(_ t: inout SurfaceTab) {
        // A terminal that was closed out leaves no empty pane behind.
        if app.store.connection.isConnected {
            for pane in (t.board?.terminals ?? [:]).keys {
                guard let id = t.sessions[pane], app.store.sessions[id] == nil else { continue }
                t.board?.terminals[pane] = nil
                t.sessions[pane] = nil
                if let rest = t.root.removing(pane) { t.root = rest }
            }
        }
        let crew = crew(of: t)
        t.sync(crew: crew, children: app.liveChildren(of: Set(crew.map(\.name))))
    }

    private func crew(of t: SurfaceTab) -> [Agent] {
        guard let board = app.board.board, let place = t.board?.place else { return [] }
        if case let .agent(name) = place { return [board.known(name)].compactMap { $0 } }
        return board.projects.first { $0.place == place }?.crew ?? []
    }

    /// A project that is no longer on the board keeps its last name.
    private func title(of place: BoardPlace) -> String {
        if case let .agent(name) = place { return name }
        return app.board.board?.projects.first { $0.place == place }?.title
            ?? surfaceTabs.first { $0.board?.place == place }?.board?.title ?? "Project"
    }

    private func hostAgent(_ name: String?, in pane: SessionPane) {
        guard let board = app.board.board else {
            return pane.show(note: app.board.problem ?? "Loading…", header: "")
        }
        guard let name, let a = board.known(name) else {
            return pane.show(note: "Nobody is on it right now. A message in the panel on the right starts an agent.", header: "")
        }
        if a.canBeShown {
            pane.host(app.agentTerminal(name).surface, id: "agent:\(name)")
        } else {
            pane.show(note: "\(name) has closed. Resume it in the panel on the right.", header: name)
        }
        pane.onOnly = { [weak self] in
            self?.paneActivated(for: name)
            self?.toggleZoom()
        }
    }

    private func paneActivated(for name: String) {
        if let id = activeTab?.board?.agents.first(where: { $0.value == name })?.key { paneActivated(id) }
    }

    /// ⌘W on an agent's pane. The agent runs on, so there is nothing to ask.
    private func closeAgentPane(_ old: SurfaceTab) {
        var t = old
        if t.board?.only != nil, crew(of: t).count > 1 { return toggleZoom() }
        guard t.panes.count > 1, let name = t.focusedAgent else { return closeTab() }
        t.board?.only = nil
        t.board?.closed.insert(name)
        sync(&t)
        replaceActiveTab(t)
        focusActiveSurface()
    }

    /// Tell the sidebar and the rail what is on screen, and show the rows that
    /// go with it.
    private func tellShown() {
        let board = activeTab?.board
        for v in sessionRows { v.isHidden = page != nil || board != nil }
        let shown: AppController.Shown
        if let page {
            shown = switch page {
            case .home: .home
            case .pearls: .pearls
            case .new: .new
            case let .folder(root): .folder(root)
            }
        } else if let board {
            if case let .agent(name) = board.subject { shown = .agent(name) } else { shown = .team(board.place) }
        } else {
            shown = .session
        }
        app.shownChanged(shown, child: page == nil && board != nil ? activeTab.flatMap { $0.sessions[$0.focused] } : nil)
    }

    /// A terminal that belongs to an agent comes on screen beside it. False
    /// when it belongs to none that is here.
    private func reveal(child id: String) -> Bool {
        if let i = surfaceTabs.firstIndex(where: { $0.board != nil && $0.sessions.values.contains(id) }) {
            leavePage()
            activeTabIndex = i
        } else if let parent = app.children[id], app.board.board?.agent(parent) != nil {
            app.open(agent: parent)
        } else {
            return false
        }
        guard var t = activeTab, t.board != nil, let pane = t.sessions.first(where: { $0.value == id })?.key else { return false }
        if !t.panes.contains(pane) || (t.zoomed != nil && t.zoomed != pane) {
            t.show(only: nil)
            sync(&t)
        }
        t.focused = pane
        replaceActiveTab(t)
        focusShownTab()
        return true
    }

    /// The person picked this session, so it comes on screen, whatever is there.
    func reveal(session id: String) {
        if reveal(child: id) { return }
        guard page != nil || activeTab?.board != nil else { return }
        leavePage()
        if activeTab?.board != nil {
            if let i = surfaceTabs.firstIndex(where: { $0.sessions.values.contains(id) }) ?? surfaceTabs.lastIndex(where: { $0.board == nil }) {
                activeTabIndex = i
            } else {
                surfaceTabs.append(SurfaceTab(id: nextTabId, pane: PaneID.next()))
                nextTabId += 1
                activeTabIndex = surfaceTabs.count - 1
            }
        }
        guard var t = activeTab else { return }
        _ = t.place(session: id)
        replaceActiveTab(t)
        focusShownTab()
    }

    /// The focused session goes into the focused pane of the active tab.
    func showSession(_ id: String) {
        guard let s = app.store.sessions[id], var t = activeTab, t.board == nil else { return }
        // Already on screen in this tab? `place` moves the focus there instead
        // of stacking the same session into a second pane.
        guard t.place(session: id) else { return }
        replaceActiveTab(t)
        pathLabel.stringValue = "\(s.whereItRuns(reportedPwd: nil)) · \(s.argv.joined(separator: " "))"
        refreshTabGate()
        if tab == .diff {
            diffView.show(session: s)
            return
        }
        focusActiveSurface()
    }

    func refreshHeaders() {
        guard let t = activeTab else { return }
        if let board = t.board {
            for (id, name) in board.agents where t.panes.contains(id) {
                guard let a = app.board.board?.agent(name) else { continue }
                treeView.pane(id).setHeader(a, isOnly: crew(of: t).count > 1 ? board.only == name : nil)
            }
        }
        for id in t.panes {
            guard let sid = t.sessions[id], let s = app.store.sessions[sid] else { continue }
            treeView.pane(id).setHeader(s, kindLabel: app.store.displayName(forKind: s.kind))
        }
        if t.board != nil { return }
        // argv changes under a session (`claude --resume …` after a kill/resume).
        // The directory is where the terminal says it is, when it has said.
        if let s = app.store.focused { pathLabel.stringValue = "\(s.whereItRuns(reportedPwd: app.reportedPwd(s.id))) · \(s.argv.joined(separator: " "))" }
        refreshTabGate()
    }

    func focusSteer() { view.window?.makeFirstResponder(steerField) }

    // MARK: steer

    func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        guard selector == #selector(NSResponder.insertNewline(_:)) else { return false }
        let all = NSApp.currentEvent?.modifierFlags.contains(.shift) == true
        let text = steerField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return true }
        app.steer(text, toAll: all)
        steerField.stringValue = ""
        return true
    }

    func steerAll() {
        let text = steerField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { focusSteer(); return }
        app.steer(text, toAll: true)
        steerField.stringValue = ""
    }
}

/// Static vector state glyph for AppKit pane headers, matching `StateIndicator`.
@MainActor
private final class PaneIndicatorView: NSView {
    private let shape = CAShapeLayer()
    var kind: Theme.Indicator = .quiet { didSet { redraw() } }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        shape.contentsScale = NSScreen.main?.backingScaleFactor ?? 2
        layer?.addSublayer(shape)
        redraw()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        redraw()
    }

    override func layout() {
        super.layout()
        shape.frame = bounds
        redraw()
    }

    private func redraw() {
        let tint = Theme.cgColor(Theme.indicatorColor(kind), for: self)
        shape.lineCap = .round
        shape.lineJoin = .round
        switch kind {
        case .ask:
            let p = CGMutablePath()
            p.move(to: CGPoint(x: 6, y: 1.5))
            p.addLine(to: CGPoint(x: 10.5, y: 6))
            p.addLine(to: CGPoint(x: 6, y: 10.5))
            p.addLine(to: CGPoint(x: 1.5, y: 6))
            p.closeSubpath()
            shape.path = p
            shape.fillColor = tint
            shape.strokeColor = nil
            shape.lineWidth = 0
        case .on:
            shape.path = CGPath(ellipseIn: CGRect(x: 2.25, y: 2.25, width: 7.5, height: 7.5), transform: nil)
            shape.fillColor = tint
            shape.strokeColor = nil
            shape.lineWidth = 0
        case .quiet:
            shape.path = CGPath(ellipseIn: CGRect(x: 2.5, y: 2.5, width: 7, height: 7), transform: nil)
            shape.fillColor = nil
            shape.strokeColor = tint
            shape.lineWidth = 1.5
        case .done:
            let p = CGMutablePath()
            p.move(to: CGPoint(x: 2.5, y: 6.2))
            p.addLine(to: CGPoint(x: 5.0, y: 3.5))
            p.addLine(to: CGPoint(x: 9.8, y: 8.5))
            shape.path = p
            shape.fillColor = nil
            shape.strokeColor = tint
            shape.lineWidth = 1.6
        case .dead:
            let p = CGMutablePath()
            p.move(to: CGPoint(x: 3, y: 3))
            p.addLine(to: CGPoint(x: 9, y: 9))
            p.move(to: CGPoint(x: 9, y: 3))
            p.addLine(to: CGPoint(x: 3, y: 9))
            shape.path = p
            shape.fillColor = nil
            shape.strokeColor = tint
            shape.lineWidth = 1.5
        }
    }
}

/// One split pane: a header line + the hosted terminal surface, or a browser.
/// The browser lives and dies with its pane, which `PaneTreeView` keeps across
/// a relayout, so a split or a zoom never reloads the page.
@MainActor
final class SessionPane: NSView {
    private(set) var sessionId: String?
    var onActivate: (() -> Void)?
    private let headerBar = NSView()
    private let focusBar = NSView()
    private let headerHairline = NSView()
    private let header = NSTextField(labelWithString: "")
    /// Where ⌘⇧R's popover points when the tab strip is hidden.
    var headerView: NSView { header }
    private let indicator = PaneIndicatorView()
    private var hosted: NSView?
    private(set) var browser: BrowserPaneView?
    /// "Only this" or "Show all", on an agent's pane that has company.
    var onOnly: (() -> Void)?
    private let onlyPill = NSView()
    private let onlyButton = NSButton(title: "", target: nil, action: nil)
    private let note = NSTextField(wrappingLabelWithString: "")
    private var isFocusedPane = false

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        headerBar.wantsLayer = true
        headerBar.translatesAutoresizingMaskIntoConstraints = false
        focusBar.wantsLayer = true
        focusBar.translatesAutoresizingMaskIntoConstraints = false
        headerHairline.wantsLayer = true
        headerHairline.translatesAutoresizingMaskIntoConstraints = false

        header.font = Theme.NSFontStyle.uiSmall
        header.setAccessibilityIdentifier("pane.header")
        header.textColor = Theme.muted
        header.lineBreakMode = .byTruncatingTail
        header.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        header.translatesAutoresizingMaskIntoConstraints = false

        indicator.translatesAutoresizingMaskIntoConstraints = false

        onlyPill.wantsLayer = true
        onlyPill.layer?.cornerRadius = Theme.Radius.sm
        onlyPill.layer?.borderWidth = 1
        onlyPill.isHidden = true
        onlyPill.translatesAutoresizingMaskIntoConstraints = false

        onlyButton.isBordered = false
        onlyButton.font = Theme.NSFontStyle.uiMicro
        onlyButton.contentTintColor = Theme.muted
        onlyButton.target = self
        onlyButton.action = #selector(only)
        onlyButton.setAccessibilityIdentifier("pane.only")
        onlyButton.translatesAutoresizingMaskIntoConstraints = false
        onlyPill.addSubview(onlyButton)

        note.font = Theme.NSFontStyle.uiBody
        note.textColor = Theme.muted
        note.alignment = .center
        note.isHidden = true
        note.setAccessibilityIdentifier("pane.note")
        note.translatesAutoresizingMaskIntoConstraints = false

        [focusBar, indicator, header, onlyPill, headerHairline].forEach(headerBar.addSubview)
        [headerBar, note].forEach(addSubview)
        NSLayoutConstraint.activate([
            headerBar.leadingAnchor.constraint(equalTo: leadingAnchor),
            headerBar.trailingAnchor.constraint(equalTo: trailingAnchor),
            headerBar.topAnchor.constraint(equalTo: topAnchor),
            headerBar.heightAnchor.constraint(equalToConstant: Theme.Chrome.paneHeaderHeight),

            focusBar.leadingAnchor.constraint(equalTo: headerBar.leadingAnchor),
            focusBar.trailingAnchor.constraint(equalTo: headerBar.trailingAnchor),
            focusBar.topAnchor.constraint(equalTo: headerBar.topAnchor),
            focusBar.heightAnchor.constraint(equalToConstant: 2),

            headerHairline.leadingAnchor.constraint(equalTo: headerBar.leadingAnchor),
            headerHairline.trailingAnchor.constraint(equalTo: headerBar.trailingAnchor),
            headerHairline.bottomAnchor.constraint(equalTo: headerBar.bottomAnchor),
            headerHairline.heightAnchor.constraint(equalToConstant: 1),

            indicator.leadingAnchor.constraint(equalTo: headerBar.leadingAnchor, constant: Theme.Space.md),
            indicator.centerYAnchor.constraint(equalTo: headerBar.centerYAnchor),
            indicator.widthAnchor.constraint(equalToConstant: 12),
            indicator.heightAnchor.constraint(equalToConstant: 12),

            header.leadingAnchor.constraint(equalTo: indicator.trailingAnchor, constant: Theme.Space.xs),
            header.centerYAnchor.constraint(equalTo: headerBar.centerYAnchor),
            header.trailingAnchor.constraint(lessThanOrEqualTo: onlyPill.leadingAnchor, constant: -Theme.Space.sm),

            onlyPill.trailingAnchor.constraint(equalTo: headerBar.trailingAnchor, constant: -Theme.Space.md),
            onlyPill.centerYAnchor.constraint(equalTo: headerBar.centerYAnchor),
            onlyPill.heightAnchor.constraint(equalToConstant: 20),

            onlyButton.leadingAnchor.constraint(equalTo: onlyPill.leadingAnchor, constant: Theme.Space.sm),
            onlyButton.trailingAnchor.constraint(equalTo: onlyPill.trailingAnchor, constant: -Theme.Space.sm),
            onlyButton.centerYAnchor.constraint(equalTo: onlyPill.centerYAnchor),

            note.centerXAnchor.constraint(equalTo: centerXAnchor), note.centerYAnchor.constraint(equalTo: centerYAnchor),
            note.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor, constant: -40), note.widthAnchor.constraint(lessThanOrEqualToConstant: 360),
        ])
        applyAppearance()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyAppearance()
    }

    private func applyAppearance() {
        layer?.backgroundColor = Theme.cgColor(Theme.ground, for: self)
        // Focus reads from the lifted header, top accent bar, and crisp title — no hard box border around the terminal.
        headerBar.layer?.backgroundColor = Theme.cgColor(isFocusedPane ? Theme.surface : Theme.sidebarGround, for: self)
        focusBar.layer?.backgroundColor = isFocusedPane ? Theme.cgColor(Theme.borderFocused, for: self) : NSColor.clear.cgColor
        headerHairline.layer?.backgroundColor = Theme.cgColor(Theme.border, for: self)
        header.font = isFocusedPane ? Theme.NSFontStyle.uiSmallSemibold : Theme.NSFontStyle.uiSmall
        header.textColor = isFocusedPane ? Theme.ink : Theme.muted
        onlyPill.layer?.backgroundColor = Theme.cgColor(isFocusedPane ? Theme.surfaceElevated : Theme.surface, for: self)
        onlyPill.layer?.borderColor = Theme.cgColor(Theme.border, for: self)
        onlyButton.contentTintColor = isFocusedPane ? Theme.ink : Theme.muted
    }

    func host(_ view: TerminalSurfaceView, id: String) {
        // A session shown in two tabs has one surface: the other tab's pane
        // may have taken it since, so "already here" means its superview.
        guard sessionId != id || hosted !== view || view.superview !== self else { return }
        dropBrowser()
        note.isHidden = true
        sessionId = id
        if let old = hosted, old !== view, old.superview === self { old.removeFromSuperview() }
        hosted = view
        view.translatesAutoresizingMaskIntoConstraints = false
        addSubview(view)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: leadingAnchor), view.trailingAnchor.constraint(equalTo: trailingAnchor),
            view.topAnchor.constraint(equalTo: headerBar.bottomAnchor), view.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
        view.onHostFocus = { [weak self] in self?.onActivate?() }
    }

    /// Show the browser pane, made on first ask with `url` as its first page.
    /// Afterwards the page belongs to the browser: navigate through it. It has
    /// its own bar, so it takes the header's line too.
    @discardableResult
    func hostBrowser(url: String) -> BrowserPaneView {
        if let browser { return browser }
        if let old = hosted, old.superview === self { old.removeFromSuperview() }
        hosted = nil
        sessionId = nil
        headerBar.isHidden = true
        let view = BrowserPaneView(url: url)
        view.onActivate = { [weak self] in self?.onActivate?() }
        view.translatesAutoresizingMaskIntoConstraints = false
        addSubview(view)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: leadingAnchor), view.trailingAnchor.constraint(equalTo: trailingAnchor),
            view.topAnchor.constraint(equalTo: topAnchor), view.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
        browser = view
        return view
    }

    @objc private func only() { onOnly?() }

    func setHeader(_ a: Agent, isOnly: Bool?) {
        header.stringValue = "\(a.name) · \(a.runsOn) · \(a.doing)"
        indicator.kind = a.needsYou ? .ask : a.isWorking ? .on : .quiet
        onlyPill.isHidden = isOnly == nil
        onlyButton.title = isOnly == true ? "Show all" : "Only this"
    }

    /// Words in place of a terminal.
    func show(note text: String, header title: String) {
        showEmpty()
        header.stringValue = title
        onlyPill.isHidden = true
        note.stringValue = text
        note.isHidden = false
    }

    private func dropBrowser() {
        browser?.removeFromSuperview()
        browser = nil
        headerBar.isHidden = false
    }

    func setHeader(_ s: Session, kindLabel: String) {
        header.stringValue = [s.tabTitle, kindLabel, Theme.stateLabel(s), s.pearlId ?? ""].filter { !$0.isEmpty }.joined(separator: " · ")
        indicator.kind = Theme.indicator(for: s)
    }

    /// A pane with nothing in it yet: a shell on its way (`launching`), or
    /// an emptied pane waiting for you to pick a session.
    func showEmpty(launching: Bool = false) {
        dropBrowser()
        note.isHidden = true
        header.stringValue = launching ? "starting shell…" : "empty · pick a session in the sidebar"
        indicator.kind = .quiet
        guard sessionId != nil || hosted != nil else { return }
        sessionId = nil
        if hosted?.superview === self { hosted?.removeFromSuperview() }
        hosted = nil
    }

    /// Which pane the keyboard is in: warm lifted header and subtle stone border.
    func setFocused(_ focused: Bool) {
        isFocusedPane = focused
        applyAppearance()
        setAccessibilityIdentifier(focused ? "pane.focused" : "pane")
    }
}

struct PRView: View {
    @ObservedObject var app: AppController
    @ObservedObject var store: FlowStore

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let s = store.focused {
                let pr = app.handoffs[s.id]?.pr
                if let pr, let n = pr.number {
                    Text("PR #\(n)").font(.title2.bold())
                    if let ci = pr.ci { Text("CI: \(ci)").font(.body) }
                    if let u = pr.url, let url = URL(string: u) {
                        Link(u, destination: url).font(Theme.mono(.body))
                        Button("Merge (opens PR)") { app.merge(s) }
                    }
                } else {
                    let branch = CenterTabGate.usableBranch(app.handoffs[s.id]?.handoff?.branch ?? s.branch)
                    Text("No PR for this branch yet").font(.title2.bold()).accessibilityIdentifier("center.pr.empty")
                    Text("It shows up here once `gh` finds a PR for \(branch.map { "`\($0)`" } ?? "this branch").")
                        .font(.caption).foregroundStyle(Color(Theme.muted))
                }
            } else {
                Text("No session focused")
            }
            Spacer()
        }
        .padding(Theme.Space.xl)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Color(Theme.ground))
        .task(id: store.focusedId) { if let id = store.focusedId { await app.loadHandoff(for: id) } }
    }
}

/// The focused session's `flow.event` lines, newest at the bottom. Quiet by
/// design: time and kind recede, the text carries it, and amber appears only
/// on the events that mean Big Smooth needs you.
struct ActivityView: View {
    @ObservedObject var store: FlowStore
    /// `thin` for a harness read off the screen (th-68d10a).
    var depth: ActivityDepth = .full

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                if depth == .thin {
                    Text("This harness is read off the screen (state.source = scrape), so Activity has supervision events only.")
                        .font(.caption).foregroundStyle(Color(Theme.faint)).padding(.horizontal, 14).padding(.top, 10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("center.activity.thin")
                }
                if let id = store.focusedId {
                    let events = store.events[id] ?? []
                    if events.isEmpty {
                        Text("No activity yet · the engine sends `flow.event` as hooks and supervision fire")
                            .font(.caption).foregroundStyle(Color(Theme.muted)).padding(20)
                    } else {
                        LazyVStack(alignment: .leading, spacing: 4) {
                            ForEach(events) { e in row(e).id(e.id) }
                        }
                        .padding(14)
                        .onChange(of: events.count) { _, _ in if let last = events.last { proxy.scrollTo(last.id, anchor: .bottom) } }
                        .onAppear { if let last = events.last { proxy.scrollTo(last.id, anchor: .bottom) } }
                    }
                } else {
                    Text("No session focused").foregroundStyle(Color(Theme.muted)).padding(20)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Color(Theme.ground))
    }

    private func row(_ e: FlowEvent) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text(Self.clock(e.at)).font(Theme.mono(.caption)).foregroundStyle(Color(Theme.faint)).frame(width: 58, alignment: .trailing)
            Text(e.kind).font(Theme.mono(.caption)).foregroundStyle(e.needsYou ? Color(Theme.amber) : Color(Theme.muted)).frame(width: 96, alignment: .leading)
            Text(e.text).font(.caption).textSelection(.enabled).lineLimit(4)
        }
    }

    /// `HH:mm:ss` local, or the raw text when it is not a timestamp.
    static func clock(_ iso: String) -> String {
        guard let d = ISO8601DateFormatter.flexible.date(from: iso) else { return String(iso.prefix(8)) }
        return clockFormatter.string(from: d)
    }

    private static let clockFormatter: DateFormatter = { let f = DateFormatter(); f.dateFormat = "HH:mm:ss"; return f }()
}

enum Shell {
    /// Blocking helper for short local commands (git, th). Not for agents — those are the engine's.
    static func run(_ exe: String, _ args: [String], cwd: String?) -> String {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: exe)
        p.arguments = args
        if let cwd, !cwd.isEmpty { p.currentDirectoryURL = URL(fileURLWithPath: cwd) }
        var env = ProcessInfo.processInfo.environment
        env["PATH"] = "\(FileManager.default.homeDirectoryForCurrentUser.path)/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
        p.environment = env
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = pipe
        do { try p.run() } catch { return "failed to run \(exe): \(error.localizedDescription)" }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        return String(data: data, encoding: .utf8) ?? ""
    }

    static func which(_ name: String) -> String? {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        return ["\(home)/.cargo/bin/\(name)", "/opt/homebrew/bin/\(name)", "/usr/local/bin/\(name)", "/usr/bin/\(name)"]
            .first { FileManager.default.isExecutableFile(atPath: $0) }
    }
}
