import SwiftUI
import UserNotifications

/// SmoothFlow — the phone companion for SmoothFlow on your Mac.
@main
struct SmoothFlowApp: App {
    @State private var env = FlowEnvironment()
    @State private var client: FlowClient?
    @State private var finder: MacFinder?
    @State private var notifications = NotificationStatusStore()
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    var body: some Scene {
        WindowGroup {
            Group {
                if let client, let finder {
                    RootView(client: client, notifications: notifications, finder: finder)
                } else {
                    FlowTheme.ground.ignoresSafeArea()
                }
            }
            .environment(env)
            .task {
                guard client == nil else { return }
                let client = FlowClient(env: env)
                self.client = client
                finder = MacFinder(deviceId: { env.settings.deviceId }, onLink: client.beginPairing)
                client.reconnect()
            }
            .onOpenURL { url in
                if let id = FlowDeepLink.sessionId(from: url) { env.pendingSessionId = id }
                if let link = PairingDeepLink.link(from: url) { env.pendingPairingLink = link }
                if let link = try? PhoneApproval.Link(url.absoluteString) { env.pendingApprovalLink = link }
            }
        }
    }
}

/// Home as the root; Session, Project, and Agent views push onto the native NavigationStack.
struct RootView: View {
    @Environment(FlowEnvironment.self) private var env
    @Environment(\.scenePhase) private var scenePhase
    let client: FlowClient
    let notifications: NotificationStatusStore
    /// Where a message to Big Smooth goes. While nothing answers it (SMOODEV-4309) this is
    /// nil and the dot isn't shown, so nobody writes to someone who can't hear them.
    var onBigSmoothSend: ((String) -> Void)?
    let finder: MacFinder

    @State private var path: [HomeRoute] = []
    @State private var showConnect = false
    @State private var showBigSmooth = false
    @State private var showSetup = false
    @State private var pairingLink: PairingLink?
    @State private var approvalLink: PhoneApproval.Link?

    private var pages: some View {
        NavigationStack(path: $path) {
            SessionsView(
                client: client,
                notifications: notifications,
                showConnect: $showConnect,
                onBigSmooth: openBigSmooth,
                onStarted: { path.append($0) }
            )
            .navigationDestination(for: HomeRoute.self) { route in
                switch route {
                case let .session(id):
                    SessionView(client: client, sessionId: id, onBigSmooth: openBigSmooth)
                case let .folder(root):
                    FolderView(client: client, root: root) { path.append($0) }
                case let .project(root, id):
                    ProjectView(board: client.board, root: root, projectId: id, onBigSmooth: openBigSmooth)
                case let .agent(name, terminal):
                    AgentView(board: client.board, agentName: name, client: client, onBigSmooth: openBigSmooth, startsInTerminal: terminal)
                case let .pearl(pearl):
                    ProjectView(board: client.board, root: pearl.root, projectId: pearl.id, loose: pearl, onBigSmooth: openBigSmooth)
                case .search:
                    SearchView(client: client)
                case .pearls:
                    PearlsView(board: client.board) { path.append($0) }
                }
            }
        }
    }

    /// A question that was put off.
    @ViewBuilder private var later: some View {
        if let w = client.approvals.waiting.first, client.approvals.shown == nil {
            Button { client.approvals.bringBack() } label: {
                HStack(spacing: FlowTheme.Space.sm) {
                    StateIndicator(kind: .ask)
                    Text("\(w.question.agent) wants to sign in to \(w.question.site)").lineLimit(1)
                    Spacer(minLength: 0)
                    Text("Answer").fontWeight(.semibold)
                }
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.ink)
                .padding(FlowTheme.Space.md)
                .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .padding(.horizontal, FlowTheme.Space.lg)
                .padding(.vertical, FlowTheme.Space.sm)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("signin.later")
        }
    }

    private var openBigSmooth: (() -> Void)? {
        onBigSmoothSend == nil ? nil : { showBigSmooth = true }
    }

