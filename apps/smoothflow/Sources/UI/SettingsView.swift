import AppKit
import SwiftUI

private enum SettingsPage: String, CaseIterable, Identifiable {
    case general = "General"
    case permissions = "Permissions"
    case vault = "Vault"
    case attention = "Attention"
    case harnesses = "Harnesses"
    case terminal = "Terminal"
    case keyboard = "Keyboard"
    case phones = "Phones"
    case daemon = "Daemon"

    var id: String { rawValue }

    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .permissions: "lock.shield"
        case .vault: "key"
        case .attention: "bell"
        case .harnesses: "cpu"
        case .terminal: "terminal"
        case .keyboard: "keyboard"
        case .phones: "iphone"
        case .daemon: "server.rack"
        }
    }
}

/// ⌘, — Resizable warm sidebar settings: General, Permissions, Vault, Attention, Harnesses,
/// Terminal, Keyboard, Phones, Daemon.
struct SettingsView: View {
    @ObservedObject var app: AppController
    @ObservedObject var permissions: Permissions
    @ObservedObject var daemon: DaemonManager
    @State private var selected: SettingsPage = .permissions
    @State private var notify = NotifySettings.load()
    @State private var addr = UserDefaults.standard.string(forKey: DaemonAddress.defaultsKey) ?? ""
    @State private var binary = UserDefaults.standard.string(forKey: DaemonAddress.binaryDefaultsKey) ?? ""
    @State private var mode: DaemonManager.Mode = .child

    var body: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                ForEach(SettingsPage.allCases) { page in
                    SettingsSidebarRow(page: page, isSelected: selected == page) { selected = page }
                }
                Spacer()
            }
            .padding(Theme.Space.sm)
            .frame(width: 184)
            .frame(maxHeight: .infinity, alignment: .topLeading)
            .background(Color(Theme.sidebarGround))

            Rectangle().fill(Color(Theme.border)).frame(width: 1)

            // Each pane is an AX container (`children: .contain`) so its identifier
            // names the pane and the buttons inside keep their own (th-2ecc1c).
            Group {
                switch selected {
                case .permissions:
                    ScrollView {
                        VStack(alignment: .leading, spacing: Theme.Space.lg) {
                            pageHeader("Permissions", subtitle: "Allow SmoothFlow to notify you and give agents optional access to Mac apps.")
                            PermissionsPane(permissions: permissions)
                            ComputerAllowedList(link: permissions.helper)
                        }
                        .padding(Theme.Space.xl)
                    }
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("settings.pane.permissions")
                case .vault:
                    ScrollView {
                        VStack(alignment: .leading, spacing: Theme.Space.lg) {
                            pageHeader("Vault", subtitle: "Logins your agents can use without seeing the password. You say yes with Touch ID.")
                            Button("Open the vault") { Task { await permissions.helper.openVault() } }
                                .buttonStyle(PresencePrimaryButtonStyle())
                                .accessibilityIdentifier("settings.vault.open")
                            Text("The vault opens in SmoothFlow Guard, a small separate app, so that agents can't reach it through SmoothFlow.")
                                .font(Theme.TextStyle.callout)
                                .foregroundStyle(Color(Theme.muted))
                        }
                        .padding(Theme.Space.xl)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("settings.pane.vault")
                case .attention:
                    attention
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("settings.pane.attention")
                case .harnesses:
                    HarnessesPane(app: app)
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("settings.pane.harnesses")
                case .terminal:
                    TerminalPane()
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("settings.pane.terminal")
                case .keyboard:
                    VStack(alignment: .leading, spacing: Theme.Space.md) {
                        pageHeader("Keyboard")
                            .padding(.horizontal, Theme.Space.xl)
                            .padding(.top, Theme.Space.xl)
                        KeyboardPane(keymap: app.keymap)
                            .padding(.horizontal, Theme.Space.md)
                            .padding(.bottom, Theme.Space.md)
                    }
                case .general:
                    GeneralPane(login: app.login)
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("settings.pane.general")
                case .phones:
                    PhonesPane(app: app)
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("settings.pane.phones")
                case .daemon:
                    daemonPane
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("settings.pane.daemon")
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Color(Theme.ground))
        }
        .frame(minWidth: 680, minHeight: 480)
        .onAppear { mode = daemon.mode; permissions.refresh() }
    }

    private func pageHeader(_ title: String, subtitle: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: Theme.Space.xxs) {
            Text(title)
                .font(Theme.TextStyle.sectionTitle)
                .foregroundStyle(Color(Theme.ink))
            if let subtitle {
                Text(subtitle)
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var attention: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        return ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.lg) {
                pageHeader("Attention", subtitle: "Choose what sends a notification, from sessions and from the agents on your projects. You can answer an agent's question right in it.")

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
                    Toggle("Finished sessions and projects", isOn: $notify.finished)
                    PresenceDivider()
                    Toggle("Play a sound", isOn: $notify.sound)
                }
                .toggleStyle(PresenceCheckboxToggleStyle())
                .font(Theme.TextStyle.body)
                .foregroundStyle(Color(Theme.ink))
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.surface), in: cardShape)
                .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
            }
            .padding(Theme.Space.xl)
        }
        .onChange(of: notify) { _, n in n.save(); app.notifySettings = n }
    }

    private var daemonPane: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        let fieldShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.lg) {
                pageHeader("Daemon", subtitle: "How SmoothFlow connects to the local Smooth engine.")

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
                    Text("Keep SmoothFlow launching its own engine so macOS permissions belong to this app rather than a terminal.")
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
            .padding(Theme.Space.xl)
        }
    }
}

