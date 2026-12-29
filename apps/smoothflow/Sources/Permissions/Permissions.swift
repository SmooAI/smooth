import AppKit
import EventKit
import Foundation
import UserNotifications

enum PermissionKind: String, CaseIterable, Identifiable {
    case notifications, calendar, reminders, automation, useApps, seeScreen, fullDiskAccess
    var id: String { rawValue }

    var title: String {
        switch self {
        case .notifications: "Notifications"
        case .calendar: "Calendar"
        case .reminders: "Reminders"
        case .automation: "Messages"
        case .useApps: "Use Mac apps"
        case .seeScreen: "See the screen"
        case .fullDiskAccess: "Full Disk Access"
        }
    }

    var isOptional: Bool { self != .notifications }

    /// "skip this if your agents don't use …"
    var whatIsUsed: String {
        switch self {
        case .useApps: "your apps"
        case .seeScreen: "pictures of your apps and you don't want this screen on your iPhone"
        case .fullDiskAccess: "protected files"
        default: title
        }
    }

    var why: String {
        switch self {
        case .notifications: "Hear right away when an agent asks a question, needs approval, or finishes."
        case .calendar: "Let agents check your schedule and book time for you."
        case .reminders: "Let agents read your reminders and add follow-ups."
        case .automation: "Let agents read and send texts through the Messages app."
        case .useApps: "Let agents read, click and type in apps you choose, after asking you about each one. Also lets an iPhone you allowed control this Mac."
        case .seeScreen: "See this screen on your iPhone, and let agents take a picture of an app you allowed. Each iPhone needs your yes here first."
        case .fullDiskAccess: "Let agents read Mail, Safari, and other protected folders on this Mac."
        }
    }

    var actionLabel: String {
        switch self {
        case .notifications: "Turn on notifications"
        case .calendar: "Allow Calendar"
        case .reminders: "Allow Reminders"
        case .automation: "Allow Messages"
        case .useApps, .seeScreen, .fullDiskAccess: "Open System Settings"
        }
    }

    /// The app macOS must allow. Agents can use whatever SmoothFlow itself is
    /// allowed, without anyone being asked, so using apps and seeing the screen
    /// belong to SmoothFlow Guard, which does ask.
    var holder: (name: String, url: URL) {
        switch self {
        case .useApps, .seeScreen: ("SmoothFlow Guard", GuardLink.bundle)
        default: ("SmoothFlow", Bundle.main.bundleURL)
        }
    }

    /// macOS 27.3 stopped taking a dropped app in some of its lists.
    var takesDrop: Bool { takesDrop(on: ProcessInfo.processInfo.operatingSystemVersion) }

    func takesDrop(on os: OperatingSystemVersion) -> Bool {
        self == .useApps || (os.majorVersion, os.minorVersion) < (27, 3)
    }

    /// Plain-English steps when macOS requires flipping the switch in System Settings.
    var settingsSteps: [String] {
        switch self {
        case .fullDiskAccess, .useApps, .seeScreen:
            [
                "Click Open System Settings. A small card appears with it.",
                takesDrop ? "Drag \(holder.name) from the card into the list, or switch it on if it is already there." : "Switch on \(holder.name) in the list, or click + and choose it.",
                "That's all: this page notices by itself.",
            ]
        default:
            []
        }
    }

    /// `x-apple.systempreferences:` deep link for the pane.
    var settingsURL: URL {
        let anchor: String
        switch self {
        case .notifications: anchor = "com.apple.Notifications-Settings.extension"
        case .calendar: anchor = "com.apple.preference.security?Privacy_Calendars"
        case .reminders: anchor = "com.apple.preference.security?Privacy_Reminders"
        case .fullDiskAccess: anchor = "com.apple.preference.security?Privacy_AllFiles"
        case .automation: anchor = "com.apple.preference.security?Privacy_Automation"
        case .useApps: anchor = "com.apple.preference.security?Privacy_Accessibility"
        case .seeScreen: anchor = "com.apple.preference.security?Privacy_ScreenCapture"
        }
        return URL(string: "x-apple.systempreferences:\(anchor)")!
    }
}

enum PermissionStatus: String {
    case granted, denied, notDetermined, unknown
    var symbol: String {
        switch self {
        case .granted: "●"
        case .denied: "●"
        case .notDetermined: "○"
        case .unknown: "◌"
        }
    }

    var plainLabel: String {
        switch self {
        case .granted: "On"
        case .denied: "Off"
        case .notDetermined, .unknown: "Not set"
        }
    }
}

/// Live TCC status + the asks. Every ask runs from the app's MAIN executable —
/// that is the whole reason the daemon is our child and not a terminal's.
@MainActor
final class Permissions: ObservableObject {
    @Published private(set) var status: [PermissionKind: PermissionStatus] = [:]
    /// What a CHILD process sees for Calendar (proves inheritance).
    @Published private(set) var childCalendarReport: String = "not checked"
    /// What SmoothFlow itself holds although only its Guard should: agents get
    /// it too, without a question.
    @Published private(set) var heldTooMuch: Set<PermissionKind> = []
    private lazy var card = PermissionCard(permissions: self)
    /// macOS's question about Messages is open.
    @Published private(set) var isAskingMessages = false
    /// Why the last ask about Messages got no answer.
    @Published private(set) var messagesNote: String?

