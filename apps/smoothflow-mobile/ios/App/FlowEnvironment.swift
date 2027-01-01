import Foundation
import Observation

/// Everything the app persists that isn't a secret.
struct FlowSettings: Codable, Sendable, Equatable {
    /// How this phone names itself to a Mac, made once.
    var deviceId: String = "phone-" + UUID().uuidString.lowercased()
    /// The Mac this phone talks to, at its own address (SMOODEV-4311).
    var tailnetMac: TailnetMac?
    /// Dev mode: the mock's device id from its `flow.pair.ok`, so a pairing made
    /// against the mock is found again on reconnect (SMOODEV-3141).
    var mockDaemonDevice: String?
    /// Dev mode: talk to the mock flow server. Debug builds start here; Connect flips it.
    var useMock: Bool = FlowSettings.debugBuild
    var mockURL: String = "ws://localhost:8787/ws"

    static var debugBuild: Bool {
        #if DEBUG
            true
        #else
            false
        #endif
    }
}

/// A paired Mac at its own address.
struct TailnetMac: Codable, Sendable, Equatable {
    var device: String
    /// `https://<machine>.<tailnet>.ts.net`, from the pairing link.
    var address: URL

    /// The daemon's socket for paired phones.
    var socket: URL? {
        guard var parts = URLComponents(url: address, resolvingAgainstBaseURL: false) else { return nil }
        parts.scheme = parts.scheme == "https" ? "wss" : "ws"
        parts.path = "/api/flow/phone"
        return parts.url
    }
}

struct FlowSettingsStore {
    static let key = "smoothflow.settings"
    let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) { self.defaults = defaults }

    /// The store for this process: the standard defaults, or — under the UI
    /// tests (`SMOOTHFLOW_UI_TEST=1`) — a throwaway suite wiped on every launch,
    /// so a test run never reads or rewrites the user's saved settings.
    static func forProcess(_ env: [String: String] = ProcessInfo.processInfo.environment) -> FlowSettingsStore {
        guard env["SMOOTHFLOW_UI_TEST"] == "1", let suite = UserDefaults(suiteName: "ai.smoo.smoothflow.uitest") else { return FlowSettingsStore() }
        suite.removePersistentDomain(forName: "ai.smoo.smoothflow.uitest")
        return FlowSettingsStore(defaults: suite)
    }

    func load() -> FlowSettings {
        guard let data = defaults.data(forKey: Self.key), let s = try? JSONDecoder().decode(FlowSettings.self, from: data) else {
            let fresh = FlowSettings()
            save(fresh)
            return fresh
        }
        return s
    }

    func save(_ settings: FlowSettings) {
        guard let data = try? JSONEncoder().encode(settings) else { return }
        defaults.set(data, forKey: Self.key)
    }
}

/// What the whole app shares: its settings and the links waiting to be opened.
@MainActor
@Observable
final class FlowEnvironment {
    /// The one instance, reachable from the AppDelegate (a tapped notification).
    nonisolated(unsafe) static var current: FlowEnvironment?

    let store: FlowSettingsStore
    var settings: FlowSettings
    /// A deep-linked session (`smoothflow://session/<id>`) waiting to be shown.
    var pendingSessionId: String?
    /// A question about the Mac's apps waits: go to where the agent is.
    var pendingMac = false
    /// Where Apple reaches this phone, once it said so.
    var pushToken: String?
    /// A pairing link (`smoothflow://pair?…`, from the Camera app) waiting for the Pair screen.
    var pendingPairingLink: PairingLink?
    /// The code from the vault's window on the Mac (`smoothflow://approvals?…`).
    var pendingApprovalLink: PhoneApproval.Link?

    init(store: FlowSettingsStore = .forProcess()) {
        self.store = store
        var loaded = store.load()
        // UI tests: `SMOOTHFLOW_MOCK_URL` points the app at a mock flow server for
        // this launch only (nothing persisted — see FlowSettingsStore.forProcess).
        if let mock = ProcessInfo.processInfo.environment["SMOOTHFLOW_MOCK_URL"], !mock.isEmpty {
            loaded.useMock = true
            loaded.mockURL = mock
        }
        settings = loaded
        // Dev/screenshot hook: `SIMCTL_CHILD_SMOOTHFLOW_OPEN_SESSION=<id> xcrun simctl launch …`
        // opens straight into a session, the same path a push tap takes.
        pendingSessionId = ProcessInfo.processInfo.environment["SMOOTHFLOW_OPEN_SESSION"]
        // A UI test's tap on a notification, which it can't get from Apple.
        if let tapped = ProcessInfo.processInfo.environment["SMOOTHFLOW_TAPPED"].flatMap(URL.init(string:)) { open(notification: tapped) }
        Self.current = self
    }

    func persist() { store.save(settings) }

    /// A tapped notification. A sign-in needs nothing here: its question comes up by itself.
    func open(notification url: URL) {
        if let id = FlowDeepLink.sessionId(from: url) { pendingSessionId = id }
        if url.scheme == "smoothflow", url.host == "mac" { pendingMac = true }
    }
}

/// `smoothflow://session/<id>` — from a push tap or any link.
enum FlowDeepLink {
    static func sessionId(from url: URL) -> String? {
        guard url.scheme == "smoothflow", url.host == "session" else { return nil }
        let id = url.pathComponents.dropFirst().first ?? ""
        return id.isEmpty ? nil : id
    }
}