private struct SettingsSidebarRow: View {
    let page: SettingsPage
    let isSelected: Bool
    let action: () -> Void
    @State private var isHovered = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        Button(action: action) {
            HStack(spacing: Theme.Space.sm) {
                Image(systemName: page.symbol)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(isSelected ? Theme.ink : Theme.muted))
                    .frame(width: 16)
                Text(page.rawValue)
                    .font(Theme.TextStyle.body.weight(isSelected ? .semibold : .regular))
                    .foregroundStyle(Color(isSelected ? Theme.ink : Theme.muted))
                Spacer()
            }
            .padding(.horizontal, Theme.Space.sm + 2)
            .padding(.vertical, Theme.Space.xs + 2)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(isSelected ? Color(Theme.selection) : isHovered ? Color(Theme.hover) : .clear, in: shape)
        .overlay(shape.strokeBorder(isSelected ? Color(Theme.border) : .clear, lineWidth: 1))
        .onHover { isHovered = $0 }
        .animation(Theme.transition(reduceMotion: reduceMotion), value: isHovered)
        .accessibilityLabel(page.rawValue)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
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
            VStack(alignment: .leading, spacing: Theme.Space.lg) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text("Harnesses")
                        .font(Theme.TextStyle.sectionTitle)
                        .foregroundStyle(Color(Theme.ink))
                    Text("The order here is the order in every picker — New session, fan-out candidates, the phones. Hidden harnesses keep their manifest and come back with one toggle. `th harness add` installs a new one.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }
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
                            .toggleStyle(PresenceSwitchToggleStyle())
                            .labelsHidden()
                    }
                    .controlSize(.small)
                    .padding(Theme.Space.md)
                    .background(Color(Theme.surface), in: cardShape)
                    .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
                }
            }
            .padding(Theme.Space.xl)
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
struct TerminalPane: View {
    @State private var settings = TerminalSettings.load()
    @State private var confirmClosePane = PaneCloseSettings.confirm()
    @State private var opensLinksInPane = BrowserSettings.opensTerminalLinks()
    @State private var families = TerminalFont.availableFamilies()
    private let userKeys = TerminalFont.readUserConfigKeys()

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        let sampleShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.lg) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text("Terminal")
                        .font(Theme.TextStyle.sectionTitle)
                        .foregroundStyle(Color(Theme.ink))
                    Text("Panes use JetBrainsMono Nerd Font, shipped with the app, unless your Ghostty config or a choice here says otherwise. The same face is used for the app's own monospace text.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }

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
                        .toggleStyle(PresenceCheckboxToggleStyle())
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
                        .toggleStyle(PresenceCheckboxToggleStyle())
                        .accessibilityIdentifier("settings.terminal.confirmClosePane")
                    Text("Off, ⌘W closes the pane immediately and never ends a session — the session keeps running and stays in the sidebar. This is the switch behind the alert's “Don’t ask again”.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                    PresenceDivider()
                    Toggle("Open ⌘-clicked web links in a browser pane", isOn: linksInPane)
                        .toggleStyle(PresenceCheckboxToggleStyle())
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
            .padding(Theme.Space.xl)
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

/// Settings ▸ Phones: pair a phone via QR, inspect status, revoke.
struct PhonesPane: View {
    @ObservedObject var app: AppController

    /// A phone found this Mac and asks to pair.
    private func knockCard(_ knock: PhoneKnock) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        return HStack(spacing: Theme.Space.lg) {
            Text(knock.number)
                .font(.system(size: 28, weight: .semibold, design: .monospaced))
                .foregroundStyle(Color(Theme.ink))
                .accessibilityIdentifier("settings.phones.knock.number")
            VStack(alignment: .leading, spacing: 2) {
                Text("\(knock.label) wants to connect")
                    .font(Theme.TextStyle.cardTitle)
                    .foregroundStyle(Color(Theme.ink))
                Text("Allow it only if the phone shows this number. It can then see and steer your agents.")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: Theme.Space.sm)
            Button("Don't allow") { Task { await app.answerKnock(knock, allow: false) } }
                .buttonStyle(PresenceSecondaryButtonStyle())
            Button("Allow") { Task { await app.answerKnock(knock, allow: true) } }
                .buttonStyle(PresencePrimaryButtonStyle())
                .accessibilityIdentifier("settings.phones.knock.allow")
        }
        .padding(Theme.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.amberBorder), lineWidth: 1))
    }

    /// The direct way in: over the person's own Tailscale network.
    private func tailnetCard(_ tailnet: String) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        let on = tailnet != "off"
        return VStack(alignment: .leading, spacing: Theme.Space.sm) {
            HStack(alignment: .top, spacing: Theme.Space.sm) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Reach this Mac over Tailscale")
                        .font(Theme.TextStyle.callout.weight(.medium))
                        .foregroundStyle(Color(Theme.ink))
                    Text(on ? "Paired phones can reach this Mac from anywhere, as long as Tailscale is on, here and on the phone."
                        : "Your own private network. Paired phones connect straight to this Mac, without an account.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: Theme.Space.sm)
                if app.isSharingWithPhones { ProgressView().controlSize(.small) }
                if tailnet != "all" {
                    Toggle("Reach this Mac over Tailscale", isOn: Binding(get: { on }, set: { v in Task { await app.shareWithPhones(v) } }))
                        .toggleStyle(PresenceSwitchToggleStyle(hidesLabel: true))
                        .disabled(app.isSharingWithPhones)
                        .accessibilityIdentifier("settings.phones.tailnet")
                }
            }
            if let refusal = app.tailnetRefusal {
                Text(refusal.error)
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.ink))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("settings.phones.tailnet.refusal")
                if let page = refusal.helpURL {
                    Button("Allow it at Tailscale…") { NSWorkspace.shared.open(page) }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .controlSize(.small)
                }
            }
        }
        .padding(Theme.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
    }

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.lg) {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    Text("Phones")
                        .font(Theme.TextStyle.sectionTitle)
                        .foregroundStyle(Color(Theme.ink))
                    Text("Answer agents and see how they are doing from your phone. Pair it by scanning a code with SmoothFlow or the Camera app. What they say to each other is encrypted; only this Mac and your phone can read it.")
                        .font(Theme.TextStyle.callout)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }

                if let list = app.pairedPhones, let tailnet = list.tailnet {
                    tailnetCard(tailnet)
                }
                ScreenPhonesList(link: app.permissions.helper)

                // The other way in. Only worth a word when it works, or when it is the only one.
                if let list = app.pairedPhones, let relay = list.relay, list.relayEnabled, relay.reachable || !list.overTailnet {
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
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("\(relay.headline). \(relay.detail)")
                    .accessibilityIdentifier("settings.phones.relay")
                }

                if let knock = app.pairedPhones?.knock { knockCard(knock) }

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
                            .buttonStyle(PresenceDestructiveButtonStyle())
                            .controlSize(.small)
                            .accessibilityIdentifier("settings.phones.revoke.\(p.device)")
                    }
                    .padding(Theme.Space.md)
                    .background(Color(Theme.surface), in: cardShape)
                    .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
                }
            }
            .padding(Theme.Space.xl)
        }
        .task {
            await app.loadPairings()
            await app.watchForPhones()
        }
        .onDisappear { app.cancelPairing() }
    }
}

