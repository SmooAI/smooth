import SwiftUI

/// Connect to your Mac: scanning the code on your Mac over Tailscale is the primary
/// path. Developer mode sits quietly at the bottom.
struct ConnectSheet: View {
    @Environment(FlowEnvironment.self) private var env
    @Environment(\.dismiss) private var dismiss
    let client: FlowClient
    var notifications: NotificationStatusStore?
    var nearbyState: NearbyMacsState = .idle
    var onStartNearbySearch: () -> Void = {}
    var onPickNearbyMac: (NearbyMac) -> Void = { _ in }
    var onCancelNearby: () -> Void = {}
    var onRetryNearby: () -> Void = {}
    var onRunSetup: (() -> Void)?

    @State private var opened: [String]?
    @State private var applied = false
    @State private var showDeveloper = false

    private var pairedMacLabel: String? {
        client.currentPairing?.daemonLabel ?? client.pairings.first(where: { $0.daemonDevice == env.settings.tailnetMac?.device })?.daemonLabel
    }

    var body: some View {
        @Bindable var env = env
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
                    macSection
                    ApprovalsCard(approvals: client.approvals)
                    if let notifications {
                        notificationsSection(notifications)
                    }
                    developerSection(useMock: $env.settings.useMock, mockURL: $env.settings.mockURL)
                }
                .padding(FlowTheme.Space.lg)
            }
            .background(FlowTheme.ground.ignoresSafeArea())
            .navigationTitle("Connect")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        applied = true
                        env.persist()
                        client.reconnect()
                        dismiss()
                    }
                    .fontWeight(.semibold)
                    .foregroundStyle(FlowTheme.ink)
                    .accessibilityIdentifier("connect.done")
                }
            }
        }
        .onAppear {
            opened = opened ?? target
        }
        // A swipe-away applies changes, matching Done; unchanged, it re-dials only if offline.
        .onDisappear {
            guard !applied else { return }
            let offline = if case .offline = client.store.connection { true } else { false }
            if target != opened || offline {
                env.persist()
                client.reconnect()
            }
        }
    }

    // MARK: - Primary Path: Pair with Mac over Tailscale

    private var macSection: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            Text("Your Mac")
                .font(FlowTheme.TextStyle.sectionHeader)
                .foregroundStyle(FlowTheme.muted)
                .textCase(.uppercase)

            if !client.isPairing, !env.settings.useMock, case let .offline(why) = client.store.connection {
                Text(why)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("connect.why")
            }

            if env.settings.tailnetMac == nil && !client.isPairing {
                NearbyMacsCard(
                    state: nearbyState,
                    onStartSearch: onStartNearbySearch,
                    onPick: onPickNearbyMac,
                    onCancel: onCancelNearby,
                    onRetry: onRetryNearby
                )
            }

            FlowSurfaceCard {
                VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    if client.isPairing {
                        HStack(spacing: FlowTheme.Space.sm) {
                            AuroraSpinner()
                            Text("Connecting to \(client.pendingPairing?.link.label ?? "your Mac")…")
                                .font(FlowTheme.TextStyle.callout)
                                .foregroundStyle(FlowTheme.ink)
                        }
                    } else if let mac = env.settings.tailnetMac {
                        HStack(spacing: FlowTheme.Space.sm) {
                            Image(systemName: client.encrypted ? "lock.fill" : "lock.open")
                                .foregroundStyle(client.encrypted ? FlowTheme.online : FlowTheme.muted)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(pairedMacLabel ?? mac.device)
                                    .font(FlowTheme.TextStyle.cardTitle)
                                    .foregroundStyle(FlowTheme.ink)
                                Text(client.store.connection == .connected ? "Connected · encrypted" : "Paired over Tailscale")
                                    .font(FlowTheme.TextStyle.caption)
                                    .foregroundStyle(client.store.connection == .connected ? FlowTheme.online : FlowTheme.muted)
                            }
                            Spacer()
                        }
                        Text("Tailscale must be on, on both devices.")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                    } else {
                        VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
                            Text("On your Mac: Settings, Phones, Pair a phone.")
                                .font(FlowTheme.TextStyle.callout.weight(.medium))
                                .foregroundStyle(FlowTheme.ink)
                            Text("Tailscale must be on, on both devices.")
                                .font(FlowTheme.TextStyle.caption)
                                .foregroundStyle(FlowTheme.muted)
                        }
                    }

                    NavigationLink {
                        PairSheet(client: client)
                    } label: {
                        HStack(spacing: FlowTheme.Space.sm) {
                            Image(systemName: "qrcode.viewfinder")
                            Text(env.settings.tailnetMac == nil ? "Scan the code" : "Manage paired Macs")
                        }
                    }
                    .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                    .accessibilityIdentifier("connect.pair")

                    if let p = client.currentPairing, env.settings.tailnetMac == nil {
                        Label(
                            client.encrypted ? "Encrypted with \(p.daemonLabel)" : "Paired with \(p.daemonLabel) — opening…",
                            systemImage: client.encrypted ? "lock.fill" : "lock.open"
                        )
                        .font(FlowTheme.TextStyle.caption)
                        .foregroundStyle(client.encrypted ? FlowTheme.online : FlowTheme.muted)
                    }
                }
            }
        }
    }

    // MARK: - Notifications

    private func notificationsSection(_ notifications: NotificationStatusStore) -> some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            Text("Notifications")
                .font(FlowTheme.TextStyle.sectionHeader)
                .foregroundStyle(FlowTheme.muted)
                .textCase(.uppercase)

            FlowSurfaceCard {
                VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                    HStack(spacing: FlowTheme.Space.sm) {
                        Image(systemName: notifications.isAllowed ? "bell.badge.fill" : "bell.slash")
                            .foregroundStyle(notifications.isAllowed ? FlowTheme.online : FlowTheme.muted)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(notifications.isAllowed ? "Notifications are on" : "Notifications are off")
                                .font(FlowTheme.TextStyle.cardTitle)
                                .foregroundStyle(FlowTheme.ink)
                            Text("Alerts arrive when an agent pauses or asks a question.")
                                .font(FlowTheme.TextStyle.caption)
                                .foregroundStyle(FlowTheme.muted)
                        }
                        Spacer()
                    }

                    HStack(spacing: FlowTheme.Space.sm) {
                        if notifications.isAllowed {
                            Button(notifications.testSent ? "Sent" : "Send me one") {
                                Task { await notifications.sendSampleNotification() }
                            }
                            .buttonStyle(FlowSecondaryButtonStyle())
                        } else {
                            Button(notifications.isDenied ? "Open Settings" : "Turn on") {
                                if notifications.isDenied {
                                    notifications.openSettings()
                                } else {
                                    Task { await notifications.requestAuthorization() }
                                }
                            }
                            .buttonStyle(FlowSecondaryButtonStyle())
                        }

                        if let onRunSetup {
                            Button("Run setup") {
                                dismiss()
                                onRunSetup()
                            }
                            .buttonStyle(FlowSecondaryButtonStyle())
                        }
                        Spacer(minLength: 0)
                    }
                }
            }
        }
    }

    // MARK: - Developer

    private func developerSection(useMock: Binding<Bool>, mockURL: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            DisclosureGroup(isExpanded: $showDeveloper) {
                devModeCard(useMock: useMock, mockURL: mockURL)
                    .padding(.top, FlowTheme.Space.sm)
            } label: {
                Text("Developer")
                    .font(FlowTheme.TextStyle.sectionHeader)
                    .foregroundStyle(FlowTheme.muted)
                    .textCase(.uppercase)
                    .frame(minHeight: FlowTheme.touchTarget, alignment: .leading)
            }
            .tint(FlowTheme.muted)
        }
    }

    private func devModeCard(useMock: Binding<Bool>, mockURL: Binding<String>) -> some View {
        FlowSurfaceCard {
            VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                Toggle("Use mock server", isOn: useMock)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.ink)
                    .tint(FlowTheme.ink)
                    .accessibilityIdentifier("connect.useMock")

                TextField("ws://host:8787/ws", text: mockURL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .font(FlowTheme.monoBody)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(FlowTheme.Space.sm + 2)
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                    .accessibilityIdentifier("connect.mockURL")

                Text("Local mock server (`node server.mjs`)")
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.muted)
            }
        }
    }

    private var target: [String] { [String(env.settings.useMock), env.settings.mockURL] }
}