    var body: some View {
        // Beneath the page, not over it: Home has its own buttons at the bottom.
        VStack(spacing: 0) {
            pages
            later
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        // Neutral ink chrome — coral is reserved for primary actions, teal→blue for Big Smooth alone.
        .tint(FlowTheme.ink)
        .sheet(isPresented: $showConnect) {
            ConnectSheet(
                client: client,
                notifications: notifications,
                nearbyState: finder.state,
                onStartNearbySearch: finder.start,
                onPickNearbyMac: finder.ask,
                onCancelNearby: finder.start,
                onRetryNearby: finder.start
            ) {
                showSetup = true
            }
        }
        .sheet(isPresented: $showBigSmooth) {
            if let onBigSmoothSend { BigSmoothSheet(onSend: onBigSmoothSend) }
        }
        .sheet(item: $pairingLink) { link in
            NavigationStack { PairSheet(client: client, incoming: link) }
        }
        .sheet(item: $approvalLink) { link in
            ConnectApprovals(approvals: client.approvals, link: link, isConnected: client.store.connection == .connected)
        }
        // Not over another sheet: SwiftUI would drop one of them. It comes right after.
        .sheet(item: Binding(get: { isFree ? client.approvals.shown : nil }, set: { if $0 == nil, let w = client.approvals.shown { client.approvals.putOff(w) } })) { w in
            SignInQuestion(approvals: client.approvals, waiting: w)
        }
        .task(id: Following(isOpen: scenePhase == .active && client.store.connection == .connected, key: client.approvals.mac?.blob)) {
            if scenePhase == .active, client.store.connection == .connected { await client.approvals.follow() }
        }
        .task(id: Reachable(isConnected: client.store.connection == .connected, at: env.pushToken)) { await client.registerForPush() }
        .fullScreenCover(isPresented: $showSetup) {
            SetupView(
                client: client,
                notifications: notifications,
                nearbyState: finder.state,
                onStartNearbySearch: finder.start,
                onPickNearbyMac: finder.ask,
                onCancelNearby: finder.start,
                onRetryNearby: finder.start
            ) {
                showSetup = false
            }
        }
        .task {
            if notifications.shouldPresentSetupOnLaunch {
                showSetup = true
            }
            // What opened the app comes first: iOS can take many seconds to say whether
            // notifications are allowed, and a link must not wait for that.
            consumePendingSession()
            consumePendingPairing()
            consumePendingApprovals()
            await notifications.refresh()
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active {
                Task { await notifications.refresh() }
                // Whoever looks now sees what they were about.
                UNUserNotificationCenter.current().removeAllDeliveredNotifications()
            }
        }
        // Nobody is looking at the list any more.
        .onChange(of: showConnect || showSetup) { _, looking in if !looking { finder.stop() } }
        .onChange(of: env.pendingSessionId) { _, _ in consumePendingSession() }
        .onChange(of: env.pendingMac, initial: true) { _, waits in
            guard waits else { return }
            path = []
            (showConnect, showSetup, showBigSmooth) = (false, false, false)
        }
        .onChange(of: env.pendingPairingLink) { _, _ in consumePendingPairing() }
        .onChange(of: env.pendingApprovalLink) { _, _ in consumePendingApprovals() }
        .onChange(of: client.store.connection, initial: true) { _, state in
            if !showSetup, case .offline = state, !env.settings.useMock, env.settings.tailnetMac == nil {
                showConnect = true
            }
        }
    }

    private struct Reachable: Equatable {
        var isConnected: Bool
        var at: String?
    }

    private struct Following: Equatable {
        var isOpen: Bool
        var key: Data?
    }

    private var isFree: Bool { !showConnect && !showBigSmooth && !showSetup && pairingLink == nil && approvalLink == nil }

    private func consumePendingApprovals() {
        guard let link = env.pendingApprovalLink else { return }
        showConnect = false
        showSetup = false
        pairingLink = nil
        approvalLink = link
        env.pendingApprovalLink = nil
    }

    private func consumePendingSession() {
        guard let id = env.pendingSessionId else { return }
        path = [.session(id)]
        env.pendingSessionId = nil
    }

    private func consumePendingPairing() {
        guard let link = env.pendingPairingLink else { return }
        showConnect = false
        showSetup = false
        pairingLink = link
        env.pendingPairingLink = nil
    }
}

extension PhoneApproval.Link: Identifiable {
    var id: Data { secret }
}

extension PairingLink: Identifiable {
    public var id: String { pairingId }
}