// MARK: - Guided Permissions Setup & Settings Pane

/// Mock macOS notification banner showing what an agent ping looks like.
private struct NotificationPreviewCard: View {
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        HStack(alignment: .top, spacing: Theme.Space.md) {
            ZStack {
                RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
                    .fill(Color(Theme.amberWash))
                    .frame(width: 34, height: 34)
                    .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous).strokeBorder(Color(Theme.amberBorder), lineWidth: 1))
                StateIndicator(kind: .ask, size: 14)
            }
            VStack(alignment: .leading, spacing: 2) {
                HStack {
                    Text("SmoothFlow")
                        .font(Theme.TextStyle.micro.weight(.semibold))
                        .foregroundStyle(Color(Theme.muted))
                    Spacer()
                    Text("now")
                        .font(Theme.TextStyle.micro)
                        .foregroundStyle(Color(Theme.faint))
                }
                Text("bob has a question")
                    .font(Theme.TextStyle.cardTitle)
                    .foregroundStyle(Color(Theme.ink))
                Text("Redis or memory?")
                    .font(Theme.TextStyle.callout)
                    .foregroundStyle(Color(Theme.muted))
            }
        }
        .padding(Theme.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(Theme.fieldGround), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.borderStrong), lineWidth: 1))
    }
}