    private let eventStore = EKEventStore()
    /// Holds "Use Mac apps" and "See the screen", which agents must not inherit from us.
    let helper = GuardLink()

    /// The checks that macOS may keep waiting, for hours when its permission
    /// service is stuck. Never run on the main thread: the app must still open.
    private let slowChecks: @Sendable () -> [PermissionKind: PermissionStatus]
    /// At most one runs, so a stuck service holds one thread and no more.
    private var checking = false
    private var checkAgain = false

    /// Asks macOS about Messages and returns once the person has answered.
    private let askMessages: () async -> PermissionStatus
    private let defaults: UserDefaults
    static let messagesKey = "messagesPermission"
    nonisolated static let messagesApp = "com.apple.MobileSMS"

    init(slowChecks: @escaping @Sendable () -> [PermissionKind: PermissionStatus] = {
        [.fullDiskAccess: Permissions.fullDiskAccessProbe(), .automation: Permissions.automationProbe(bundleId: Permissions.messagesApp)]
    }, askMessages: @escaping () async -> PermissionStatus = { await Permissions.askForMessages() }, defaults: UserDefaults = .standard) {
        self.slowChecks = slowChecks
        self.askMessages = askMessages
        self.defaults = defaults
    }

    private func refreshSlow() {
        guard !checking else { checkAgain = true; return }
        checking = true
        let checks = slowChecks
        DispatchQueue.global(qos: .utility).async {
            let found = checks()
            // Only reads: SmoothFlow must never ask for these two itself.
            let held = Self.tooMuch(apps: AXIsProcessTrusted(), screen: CGPreflightScreenCaptureAccess())
            Task { @MainActor in
                if self.heldTooMuch != held { self.heldTooMuch = held }
                var found = found
                if let messages = found[.automation] { found[.automation] = self.remembered(messages) }
                self.status.merge(found) { _, new in new }
                self.checking = false
                if self.checkAgain {
                    self.checkAgain = false
                    self.refreshSlow()
                }
            }
        }
    }

    /// macOS only says whether Messages is allowed while Messages is open, so
    /// its last answer stands until the next one.
    private func remembered(_ found: PermissionStatus) -> PermissionStatus {
        guard found == .unknown else {
            defaults.set(found.rawValue, forKey: Self.messagesKey)
            return found
        }
        return defaults.string(forKey: Self.messagesKey).flatMap(PermissionStatus.init) ?? .unknown
    }

    private func requestMessages() {
        guard !isAskingMessages else { return }
        isAskingMessages = true
        messagesNote = nil
        Task {
            let answer = await askMessages()
            isAskingMessages = false
            status[.automation] = remembered(answer)
            if answer != .granted, answer != .denied {
                messagesNote = "macOS didn't answer. Open Messages, then try again."
            }
        }
    }

    func refresh() {
        status[.calendar] = Self.map(EKEventStore.authorizationStatus(for: .event))
        status[.reminders] = Self.map(EKEventStore.authorizationStatus(for: .reminder))
        refreshSlow()
        Task {
            await helper.refresh()
            // macOS doesn't say whether it was ever asked.
            status[.useApps] = helper.status?.canUseApps == true ? .granted : .notDetermined
            status[.seeScreen] = helper.status?.canSeeScreen == true ? .granted : .notDetermined
        }
        UNUserNotificationCenter.current().getNotificationSettings { settings in
            let s: PermissionStatus = switch settings.authorizationStatus {
            case .authorized, .provisional, .ephemeral: .granted
            case .denied: .denied
            case .notDetermined: .notDetermined
            @unknown default: .unknown
            }
            Task { @MainActor in self.status[.notifications] = s }
        }
    }

