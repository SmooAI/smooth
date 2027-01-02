import Observation
import SwiftUI
import UIKit
import UserNotifications

/// Tracks iOS notification authorization, local preview delivery, and first-launch setup state.
@MainActor
@Observable
final class NotificationStatusStore {
    private static let setupDoneKey = "smoothflow.setup.completed"
    private static let bannerDismissedKey = "smoothflow.notifications.bannerDismissed"

    private let defaults: UserDefaults
    private(set) var status: UNAuthorizationStatus = .notDetermined
    private(set) var hasChecked = false
    private(set) var testSent = false
    var setupCompleted: Bool {
        didSet { defaults.set(setupCompleted, forKey: Self.setupDoneKey) }
    }
    var homeBannerDismissed: Bool {
        didSet { defaults.set(homeBannerDismissed, forKey: Self.bannerDismissedKey) }
    }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        setupCompleted = defaults.bool(forKey: Self.setupDoneKey)
        homeBannerDismissed = defaults.bool(forKey: Self.bannerDismissedKey)
    }

    var isAllowed: Bool {
        status == .authorized || status == .provisional || status == .ephemeral
    }

    var isDenied: Bool {
        status == .denied
    }

    var isUITest: Bool {
        ProcessInfo.processInfo.environment["SMOOTHFLOW_UI_TEST"] == "1"
    }

    var shouldPresentSetupOnLaunch: Bool {
        if ProcessInfo.processInfo.environment["SMOOTHFLOW_SHOW_SETUP"] == "1" { return true }
        if isUITest { return false }
        return !setupCompleted
    }

    var shouldShowHomeBanner: Bool {
        hasChecked && !isAllowed && !homeBannerDismissed && !isUITest
    }

    func refresh() async {
        // As on a phone that has just started, where iOS takes its time to answer.
        if isUITest, ProcessInfo.processInfo.environment["SMOOTHFLOW_SLOW_NOTIFICATIONS"] == "1" {
            try? await Task.sleep(for: .seconds(60))
        }
        let settings = await UNUserNotificationCenter.current().notificationSettings()
        status = settings.authorizationStatus
        hasChecked = true
        if isAllowed {
            UIApplication.shared.registerForRemoteNotifications()
        }
    }

    func requestAuthorization() async {
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .badge, .sound])
        await refresh()
    }

    func openSettings() {
        guard let url = URL(string: UIApplication.openSettingsURLString) else { return }
        UIApplication.shared.open(url)
    }

    func sendSampleNotification() async {
        let content = UNMutableNotificationContent()
        content.title = "Faster login · bob asks"
        content.body = "Redis or memory?"
        content.sound = .default
        let trigger = UNTimeIntervalNotificationTrigger(timeInterval: 1, repeats: false)
        let request = UNNotificationRequest(identifier: "smoothflow.setup.sample", content: content, trigger: trigger)
        try? await UNUserNotificationCenter.current().add(request)
        testSent = true
    }

    func dismissHomeBanner() {
        homeBannerDismissed = true
    }

    func finishSetup() {
        setupCompleted = true
    }
}

/// Quiet line shown on Home while notifications are off. Dismissible.
struct NotificationsOffLine: View {
    let notifications: NotificationStatusStore

