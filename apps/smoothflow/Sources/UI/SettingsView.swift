import AppKit
import SwiftUI

/// ⌘, — Permissions (live TCC status + asks), Attention (per-reason toggles),
/// Harnesses (order + hide, th-0f6126), Terminal (the bundled Nerd Font, size,
/// ligatures — th-bcd819), Keyboard (every shortcut, recorded here or edited in
/// ~/.smooth/smoothflow/keybindings.toml — th-27baa4), Phones (QR pairing for end-to-end encrypted relay
/// frames, th-d98fde), Daemon (child vs LaunchAgent, address override).
struct SettingsView: View {
    @ObservedObject var app: AppController
    @ObservedObject var permissions: Permissions
    @ObservedObject var daemon: DaemonManager
    @State private var notify = NotifySettings.load()
    @State private var addr = UserDefaults.standard.string(forKey: DaemonAddress.defaultsKey) ?? ""
    @State private var binary = UserDefaults.standard.string(forKey: DaemonAddress.binaryDefaultsKey) ?? ""
    @State private var mode: DaemonManager.Mode = .child

    var body: some View {
        // Each pane is an AX container (`children: .contain`) so its identifier
        // names the pane and the buttons inside keep their own — without it the
        // macOS 26 runner stamped `settings.pane.<x>` on EVERY child and
        // `settings.phones.pair` never existed (th-2ecc1c).
        TabView {
            ScrollView { PermissionsPane(permissions: permissions, daemon: daemon).padding(Theme.Space.md) }
                .accessibilityElement(children: .contain).accessibilityIdentifier("settings.pane.permissions").tabItem { Text("Permissions") }
            attention.accessibilityElement(children: .contain).accessibilityIdentifier("settings.pane.attention").tabItem { Text("Attention") }
            HarnessesPane(app: app).accessibilityElement(children: .contain).accessibilityIdentifier("settings.pane.harnesses").tabItem { Text("Harnesses") }
            TerminalPane().accessibilityElement(children: .contain).accessibilityIdentifier("settings.pane.terminal").tabItem { Text("Terminal") }
            KeyboardPane(keymap: app.keymap).tabItem { Text("Keyboard") }
            PhonesPane(app: app).accessibilityElement(children: .contain).accessibilityIdentifier("settings.pane.phones").tabItem { Text("Phones") }
            daemonPane.accessibilityElement(children: .contain).accessibilityIdentifier("settings.pane.daemon").tabItem { Text("Daemon") }
        }
        .classicTabs()
        .padding(Theme.Space.lg)
        .frame(width: 640, height: 490)
        .background(Color(Theme.ground))
        .onAppear { mode = daemon.mode; permissions.refresh() }
    }