/// Settings ▸ Permissions: the same steps in the same plain words as first-run setup.
struct PermissionsPane: View {
    @ObservedObject var permissions: Permissions
    @State private var sampleSent = false

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        let notifStatus = permissions.status[.notifications] ?? .unknown

        VStack(alignment: .leading, spacing: Theme.Space.lg) {
            VStack(alignment: .leading, spacing: Theme.Space.sm) {
                Text("RECOMMENDED")
                    .font(Theme.TextStyle.sectionHeader)
                    .tracking(0.7)
                    .foregroundStyle(Color(Theme.faint))

                VStack(alignment: .leading, spacing: Theme.Space.md) {
                    HStack(alignment: .top, spacing: Theme.Space.sm) {
                        StateIndicator(kind: indicator(notifStatus))
                            .padding(.top, 3)
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: Theme.Space.xs) {
                                Text(PermissionKind.notifications.title)
                                    .font(Theme.TextStyle.cardTitle)
                                    .foregroundStyle(Color(Theme.ink))
                                statusBadge(notifStatus)
                            }
                            Text(PermissionKind.notifications.why)
                                .font(Theme.TextStyle.callout)
                                .foregroundStyle(Color(Theme.muted))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: Theme.Space.sm)
                        if notifStatus == .granted {
                            Button(sampleSent ? "Sent" : "Send me one") {
                                permissions.sendSampleNotification()
                                sampleSent = true
                            }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .controlSize(.small)
                        } else if notifStatus == .denied {
                            Button("Open System Settings") { permissions.openSettings(.notifications) }
                                .buttonStyle(PresencePrimaryButtonStyle())
                                .controlSize(.small)
                        } else {
                            Button(PermissionKind.notifications.actionLabel) { permissions.request(.notifications) }
                                .buttonStyle(PresencePrimaryButtonStyle())
                                .controlSize(.small)
                        }
                    }

                    NotificationPreviewCard()
                }
                .padding(Theme.Space.lg)
                .background(Color(Theme.surface), in: cardShape)
                .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
            }

            VStack(alignment: .leading, spacing: Theme.Space.sm) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("OPTIONAL · FOR AGENTS THAT USE THESE APPS")
                        .font(Theme.TextStyle.sectionHeader)
                        .tracking(0.7)
                        .foregroundStyle(Color(Theme.faint))
                    Text("Only needed if you ask an agent to work with your apps, Calendar, Reminders, Messages, or protected files.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                }

                VStack(alignment: .leading, spacing: 0) {
                    let optional = PermissionKind.allCases.filter(\.isOptional)
                    ForEach(Array(optional.enumerated()), id: \.element.id) { idx, kind in
                        if idx > 0 { PresenceDivider() }
                        optionalRow(kind)
                    }
                }
                .background(Color(Theme.surface), in: cardShape)
                .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))
            }
        }
        .onAppear { permissions.refresh() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            permissions.refresh()
        }
    }

    private func optionalRow(_ kind: PermissionKind) -> some View {
        let st = permissions.status[kind] ?? .unknown
        return VStack(alignment: .leading, spacing: Theme.Space.sm) {
            HStack(alignment: .top, spacing: Theme.Space.sm) {
                StateIndicator(kind: indicator(st))
                    .padding(.top, 3)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: Theme.Space.xs) {
                        Text(kind.title)
                            .font(Theme.TextStyle.cardTitle)
                            .foregroundStyle(Color(Theme.ink))
                        statusBadge(st)
                    }
                    Text(kind.why)
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.muted))
                        .fixedSize(horizontal: false, vertical: true)
                    if kind == .automation, let note = permissions.messagesNote {
                        Text(note)
                            .font(Theme.TextStyle.caption)
                            .foregroundStyle(Color(Theme.ink))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: Theme.Space.sm)
                if st != .granted {
                    if st == .denied, kind != .fullDiskAccess {
                        Button("Open System Settings") { permissions.openSettings(kind) }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .controlSize(.small)
                    } else {
                        Button(kind.actionLabel) { permissions.request(kind) }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .controlSize(.small)
                            .disabled(kind == .automation && permissions.isAskingMessages)
                    }
                }
            }

            if permissions.heldTooMuch.contains(kind) {
                HStack(alignment: .top, spacing: Theme.Space.sm) {
                    Text("Switch the plain SmoothFlow off in this list. Only SmoothFlow Guard needs it. While SmoothFlow has it, agents can use it without asking you.")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.ink))
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: Theme.Space.sm)
                    Button("Show the list") { permissions.openSettings(kind) }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .controlSize(.small)
                }
                .padding(.leading, 20)
            }

            if st != .granted, !kind.settingsSteps.isEmpty {
                VStack(alignment: .leading, spacing: Theme.Space.xxs) {
                    ForEach(Array(kind.settingsSteps.enumerated()), id: \.offset) { i, step in
                        HStack(alignment: .firstTextBaseline, spacing: Theme.Space.xs) {
                            Text("\(i + 1).")
                                .font(Theme.TextStyle.micro.weight(.semibold))
                                .monospacedDigit()
                                .foregroundStyle(Color(Theme.faint))
                            Text(step)
                                .font(Theme.TextStyle.caption)
                                .foregroundStyle(Color(Theme.muted))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .padding(.horizontal, Theme.Space.md)
                .padding(.vertical, Theme.Space.sm)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.fieldGround), in: RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous).strokeBorder(Color(Theme.border), lineWidth: 1))
                .padding(.leading, 20)
            }
        }
        .padding(.horizontal, Theme.Space.md)
        .padding(.vertical, Theme.Space.md)
    }

    private func statusBadge(_ st: PermissionStatus) -> some View {
        Text(st.plainLabel)
            .font(Theme.TextStyle.micro.weight(.medium))
            .foregroundStyle(Color(st == .granted ? Theme.online : st == .denied ? Theme.danger : Theme.faint))
            .padding(.horizontal, Theme.Space.xs + 1)
            .padding(.vertical, 1)
            .background(Color(Theme.surfaceElevated), in: Capsule())
    }

    private func indicator(_ s: PermissionStatus) -> Theme.Indicator {
        switch s {
        case .granted: .on
        case .denied: .dead
        case .notDetermined, .unknown: .quiet
        }
    }
}

