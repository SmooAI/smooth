import ServiceManagement
import SwiftUI

/// Whether macOS opens SmoothFlow when the person logs in. On unless they say no: after a
/// restart their agents and their phone find this Mac without anyone opening the app.
@MainActor
final class LoginItem: ObservableObject {
    enum State { case on, off, needsApproval }

    /// What the login setting of macOS does. Its calls may wait, so never on the main thread.
    struct System: Sendable {
        var state: @Sendable () -> State
        var set: @Sendable (Bool) throws -> Void

        static let macOS = System(state: {
            switch SMAppService.mainApp.status {
            case .enabled: .on
            case .requiresApproval: .needsApproval
            default: .off
            }
        }, set: { on in
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
        })
    }

    static let decidedKey = "startAtLoginDecided"

    @Published private(set) var state: State?
    @Published private(set) var problem: String?
    private let system: System
    private let defaults: UserDefaults

    init(system: System = .macOS, defaults: UserDefaults = .standard) { (self.system, self.defaults) = (system, defaults) }

    /// Only an installed app: a build in some folder must not open at every login.
    nonisolated static func isInstalled(_ bundle: URL, home: URL = FileManager.default.homeDirectoryForCurrentUser) -> Bool {
        let folder = bundle.deletingLastPathComponent().standardizedFileURL.path
        return folder == "/Applications" || folder == home.appendingPathComponent("Applications").standardizedFileURL.path
    }

    /// The first answer, once. What the person changes later, here or in macOS's settings, stays.
    func decide(_ on: Bool, isInstalled: Bool = LoginItem.isInstalled(Bundle.main.bundleURL)) async {
        guard isInstalled, !defaults.bool(forKey: Self.decidedKey) else { return }
        defaults.set(true, forKey: Self.decidedKey)
        if on { await set(true) }
    }

    func set(_ on: Bool) async {
        defaults.set(true, forKey: Self.decidedKey)
        let system = system
        problem = await Self.away {
            do { try system.set(on); return nil } catch { return system.state() == .needsApproval ? nil : error.localizedDescription }
        }
        await refresh()
    }

    func refresh() async {
        let system = system
        state = await Self.away { system.state() }
    }

    private static func away<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { done in DispatchQueue.global(qos: .userInitiated).async { done.resume(returning: work()) } }
    }
}

/// Settings ▸ General.
struct GeneralPane: View {
    @ObservedObject var login: LoginItem

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg, style: .continuous)
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.lg) {
                Text("General").font(Theme.TextStyle.sectionTitle).foregroundStyle(Color(Theme.ink))
                VStack(alignment: .leading, spacing: Theme.Space.sm) {
                    HStack(alignment: .top, spacing: Theme.Space.sm) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Start SmoothFlow when you log in").font(Theme.TextStyle.cardTitle).foregroundStyle(Color(Theme.ink))
                            Text("After a restart, your phone and your agents can reach this Mac without you opening SmoothFlow.")
                                .font(Theme.TextStyle.caption)
                                .foregroundStyle(Color(Theme.muted))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: Theme.Space.sm)
                        Toggle("Start SmoothFlow when you log in", isOn: Binding(get: { login.state == .on || login.state == .needsApproval }, set: { v in Task { await login.set(v) } }))
                            .toggleStyle(PresenceSwitchToggleStyle(hidesLabel: true))
                            .disabled(login.state == nil)
                            .accessibilityIdentifier("settings.general.login")
                    }
                    if login.state == .needsApproval {
                        Text("macOS has it switched off. Turn on SmoothFlow under Login Items.").font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.ink))
                        Button("Open System Settings") { SMAppService.openSystemSettingsLoginItems() }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                    }
                    if let problem = login.problem {
                        Text("macOS didn't change it: \(problem)").font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.ink))
                    }
                }
                .padding(Theme.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(Theme.surface), in: shape)
                .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
            }
            .padding(Theme.Space.xl)
        }
        .task { await login.refresh() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in Task { await login.refresh() } }
    }
}