    private var attention: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        return ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.md) {
                Text("Every attention behavior is a setting. A notification carries the session id; clicking it focuses the session.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)

                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    Toggle("Permission requests", isOn: $notify.permission)
                    PresenceDivider()
                    Toggle("Questions", isOn: $notify.question)
                    PresenceDivider()
                    Toggle("Usage limits (with resume time)", isOn: $notify.usageLimit)
                    PresenceDivider()
                    Toggle("Crashes", isOn: $notify.crashed)
                    PresenceDivider()
                    Toggle("Sessions held by another process", isOn: $notify.held)
                    PresenceDivider()
                    Toggle("Finished sessions", isOn: $notify.finished)
                    PresenceDivider()
                    Toggle("Play a sound", isOn: $notify.sound)
                }
                .toggleStyle(.checkbox)
                .font(Theme.TextStyle.body)
                .foregroundStyle(Color(Theme.ink))
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.surface), in: cardShape)
                .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
            }
            .padding(Theme.Space.md)
        }
        .onChange(of: notify) { _, n in n.save(); app.notifySettings = n }
    }

    private var daemonPane: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        let fieldShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.md) {
                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    Picker("Launch smooth-daemon as", selection: $mode) {
                        Text("Child of this app (default)").tag(DaemonManager.Mode.child)
                        Text("LaunchAgent inside the bundle (SMAppService)").tag(DaemonManager.Mode.launchAgent).disabled(!daemon.launchAgentAvailable)
                    }
                    .onChange(of: mode) { _, m in daemon.mode = m }
                    if !daemon.launchAgentAvailable {
                        Text("LaunchAgent mode needs the daemon bundled in SmoothFlow.app (release builds).")
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.muted))
                    }
                    PresenceDivider()
                    LabeledContent("Status", value: daemon.status)
                        .font(Theme.TextStyle.callout)
                        .accessibilityIdentifier("settings.daemon.status")
                    LabeledContent("Binary", value: daemon.binary ?? "not found")
                        .font(Theme.TextStyle.callout)
                    LabeledContent("Endpoint", value: daemon.endpoint?.description ?? "—")
                        .font(Theme.TextStyle.callout)
                }
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.surface), in: cardShape)
                .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))

                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    TextField("Connect to an external daemon instead (host:port) — dev/mock only", text: $addr)
                        .textFieldStyle(.plain)
                        .font(Theme.mono(.callout))
                        .foregroundStyle(Color(Theme.ink))
                        .padding(.horizontal, Theme.Space.md)
                        .padding(.vertical, Theme.Space.sm)
                        .background(Color(Theme.fieldGround), in: fieldShape)
                        .overlay(fieldShape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
                        .onSubmit { UserDefaults.standard.set(addr, forKey: DaemonAddress.defaultsKey); app.restartConnection() }
                    TextField("Launch this smooth-daemon binary instead of the bundled one — dev only", text: $binary)
                        .textFieldStyle(.plain)
                        .font(Theme.mono(.callout))
                        .foregroundStyle(Color(Theme.ink))
                        .padding(.horizontal, Theme.Space.md)
                        .padding(.vertical, Theme.Space.sm)
                        .background(Color(Theme.fieldGround), in: fieldShape)
                        .overlay(fieldShape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
                        .onSubmit { UserDefaults.standard.set(binary, forKey: DaemonAddress.binaryDefaultsKey); app.restartConnection() }
                    Text("Never rely on a daemon started from a terminal: macOS attributes its TCC prompts to that terminal and denies them silently.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Restart daemon") { app.restartConnection() }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                }
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.surface), in: cardShape)
                .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
            }
            .padding(Theme.Space.md)
        }
    }
}

/// Settings ▸ Harnesses: the engine's full list (hidden ones too), reordered
/// with ▲/▼ and hidden with a toggle — every change is a PUT to the engine,
/// and the engine's `flow.harnesses` then updates every picker and phone.
struct HarnessesPane: View {
    @ObservedObject var app: AppController

    private var order: [String] { app.allHarnesses.map(\.name) }
    private var hidden: [String] { app.allHarnesses.filter(\.hidden).map(\.name) }

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.md) {
                Text("The order here is the order in every picker — New session, fan-out candidates, the phones. Hidden harnesses keep their manifest and come back with one toggle. `th harness add` installs a new one.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
                if app.allHarnesses.isEmpty {
                    Text("No harness list yet — connect to the engine.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.faint))
                        .padding(Theme.Space.md)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color(Theme.surface), in: cardShape)
                        .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
                }
                ForEach(Array(app.allHarnesses.enumerated()), id: \.element.id) { i, h in
                    HStack(spacing: Theme.Space.sm) {
                        StateIndicator(kind: h.installed ? .on : .quiet)
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: Theme.Space.xs) {
                                Text(h.displayName)
                                    .font(Theme.TextStyle.cardTitle)
                                    .foregroundStyle(Color(h.hidden ? Theme.muted : Theme.ink))
                                Text(h.stateSource)
                                    .font(Theme.mono(.caption))
                                    .foregroundStyle(Color(Theme.faint))
                                Text(h.origin)
                                    .font(Theme.TextStyle.micro)
                                    .foregroundStyle(Color(Theme.faint))
                            }
                            Text(h.binaryPath ?? h.reason ?? "")
                                .font(Theme.mono(.caption))
                                .foregroundStyle(Color(Theme.muted))
                                .lineLimit(1)
                        }
                        Spacer()
                        Button("▲") { move(i, -1) }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .disabled(i == 0)
                        Button("▼") { move(i, 1) }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .disabled(i == app.allHarnesses.count - 1)
                        Toggle("Shown", isOn: Binding(get: { !h.hidden }, set: { _ in toggle(h.name) }))
                            .toggleStyle(.switch)
                            .labelsHidden()
                    }
                    .controlSize(.small)
                    .padding(Theme.Space.md)
                    .background(Color(Theme.surface), in: cardShape)
                    .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
                }
            }
            .padding(Theme.Space.md)
        }
        .task { await app.loadAllHarnesses() }
    }

    private func move(_ i: Int, _ delta: Int) {
        let next = HarnessOrdering.moved(order, at: i, by: delta)
        guard next != order else { return }
        Task { await app.setHarnessPrefs(order: next) }
    }

    private func toggle(_ name: String) {
        Task { await app.setHarnessPrefs(hidden: HarnessOrdering.toggled(hidden, name)) }
    }
}