    func request(_ kind: PermissionKind) {
        switch kind {
        case .notifications:
            UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in
                Task { @MainActor in self.refresh() }
            }
        case .calendar:
            eventStore.requestFullAccessToEvents { granted, error in
                Task { @MainActor in
                    self.childCalendarReport = "calendar request → granted=\(granted)" + (error.map { " error: \($0)" } ?? "")
                    self.refresh()
                }
            }
        case .reminders:
            eventStore.requestFullAccessToReminders { granted, error in
                Task { @MainActor in
                    self.childCalendarReport = "reminders request → granted=\(granted)" + (error.map { " error: \($0)" } ?? "")
                    self.refresh()
                }
            }
        case .useApps, .seeScreen, .fullDiskAccess:
            guide(kind)
        case .automation:
            requestMessages()
        }
    }

    /// System Settings at the right list, with the card to drag from.
    /// macOS's own question would cover the list, so it stays the way out.
    func guide(_ kind: PermissionKind) {
        openSettings(kind)
        card.show(kind)
        if !kind.takesDrop { askMacOS(kind) }
    }

    /// Lets macOS ask, which also puts the Guard in its list.
    func askMacOS(_ kind: PermissionKind) {
        guard kind == .useApps || kind == .seeScreen else { return }
        Task { await helper.permit(screen: kind == .seeScreen) }
    }

    nonisolated static func tooMuch(apps: Bool, screen: Bool) -> Set<PermissionKind> {
        var held: Set<PermissionKind> = []
        if apps { held.insert(.useApps) }
        if screen { held.insert(.seeScreen) }
        return held
    }

    func openSettings(_ kind: PermissionKind) { NSWorkspace.shared.open(kind.settingsURL) }

    /// Post a real sample notification so the user can see what an agent ping looks like.
    func sendSampleNotification() {
        let content = UNMutableNotificationContent()
        content.title = "bob has a question"
        content.body = "Redis or memory?"
        content.sound = .default
        let req = UNNotificationRequest(identifier: "smoothflow.sample", content: content, trigger: nil)
        UNUserNotificationCenter.current().add(req)
    }

    /// Run the daemon's own calendar probe as a child and report what it saw.
    /// A child cannot ASK (macOS only prompts an app's main executable) but it
    /// inherits the app's grant — this is how we prove that empirically.
    func probeChildCalendar(daemonBinary: String?) {
        guard let daemonBinary else { childCalendarReport = "no smooth-daemon binary to probe with"; return }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: daemonBinary)
        p.arguments = ["tcc", "calendar"]
        let pipe = Pipe()
        p.standardOutput = pipe
        p.standardError = pipe
        do {
            try p.run()
            p.waitUntilExit()
            let out = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
            childCalendarReport = "child `smooth-daemon tcc calendar` → " + out.trimmingCharacters(in: .whitespacesAndNewlines)
        } catch {
            childCalendarReport = "probe failed: \(error.localizedDescription)"
        }
    }

    // MARK: probes (pure; testable)

    static func map(_ s: EKAuthorizationStatus) -> PermissionStatus {
        switch s {
        case .fullAccess, .authorized: .granted
        case .writeOnly: .granted
        case .denied, .restricted: .denied
        case .notDetermined: .notDetermined
        @unknown default: .unknown
        }
    }

    /// FDA has no query API. Reading a TCC-protected file either works
    /// (granted) or fails with EPERM (denied). Files that do not exist prove
    /// nothing, so we try several.
    nonisolated static func fullDiskAccessProbe(home: URL = FileManager.default.homeDirectoryForCurrentUser) -> PermissionStatus {
        let probes = ["Library/Safari/Bookmarks.plist", "Library/Mail", "Library/Messages/chat.db", "Library/Application Support/com.apple.TCC/TCC.db"]
        for rel in probes {
            let path = home.appendingPathComponent(rel).path
            var isDir: ObjCBool = false
            guard FileManager.default.fileExists(atPath: path, isDirectory: &isDir) else { continue }
            if isDir.boolValue {
                if (try? FileManager.default.contentsOfDirectory(atPath: path)) != nil { return .granted }
                if errno == EPERM { return .denied }
                return .denied
            }
            if FileManager.default.isReadableFile(atPath: path), let h = FileHandle(forReadingAtPath: path) {
                try? h.close()
                return .granted
            }
            return .denied
        }
        return .unknown
    }

    /// `AEDeterminePermissionToAutomateTarget` with askUserIfNeeded=false does
    /// not prompt; with true it waits for the person's answer, so never on the
    /// main thread. -600 (procNotFound) when the target is not running.
    nonisolated static func automationProbe(bundleId: String, asking: Bool = false) -> PermissionStatus {
        let target = NSAppleEventDescriptor(bundleIdentifier: bundleId)
        guard let ptr = target.aeDesc else { return .unknown }
        var desc = ptr.pointee
        let err = AEDeterminePermissionToAutomateTarget(&desc, typeWildCard, typeWildCard, asking)
        switch Int(err) {
        case 0: return .granted
        case -1743: return .denied
        case -1744: return .notDetermined
        default: return .unknown
        }
    }

    /// macOS only asks about an app that is open, so Messages is opened first,
    /// behind the other windows.
    static func askForMessages() async -> PermissionStatus {
        if NSRunningApplication.runningApplications(withBundleIdentifier: messagesApp).isEmpty {
            guard let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: messagesApp) else { return .unknown }
            let quietly = NSWorkspace.OpenConfiguration()
            quietly.activates = false
            _ = try? await NSWorkspace.shared.openApplication(at: app, configuration: quietly)
        }
        // A just opened app needs a moment before macOS finds it.
        for _ in 0 ..< 20 {
            let answer = await withCheckedContinuation { done in
                DispatchQueue.global(qos: .userInitiated).async {
                    done.resume(returning: automationProbe(bundleId: messagesApp, asking: true))
                }
            }
            if answer != .unknown { return answer }
            try? await Task.sleep(for: .milliseconds(250))
        }
        return .unknown
    }
}