    var body: some View {
        FlowSurfaceCard(padding: FlowTheme.Space.md) {
            HStack(spacing: FlowTheme.Space.sm) {
                Image(systemName: "bell.slash")
                    .font(.subheadline)
                    .foregroundStyle(FlowTheme.muted)
                    .accessibilityHidden(true)

                Text("Notifications are off")
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .frame(maxWidth: .infinity, alignment: .leading)

                Button("Turn on") {
                    if notifications.isDenied {
                        notifications.openSettings()
                    } else {
                        Task { await notifications.requestAuthorization() }
                    }
                }
                .font(FlowTheme.TextStyle.label.weight(.semibold))
                .foregroundStyle(FlowTheme.coral)
                .padding(.horizontal, FlowTheme.Space.sm)
                .frame(minHeight: FlowTheme.touchTarget)
                .buttonStyle(.plain)
                .accessibilityIdentifier("home.notifications.turnOn")

                Button { notifications.dismissHomeBanner() } label: {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(FlowTheme.faint)
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss notification reminder")
                .accessibilityIdentifier("home.notifications.dismiss")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("home.notifications.banner")
    }
}

/// First-launch setup: one step at a time, one sentence of why in plain words,
/// one primary button, always skippable.
struct SetupView: View {
    @Environment(FlowEnvironment.self) private var env
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let client: FlowClient
    let notifications: NotificationStatusStore
    var nearbyState: NearbyMacsState = .idle
    var onStartNearbySearch: () -> Void = {}
    var onPickNearbyMac: (NearbyMac) -> Void = { _ in }
    var onCancelNearby: () -> Void = {}
    var onRetryNearby: () -> Void = {}
    let onFinish: () -> Void

    @State private var step: Step = .notifications
    @State private var showPair = false
    @State private var showConnect = false

    enum Step: Int, CaseIterable {
        case notifications = 0
        case connect = 1
    }

    private var macConnected: Bool {
        env.settings.tailnetMac != nil || client.store.connection == .connected
    }

    var body: some View {
        VStack(spacing: 0) {
            topBar
            Spacer(minLength: FlowTheme.Space.md)
            Group {
                switch step {
                case .notifications:
                    notificationsStep
                case .connect:
                    connectStep
                }
            }
            .padding(.horizontal, FlowTheme.Space.xl)
            Spacer(minLength: FlowTheme.Space.xl)
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        .task { await notifications.refresh() }
        .onChange(of: scenePhase) { _, phase in
            // Returning from iOS Settings updates the step automatically.
            if phase == .active {
                Task { await notifications.refresh() }
            }
        }
        .sheet(isPresented: $showPair) {
            NavigationStack {
                PairSheet(client: client)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Close") { showPair = false }
                                .foregroundStyle(FlowTheme.muted)
                        }
                    }
            }
        }
        .sheet(isPresented: $showConnect) {
            ConnectSheet(
                client: client,
                notifications: notifications,
                nearbyState: nearbyState,
                onStartNearbySearch: onStartNearbySearch,
                onPickNearbyMac: onPickNearbyMac,
                onCancelNearby: onCancelNearby,
                onRetryNearby: onRetryNearby
            )
        }
        .onChange(of: client.store.connection) { _, state in
            if state == .connected && showPair {
                showPair = false
            }
        }
    }

    // MARK: - Top Bar

    private var topBar: some View {
        HStack {
            HStack(spacing: FlowTheme.Space.xs) {
                ForEach(Step.allCases, id: \.rawValue) { item in
                    Capsule()
                        .fill(item == step ? FlowTheme.ink : FlowTheme.borderStrong)
                        .frame(width: item == step ? 24 : 8, height: 5)
                        .animation(FlowTheme.transition(reduceMotion: reduceMotion), value: step)
                }
            }
            .accessibilityHidden(true)

            Spacer()

            Button("Skip") {
                if step == .notifications {
                    withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) {
                        step = .connect
                    }
                } else {
                    notifications.finishSetup()
                    onFinish()
                }
            }
            .font(FlowTheme.TextStyle.callout)
            .foregroundStyle(FlowTheme.muted)
            .frame(minWidth: FlowTheme.touchTarget, minHeight: FlowTheme.touchTarget)
            .buttonStyle(.plain)
            .accessibilityIdentifier("setup.skip")
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.top, FlowTheme.Space.sm)
    }

    // MARK: - Step 1: Notifications

    private var notificationsStep: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.xl) {
            notificationPreview

            VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                Text("Know when an agent needs you")
                    .font(FlowTheme.TextStyle.pageTitle)
                    .foregroundStyle(FlowTheme.ink)
                Text("SmoothFlow only alerts you when an agent pauses for approval or asks a question.")
                    .font(FlowTheme.TextStyle.body)
                    .foregroundStyle(FlowTheme.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if notifications.isAllowed {
                VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    HStack(spacing: FlowTheme.Space.sm) {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(FlowTheme.online)
                        Text("Notifications are on")
                            .font(FlowTheme.TextStyle.cardTitle)
                            .foregroundStyle(FlowTheme.ink)
                    }

                    Button {
                        Task { await notifications.sendSampleNotification() }
                    } label: {
                        Text(notifications.testSent ? "Sent — check the top of your screen" : "Send me one")
                    }
                    .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("setup.notifications.test")

                    Button("Continue") {
                        withAnimation(FlowTheme.transition(reduceMotion: reduceMotion)) {
                            step = .connect
                        }
                    }
                    .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("setup.notifications.continue")
                }
            } else if notifications.isDenied {
                VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    Button("Open Settings") {
                        notifications.openSettings()
                    }
                    .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("setup.notifications.settings")

                    Text("Turn on Allow Notifications, then come back here.")
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(FlowTheme.muted)
                }
            } else {
                Button("Allow notifications") {
                    Task { await notifications.requestAuthorization() }
                }
                .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                .accessibilityIdentifier("setup.notifications.allow")
            }
        }
    }

    /// Shows what a real SmoothFlow notification looks like on the phone.
    private var notificationPreview: some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.xl, style: .continuous)
        return VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            HStack(spacing: FlowTheme.Space.sm) {
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .fill(FlowTheme.surfaceElevated)
                    .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                    .overlay(StateIndicator(kind: .ask, size: 14))
                    .frame(width: 28, height: 28)
                VStack(alignment: .leading, spacing: 1) {
                    HStack {
                        Text("SmoothFlow")
                            .font(FlowTheme.TextStyle.caption.weight(.semibold))
                            .foregroundStyle(FlowTheme.ink)
                        Spacer()
                        Text("now")
                            .font(FlowTheme.TextStyle.micro)
                            .foregroundStyle(FlowTheme.faint)
                    }
                    Text("Faster login · bob asks")
                        .font(FlowTheme.TextStyle.label.weight(.semibold))
                        .foregroundStyle(FlowTheme.ink)
                }
            }
            Text("Redis or memory?")
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.muted)
                .padding(.leading, 36)
        }
        .padding(FlowTheme.Space.lg)
        .background(FlowTheme.surface, in: shape)
        .overlay(shape.strokeBorder(FlowTheme.amberBorder, lineWidth: 1))
        .shadow(color: Color.black.opacity(0.08), radius: 14, y: 6)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Example notification from SmoothFlow: Faster login, bob asks, Redis or memory?")
    }

    // MARK: - Step 2: Connect to your Mac

    @ViewBuilder
    private var connectStep: some View {
        if client.isPairing || macConnected {
            connectStepContent
        } else {
            ScrollView {
                connectStepContent
            }
            .scrollBounceBehavior(.basedOnSize)
        }
    }

    private var connectStepContent: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
            VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                Text("Connect to your Mac")
                    .font(FlowTheme.TextStyle.pageTitle)
                    .foregroundStyle(FlowTheme.ink)
                Text("On your Mac: Settings, Phones, Pair a phone.")
                    .font(FlowTheme.TextStyle.body)
                    .foregroundStyle(FlowTheme.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if client.isPairing {
                FlowSurfaceCard {
                    HStack(spacing: FlowTheme.Space.sm) {
                        AuroraSpinner()
                        Text("Connecting to your Mac…")
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.muted)
                    }
                }
            } else if macConnected {
                FlowSurfaceCard {
                    VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                        HStack(spacing: FlowTheme.Space.sm) {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(FlowTheme.online)
                            Text(connectedMacTitle)
                                .font(FlowTheme.TextStyle.cardTitle)
                                .foregroundStyle(FlowTheme.ink)
                        }
                        Button("Done") {
                            notifications.finishSetup()
                            onFinish()
                        }
                        .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                        .accessibilityIdentifier("setup.connect.done")
                    }
                }
            } else {
                NearbyMacsCard(
                    state: nearbyState,
                    onStartSearch: onStartNearbySearch,
                    onPick: onPickNearbyMac,
                    onCancel: onCancelNearby,
                    onRetry: onRetryNearby
                )

                FlowSurfaceCard {
                    VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                        Text("Or scan the code")
                            .font(FlowTheme.TextStyle.cardTitle)
                            .foregroundStyle(FlowTheme.ink)
                        Text("Tailscale must be on, on both devices.")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                        Button("Scan the code") {
                            showPair = true
                        }
                        .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                        .accessibilityIdentifier("setup.connect.scan")
                    }
                }

                Button("Other ways") {
                    showConnect = true
                }
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.muted)
                .frame(maxWidth: .infinity, minHeight: FlowTheme.touchTarget)
                .buttonStyle(.plain)
                .accessibilityIdentifier("setup.connect.other")
            }
        }
    }

    private var connectedMacTitle: String {
        if let label = client.currentPairing?.daemonLabel, !label.isEmpty {
            return "Connected to \(label)"
        }
        if let label = client.store.daemon?.machineLabel, !label.isEmpty {
            return "Connected to \(label)"
        }
        return "Connected to your Mac"
    }
}