/// First-run guided setup: one permission per step, plain words, one clear button,
/// every step skippable. Notifications come first with a live preview and "Send me one".
struct OnboardingView: View {
    @ObservedObject var permissions: Permissions
    @ObservedObject var daemon: DaemonManager
    let login: LoginItem
    var dismiss: () -> Void = {}
    @State private var startsAtLogin = true

    private let steps = PermissionKind.allCases
    @State private var index = 0
    @State private var sampleSent = false

    private var current: PermissionKind { steps[min(index, steps.count - 1)] }
    private var status: PermissionStatus { permissions.status[current] ?? .unknown }
    private var isLast: Bool { index >= steps.count - 1 }

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)

        VStack(alignment: .leading, spacing: Theme.Space.lg) {
            HStack(alignment: .center) {
                Text("STEP \(index + 1) OF \(steps.count) · \(current.isOptional ? "OPTIONAL" : "RECOMMENDED")")
                    .font(Theme.TextStyle.sectionHeader)
                    .tracking(0.7)
                    .foregroundStyle(Color(Theme.faint))
                Spacer()
                HStack(spacing: Theme.Space.xs) {
                    ForEach(Array(steps.enumerated()), id: \.element.id) { i, kind in
                        let st = permissions.status[kind] ?? .unknown
                        Capsule()
                            .fill(stepDotColor(at: i, status: st))
                            .frame(width: i == index ? 16 : 6, height: 6)
                    }
                }
            }

            VStack(alignment: .leading, spacing: Theme.Space.xs) {
                Text(current == .notifications ? "Know when an agent needs you" : current.title)
                    .font(Theme.TextStyle.sectionTitle)
                    .foregroundStyle(Color(Theme.ink))
                Text(current.why)
                    .font(Theme.TextStyle.body)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
                if current.isOptional {
                    Text("Optional — skip this if your agents don't use \(current.whatIsUsed).")
                        .font(Theme.TextStyle.caption)
                        .foregroundStyle(Color(Theme.faint))
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 2)
                }
            }

            VStack(alignment: .leading, spacing: Theme.Space.md) {
                if current == .notifications {
                    NotificationPreviewCard()
                }

                if status == .granted {
                    HStack(spacing: Theme.Space.sm) {
                        StateIndicator(kind: .on)
                        Text(current == .notifications ? "Notifications are on." : "This is on.")
                            .font(Theme.TextStyle.body.weight(.medium))
                            .foregroundStyle(Color(Theme.ink))
                        Spacer()
                        if current == .notifications {
                            Button(sampleSent ? "Sent" : "Send me one") {
                                permissions.sendSampleNotification()
                                sampleSent = true
                            }
                            .buttonStyle(PresenceSecondaryButtonStyle())
                            .controlSize(.small)
                        }
                    }
                } else {
                    if !current.settingsSteps.isEmpty {
                        VStack(alignment: .leading, spacing: Theme.Space.xs) {
                            ForEach(Array(current.settingsSteps.enumerated()), id: \.offset) { i, line in
                                HStack(alignment: .firstTextBaseline, spacing: Theme.Space.sm) {
                                    Text("\(i + 1).")
                                        .font(Theme.TextStyle.caption.weight(.semibold))
                                        .monospacedDigit()
                                        .foregroundStyle(Color(Theme.faint))
                                    Text(line)
                                        .font(Theme.TextStyle.callout)
                                        .foregroundStyle(Color(Theme.muted))
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                        }
                    } else if status == .denied {
                        Text("\(current.title) is currently turned off in System Settings.")
                            .font(Theme.TextStyle.callout)
                            .foregroundStyle(Color(Theme.muted))
                    }

                    if current == .automation, let note = permissions.messagesNote {
                        Text(note)
                            .font(Theme.TextStyle.callout)
                            .foregroundStyle(Color(Theme.ink))
                    }

                    HStack {
                        if status == .denied, current != .fullDiskAccess {
                            Button("Open System Settings") { permissions.openSettings(current) }
                                .buttonStyle(PresencePrimaryButtonStyle())
                        } else {
                            Button(current.actionLabel) { permissions.request(current) }
                                .buttonStyle(PresencePrimaryButtonStyle())
                                .disabled(current == .automation && permissions.isAskingMessages)
                        }
                        Spacer()
                    }
                }
            }
            .padding(Theme.Space.lg)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(Theme.surface), in: cardShape)
            .overlay(cardShape.strokeBorder(Color(Theme.border), lineWidth: 1))

            Toggle("Start SmoothFlow when you log in", isOn: $startsAtLogin)
                .toggleStyle(PresenceCheckboxToggleStyle())
                .font(Theme.TextStyle.body)
                .foregroundStyle(Color(Theme.ink))
                .accessibilityIdentifier("onboarding.login")

            HStack(spacing: Theme.Space.sm) {
                if index > 0 {
                    Button("Back") { index -= 1 }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                } else {
                    Button("Later") { finish() }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .keyboardShortcut(.cancelAction)
                }
                Spacer()
                if status != .granted {
                    Button(isLast ? "Done" : "Skip") { advance() }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                } else {
                    Button(isLast ? "Done" : "Next") { advance() }
                        .buttonStyle(PresencePrimaryButtonStyle())
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(Theme.Space.xl)
        .frame(width: 560)
        .background(Color(Theme.panelGround))
        .onAppear { permissions.refresh() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            permissions.refresh()
        }
    }

    private func advance() {
        if isLast { finish() } else { index += 1 }
    }

    private func finish() {
        if ProcessInfo.processInfo.environment["SMOOTHFLOW_UI_TEST"] != "1" { Task { [startsAtLogin] in await login.decide(startsAtLogin) } }
        dismiss()
    }

    private func stepDotColor(at i: Int, status: PermissionStatus) -> Color {
        if i == index { return Color(Theme.ink) }
        if status == .granted { return Color(Theme.online) }
        return Color(Theme.borderStrong)
    }
}

@MainActor
final class SettingsWindowController: NSWindowController {
    init(app: AppController) {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 780, height: 560), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        w.title = "SmoothFlow Settings"
        w.minSize = NSSize(width: 680, height: 480)
        w.backgroundColor = Theme.ground
        w.titlebarAppearsTransparent = true
        w.contentView = NSHostingView(rootView: SettingsView(app: app, permissions: app.permissions, daemon: app.daemon))
        w.center()
        super.init(window: w)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }
}