/// Settings ▸ Terminal (th-bcd819): which font the panes use. Every change is
/// saved and pushed to the open surfaces at once (`GhosttyRuntime.reloadConfig`).
/// Precedence lives in `TerminalFont`: a choice here → the user's Ghostty
/// config → the bundled JetBrainsMono Nerd Font.
struct TerminalPane: View {
    @State private var settings = TerminalSettings.load()
    /// Mirrors `PaneCloseSettings` so the toggle redraws — the value itself
    /// lives in UserDefaults, because the alert writes it too.
    @State private var confirmClosePane = PaneCloseSettings.confirm()
    @State private var opensLinksInPane = BrowserSettings.opensTerminalLinks()
    @State private var families = TerminalFont.availableFamilies()
    private let userKeys = TerminalFont.readUserConfigKeys()

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        let sampleShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.md) {
                Text("Panes use JetBrainsMono Nerd Font, shipped with the app, unless your Ghostty config or a choice here says otherwise. The same face is used for the app's own monospace text.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)

                VStack(alignment: .leading, spacing: Theme.Space.md) {
                    Picker("Font", selection: family) {
                        Text(userKeys.contains("font-family") ? "Ghostty config (font-family)" : "Bundled · \(TerminalFont.bundledFamily)").tag("")
                        ForEach(families, id: \.self) { Text($0).tag($0) }
                    }
                    .accessibilityIdentifier("settings.terminal.family")
                    HStack(spacing: Theme.Space.md) {
                        Stepper(value: size, in: TerminalFont.sizeRange, step: 1) {
                            Text("Size  \(Int(settings.size ?? TerminalFont.defaultSize)) pt")
                                .font(Theme.TextStyle.body)
                                .monospacedDigit()
                        }
                        .accessibilityIdentifier("settings.terminal.size")
                        Button("Default size") { settings.size = nil; apply() }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .controlSize(.small)
                            .disabled(settings.size == nil)
                    }
                    Toggle("Ligatures", isOn: ligatures)
                        .toggleStyle(.checkbox)
                        .accessibilityIdentifier("settings.terminal.ligatures")
                    if userKeys.contains("font-family"), settings.family == nil {
                        Text("Your Ghostty config sets font-family, so the panes follow it. Pick a font above to override just SmoothFlow.")
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.muted))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.surface), in: cardShape)
                .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))

                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    Toggle("Confirm before ⌘W closes a pane holding a live session", isOn: confirmClose)
                        .toggleStyle(.checkbox)
                        .accessibilityIdentifier("settings.terminal.confirmClosePane")
                    Text("Off, ⌘W closes the pane immediately and never ends a session — the session keeps running and stays in the sidebar. This is the switch behind the alert's “Don’t ask again”.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                    PresenceDivider()
                    Toggle("Open ⌘-clicked web links in a browser pane", isOn: linksInPane)
                        .toggleStyle(.checkbox)
                        .accessibilityIdentifier("settings.terminal.linksInPane")
                    Text("Off, they open in your default browser. Mail links, files and other kinds of link always open outside SmoothFlow.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.surface), in: cardShape)
                .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))

                VStack(alignment: .leading, spacing: Theme.Space.xs) {
                    Text("SAMPLE")
                        .font(Theme.TextStyle.sectionHeader)
                        .tracking(0.7)
                        .foregroundStyle(Color(Theme.faint))
                    Text("$ th flow ls   \u{e0a0} main   \u{f00c} 84 tests   0O o0 1lI| -> => != ...")
                        .font(Theme.mono(.callout))
                        .foregroundStyle(Color(Theme.ink))
                        .textSelection(.enabled)
                        .padding(Theme.Space.md)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color(Theme.fieldGround), in: sampleShape)
                        .overlay(sampleShape.strokeBorder(Color(Theme.border), lineWidth: 1))
                        .accessibilityIdentifier("settings.terminal.sample")
                }
            }
            .padding(Theme.Space.md)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var family: Binding<String> {
        Binding(get: { settings.family ?? "" }, set: { settings.family = $0.isEmpty ? nil : $0; apply() })
    }

    private var size: Binding<Double> {
        Binding(get: { settings.size ?? TerminalFont.defaultSize }, set: { settings.size = $0; apply() })
    }

    private var ligatures: Binding<Bool> {
        Binding(get: { settings.ligatures }, set: { settings.ligatures = $0; apply() })
    }

    private var confirmClose: Binding<Bool> {
        Binding(get: { PaneCloseSettings.confirm() }, set: { PaneCloseSettings.setConfirm($0); confirmClosePane = $0 })
    }

    private var linksInPane: Binding<Bool> {
        Binding(get: { opensLinksInPane }, set: { BrowserSettings.setOpensTerminalLinks($0); opensLinksInPane = $0 })
    }

    private func apply() {
        settings.save()
        GhosttyRuntime.shared.reloadConfig()
    }
}

