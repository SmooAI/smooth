import SwiftUI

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

    private var openBigSmooth: (() -> Void)? {
        onBigSmoothSend == nil ? nil : { showBigSmooth = true }
    }

    var body: some View {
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
            await notifications.refresh()
            if notifications.shouldPresentSetupOnLaunch {
                showSetup = true
            }
            consumePendingSession()
            consumePendingPairing()
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active {
                Task { await notifications.refresh() }
            }
        }
        // Nobody is looking at the list any more.
        .onChange(of: showConnect || showSetup) { _, looking in if !looking { finder.stop() } }
        .onChange(of: env.pendingSessionId) { _, _ in consumePendingSession() }
        .onChange(of: env.pendingPairingLink) { _, _ in consumePendingPairing() }
        .onChange(of: client.store.connection, initial: true) { _, state in
            if !showSetup, case .offline = state, !env.settings.useMock, env.settings.tailnetMac == nil {
                showConnect = true
            }
        }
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

extension PairingLink: Identifiable {
    public var id: String { pairingId }
}