/// Settings ▸ Phones: pair a phone (QR → the phone derives a key only the two
/// of them hold; the relay carries ciphertext), see who is paired and when
/// they were last here, revoke.
struct PhonesPane: View {
    @ObservedObject var app: AppController

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.md) {
                Text("A paired phone talks to this Mac through the Smoo Relay in frames only the two of them can read. Scan the QR with the SmoothFlow app (Connect ▸ Pair a Mac) or the Camera app. Re-pairing a phone rotates its key.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)

                if let list = app.pairedPhones, !list.relayEnabled {
                    Text("The relay is off for this engine (SMOOTH_RELAY=0) — phones cannot reach it.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                } else if let relay = app.pairedPhones?.relay {
                    // th-37c286: say which "can't reach" this is — signed out, up but
                    // not authenticated, or unreachable — never a silent empty list.
                    HStack(alignment: .top, spacing: Theme.Space.sm) {
                        StateIndicator(kind: relay.reachable ? .on : relay.needsAttention ? .ask : .quiet)
                            .padding(.top, 3)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(relay.headline)
                                .font(Theme.TextStyle.callout.weight(.medium))
                                .foregroundStyle(Color(Theme.ink))
                            Text(relay.detail)
                                .font(Theme.TextStyle.caption)
                                .foregroundStyle(Color(Theme.muted))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .padding(Theme.Space.md)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color(Theme.surface), in: cardShape)
                    .overlay(cardShape.strokeBorder(Color(relay.needsAttention ? Theme.amberBorder : Theme.border), lineWidth: 1))
                    // An explicit label: `.combine` alone left it empty for XCUITest.
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("\(relay.headline). \(relay.detail)")
                    .accessibilityIdentifier("settings.phones.relay")
                }

                if let pending = app.pendingPairing {
                    HStack(alignment: .top, spacing: Theme.Space.lg) {
                        if let img = PairingQR.image(for: pending.url) {
                            Image(nsImage: img)
                                .interpolation(.none)
                                .resizable()
                                .frame(width: 164, height: 164)
                                .padding(Theme.Space.xs)
                                .background(Color.white, in: RoundedRectangle(cornerRadius: Theme.Radius.sm, style: .continuous))
                                .accessibilityIdentifier("settings.phones.qr")
                                .accessibilityLabel("Pairing QR")
                        }
                        VStack(alignment: .leading, spacing: Theme.Space.xs) {
                            HStack(spacing: Theme.Space.xs) {
                                ProgressView().controlSize(.small)
                                Text("Waiting for the scan…")
                                    .font(Theme.TextStyle.cardTitle)
                                    .foregroundStyle(Color(Theme.ink))
                            }
                            Text("Pairs with \(pending.label) · \(pending.device)")
                                .font(Theme.TextStyle.caption)
                                .foregroundStyle(Color(Theme.muted))
                            Text("Code \(pending.code)")
                                .font(Theme.mono(.caption))
                                .foregroundStyle(Color(Theme.ink))
                                .textSelection(.enabled)
                            if let exp = pending.expiresAt {
                                Text("Expires \(Theme.clock(exp))")
                                    .font(Theme.TextStyle.caption)
                                    .foregroundStyle(Color(Theme.faint))
                            }
                            HStack(spacing: Theme.Space.sm) {
                                Button("Copy link") {
                                    NSPasteboard.general.clearContents()
                                    NSPasteboard.general.setString(pending.url, forType: .string)
                                }
                                Button("Cancel") { app.cancelPairing() }
                            }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .controlSize(.small)
                            .padding(.top, Theme.Space.xxs)
                        }
                    }
                    .padding(Theme.Space.md)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color(Theme.surface), in: cardShape)
                    .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
                } else {
                    Button("Pair a phone…") { Task { await app.beginPairing() } }
                        .buttonStyle(PresencePrimaryButtonStyle())
                        .accessibilityIdentifier("settings.phones.pair")
                }

                if let msg = app.pairingMessage {
                    Text(msg)
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(msg.hasPrefix("Paired") ? Theme.online : Theme.muted))
                        .accessibilityIdentifier("settings.phones.message")
                }

                PresenceDivider()

                let phones = app.pairedPhones?.pairings ?? []
                if phones.isEmpty {
                    Text("No paired phones.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.faint))
                }
                ForEach(phones) { p in
                    let presence = PhonePresence.of(lastSeen: p.lastSeenAt)
                    HStack(spacing: Theme.Space.sm) {
                        StateIndicator(kind: presence == .here ? .on : .quiet)
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: Theme.Space.xs) {
                                Text(p.label)
                                    .font(Theme.TextStyle.cardTitle)
                                    .foregroundStyle(Color(Theme.ink))
                                Text(p.platform)
                                    .font(Theme.mono(.caption))
                                    .foregroundStyle(Color(Theme.faint))
                            }
                            Text("\(p.device) · paired \(Theme.relative(p.createdAt)) · \(p.lastSeenAt.map { "seen " + Theme.relative($0) } ?? "never seen")")
                                .font(Theme.mono(.caption))
                                .foregroundStyle(Color(Theme.muted))
                                .lineLimit(1)
                        }
                        Spacer()
                        Button("Revoke") { Task { await app.revokePairing(p.device) } }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .controlSize(.small)
                            .accessibilityIdentifier("settings.phones.revoke.\(p.device)")
                    }
                    .padding(Theme.Space.md)
                    .background(Color(Theme.surface), in: cardShape)
                    .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
                }
            }
            .padding(Theme.Space.md)
        }
        // Re-read while visible so the relay line follows the link (a sign-in
        // elsewhere puts the engine on the relay within seconds).
        .task {
            while !Task.isCancelled {
                await app.loadPairings()
                try? await Task.sleep(for: .seconds(5))
            }
        }
        .onDisappear { app.cancelPairing() }
    }
}

struct PermissionsPane: View {
    @ObservedObject var permissions: Permissions
    @ObservedObject var daemon: DaemonManager
    var compact = false

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.md) {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(PermissionKind.allCases.enumerated()), id: \.element.id) { idx, kind in
                    if idx > 0 { PresenceDivider() }
                    let st = permissions.status[kind] ?? .unknown
                    HStack(alignment: .top, spacing: Theme.Space.sm) {
                        StateIndicator(kind: indicator(st))
                            .padding(.top, 3)
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: Theme.Space.xs) {
                                Text(kind.title)
                                    .font(Theme.TextStyle.cardTitle)
                                    .foregroundStyle(Color(Theme.ink))
                                Text(st.rawValue)
                                    .font(Theme.TextStyle.caption)
                                    .foregroundStyle(Color(st == .denied ? Theme.danger : Theme.muted))
                            }
                            if !compact {
                                Text(kind.why)
                                    .font(Theme.TextStyle.caption)
                                    .foregroundStyle(Color(Theme.muted))
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        Spacer(minLength: Theme.Space.sm)
                        HStack(spacing: Theme.Space.xs) {
                            if st != .granted {
                                Button(kind == .fullDiskAccess ? "Open System Settings" : "Grant…") { permissions.request(kind) }
                                    .buttonStyle(PresenceSecondaryButtonStyle())
                                    .controlSize(.small)
                            }
                            if st == .denied || kind == .fullDiskAccess {
                                Button("Settings") { permissions.openSettings(kind) }
                                    .buttonStyle(PresenceSecondaryButtonStyle())
                                    .controlSize(.small)
                            }
                        }
                    }
                    .padding(.horizontal, Theme.Space.md)
                    .padding(.vertical, compact ? Theme.Space.sm + 2 : Theme.Space.md)
                }
            }
            .background(Color(Theme.surface), in: cardShape)
            .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))

            HStack(spacing: Theme.Space.sm) {
                Button("Re-check") { permissions.refresh() }
                Button("Probe Calendar from a child process") { permissions.probeChildCalendar(daemonBinary: daemon.resolveBinary()) }
            }
            .buttonStyle(PresenceSecondaryButtonStyle())
            .controlSize(.small)

            Text(permissions.childCalendarReport)
                .font(Theme.mono(.caption))
                .foregroundStyle(Color(Theme.faint))
                .fixedSize(horizontal: false, vertical: true)

            if permissions.status[.fullDiskAccess] != .granted {
                Text("Full Disk Access: in the pane, click +, choose SmoothFlow.app, and toggle it on. Re-checked when the app activates.")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, Theme.Space.md)
                    .padding(.vertical, Theme.Space.sm)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color(Theme.surfaceElevated), in: RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous).strokeBorder(Color(Theme.border), lineWidth: 1))
            }
        }
    }

    private func indicator(_ s: PermissionStatus) -> Theme.Indicator {
        switch s {
        case .granted: .on
        case .denied: .dead
        case .notDetermined, .unknown: .quiet
        }
    }
}

/// First run: what the app is, and the asks — all from the main executable.
struct OnboardingView: View {
    @ObservedObject var permissions: Permissions
    @ObservedObject var daemon: DaemonManager
    var dismiss: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: Theme.Space.lg) {
            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Text("Welcome to SmoothFlow")
                    .font(Theme.TextStyle.sectionTitle)
                    .foregroundStyle(Color(Theme.ink))
                Text("A fleet console for your agents. SmoothFlow runs the Smooth engine itself so the macOS permissions it needs — Notifications, Calendar, Full Disk Access — belong to this app and are inherited by every agent it starts.")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
            }
            PermissionsPane(permissions: permissions, daemon: daemon, compact: true)
            HStack(spacing: Theme.Space.sm) {
                Spacer()
                Button("Later") { dismiss() }
                    .buttonStyle(PresenceSecondaryButtonStyle())
                    .keyboardShortcut(.cancelAction)
                Button("Done") { dismiss() }
                    .buttonStyle(PresencePrimaryButtonStyle())
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(Theme.Space.xl)
        .frame(width: 580)
        .background(Color(Theme.panelGround))
        .onAppear { permissions.refresh() }
    }
}

@MainActor
final class SettingsWindowController: NSWindowController {
    init(app: AppController) {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 500), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        w.title = "SmoothFlow Settings"
        w.backgroundColor = Theme.ground
        w.titlebarAppearsTransparent = true
        w.contentView = NSHostingView(rootView: SettingsView(app: app, permissions: app.permissions, daemon: app.daemon))
        w.center()
        super.init(window: w)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }
}

extension View {
    /// The classic segmented tab strip. Under the macOS 26 SDK a plain `TabView`
    /// becomes a window-toolbar tab bar, and in a titled window that has no
    /// toolbar every tab collapses into a `»` overflow menu — the CI runner
    /// (Xcode 26.6) showed an empty toolbar and `radioButtons["Daemon"]` never
    /// existed (th-2ecc1c). Grouped tabs are radio buttons on every macOS.
    @ViewBuilder
    func classicTabs() -> some View {
        if #available(macOS 15, *) { tabViewStyle(.grouped) } else { self }
    }
}
