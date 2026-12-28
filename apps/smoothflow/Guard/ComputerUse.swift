import AppKit
import SwiftUI

/// Agents using this Mac's apps: asks the person per app, shows who is at work, and
/// stops them. The work itself is `ComputerEngine`'s, one call at a time.
final class ComputerUse: ObservableObject, @unchecked Sendable {
    struct Question: Identifiable, Equatable {
        var id = UUID()
        var agent: String
        var app: String
        var bundleId: String
        var isSensitive: Bool
    }

    struct Work: Equatable {
        var agent: String
        var app: String
    }

    @Published private(set) var question: Question?
    @Published private(set) var work: Work?

    private let engine = ComputerEngine()
    private let queue = DispatchQueue(label: "ai.smoo.smoothflow.computer", qos: .userInitiated)
    /// Guards the policy, the questions and `stops`; signalled by an answer.
    private let lock = NSCondition()
    private var policy = ComputerPolicy()
    /// The first is on screen. One stays until it is answered or old, so that the
    /// person can answer after the agent stopped waiting.
    private var questions: [(q: Question, at: Date)] = []
    private static let questionLasts: TimeInterval = 10 * 60
    /// Raised by Stop: work asked for before it is refused.
    private var stops = 0
    private var quiet: DispatchWorkItem?
    private let now: @Sendable () -> Date
    private var server: ComputerServer?
    /// Shorter than a harness waits for a tool, so that the agent hears why.
    var patience: TimeInterval = 45

    private let vault: VaultKeeper?

    private let screen: ScreenShare?

    init(vault: VaultKeeper? = nil, screen: ScreenShare? = nil, now: @escaping @Sendable () -> Date = { Date() }) {
        self.vault = vault
        self.screen = screen
        self.now = now
    }

    func start() {
        let s = ComputerServer { [weak self] method, agent, params in
            guard let self else { throw ComputerError("SmoothFlow Guard is closing") }
            if let vault = self.vault, method.hasPrefix("vault.") { return try vault.handle(method, agent: agent, params) }
            return try self.handle(method, agent: agent, params)
        }
        do { try s.start(); server = s } catch { NSLog("computer use is off: \(error)") }
    }

    func end() { server?.stop(); server = nil }

    // MARK: requests

    /// macOS tells a running app nothing new about the screen permission, but
    /// it shows the names of other apps' windows as soon as it is given.
    private static func seesWindowNames() -> Bool {
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        return seesWindowNames(windows, me: getpid())
    }

    static func seesWindowNames(_ windows: [[String: Any]], me: pid_t) -> Bool {
        windows.contains {
            guard let pid = $0[kCGWindowOwnerPID as String] as? pid_t, pid != me, $0[kCGWindowLayer as String] as? Int == 0 else { return false }
            return ($0[kCGWindowName as String] as? String)?.isEmpty == false
        }
    }

    private static let acting: Set<String> = ["click", "type", "key", "scroll", "menu"]

    func handle(_ method: String, agent: String, _ p: ComputerServer.Params) throws -> Any {
        let stopsBefore = lock.withLock { stops }
        switch method {
        case "status":
            return ["access": AXIsProcessTrusted(), "screen": CGPreflightScreenCaptureAccess(), "screenAfterRestart": Self.seesWindowNames(), "always": lock.withLock { policy.always.sorted() }] as [String: Any]
        // Both are open to any program: one only makes macOS ask the person, the other takes a permission away.
        case "permit":
            if p["what"] as? String == "screen" {
                CGRequestScreenCaptureAccess()
            } else {
                _ = AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary)
            }
            return ["asked": true]
        case "forget":
            let id = try text(p, "app")
            lock.withLock { _ = policy.always.remove(id) }
            return ["forgotten": true]
        // Names only, and taking a permission away: open to any program, as above.
        case "phones":
            return ["phones": (screen?.allowed ?? []).map { ["id": $0.id, "name": $0.name, "since": $0.since.timeIntervalSince1970] as [String: Any] }]
        case "phones.forget":
            try screen?.forget(text(p, "phone"))
            return ["forgotten": true]
        case "apps":
            return ComputerEngine.running().map { a -> String in
                switch lock.withLock({ policy.access(agent: agent, bundleId: a.bundleId, isActing: true, own: Bundle.main.bundleIdentifier, now: now()) }) {
                case .allowed: "\(a.name)  <\(a.bundleId)>  allowed"
                case .ask: "\(a.name)  <\(a.bundleId)>"
                case let .refused(why): "\(a.name)  <\(a.bundleId)>  not for agents: \(why)"
                }
            }.joined(separator: "\n")
        case "open":
            let wanted = try text(p, "app")
            guard let found = ComputerEngine.location(of: wanted) else { throw ComputerError("no app called \(wanted) on this Mac") }
            let name = found.url.deletingPathExtension().lastPathComponent
            try allow(agent, app: name, bundleId: found.bundleId, isActing: false)
            try run(stopsBefore, agent, name) { try ComputerEngine.open(found.url) }
            return "\(name) is open"
        default:
            break
        }
        let app = try ComputerEngine.find(text(p, "app"), in: ComputerEngine.running())
        // Before the person is asked for something that can't work yet.
        guard method == "screenshot" || AXIsProcessTrusted() else { throw ComputerError(ComputerEngine.needsAccess) }
        guard method != "screenshot" || CGPreflightScreenCaptureAccess() else { throw ComputerError(ComputerEngine.needsScreen) }
        try allow(agent, app: app.name, bundleId: app.bundleId, isActing: Self.acting.contains(method))
        return try run(stopsBefore, agent, app.name) { [engine] in
            let ref = p["ref"] as? String
            switch method {
            case "snapshot": return try engine.snapshot(app, find: p["find"] as? String)
            case "screenshot":
                let shot = try engine.screenshot(app)
                return ["path": shot.path, "width": Int(shot.size.width), "height": Int(shot.size.height)] as [String: Any]
            case "click":
                let point = (p["x"] as? Double).flatMap { x in (p["y"] as? Double).map { CGPoint(x: x, y: $0) } }
                try engine.click(app, ref: ref, point: point, count: p["count"] as? Int ?? 1, isRight: p["right"] as? Bool ?? false)
                return "clicked"
            case "type":
                try engine.type(app, ref: ref, text: self.text(p, "text"), isAdding: p["add"] as? Bool ?? false)
                return "typed"
            case "key":
                try engine.key(app, self.text(p, "key"))
                return "pressed"
            case "scroll":
                try engine.scroll(app, ref: ref, pages: p["pages"] as? Double ?? 1)
                return "scrolled"
            case "menu":
                return try engine.menu(app, path: p["path"] as? [String] ?? [])
            default:
                throw ComputerError("unknown request \(method): is SmoothFlow up to date?")
            }
        }
    }

    private func text(_ p: ComputerServer.Params, _ key: String) throws -> String {
        guard let s = p[key] as? String, !s.isEmpty else { throw ComputerError("\(key) is missing") }
        return s
    }

    private func run<T>(_ stopsBefore: Int, _ agent: String, _ app: String, _ body: () throws -> T) throws -> T {
        show(Work(agent: agent, app: app))
        defer { goQuiet() }
        return try queue.sync {
            guard lock.withLock({ stops }) == stopsBefore else { throw ComputerError("your user pressed Stop. Don't go on with this; ask them what they want.") }
            return try body()
        }
    }

    // MARK: asking

    /// Returns when the person said yes; throws when not, or not yet.
    func allow(_ agent: String, app: String, bundleId: String, isActing: Bool) throws {
        lock.lock()
        defer { lock.unlock() }
        let until = Date() + patience
        while true {
            switch policy.access(agent: agent, bundleId: bundleId, isActing: isActing, own: Bundle.main.bundleIdentifier, now: now()) {
            case .allowed: return
            case let .refused(why): throw ComputerError("agents can't use \(app): \(why)")
            case let .ask(isSensitive):
                questions.removeAll { now().timeIntervalSince($0.at) > Self.questionLasts }
                if !questions.contains(where: { $0.q.agent == agent && $0.q.bundleId == bundleId }) {
                    questions.append((Question(agent: agent, app: app, bundleId: bundleId, isSensitive: isSensitive), now()))
                }
                showQuestion()
            }
            guard lock.wait(until: until) else {
                throw ComputerError("your user hasn't answered yet whether you may use \(app). The question stays on their screen: tell them, then try again.")
            }
        }
    }

    @MainActor func answer(_ a: ComputerPolicy.Answer) {
        guard let q = question else { return }
        lock.withLock {
            policy.answer(a, agent: q.agent, bundleId: q.bundleId, now: now())
            // "Until SmoothFlow quits" answers it for the other agents too.
            questions.removeAll { $0.q.id == q.id || (a == .always && !q.isSensitive && $0.q.bundleId == q.bundleId) }
            question = questions.first?.q
            lock.broadcast()
        }
    }

    /// With the lock held.
    private func showQuestion() {
        let first = questions.first
        DispatchQueue.main.async {
            if self.question != first?.q { self.question = first?.q }
        }
        guard let first else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.questionLasts) { [weak self] in
            guard let self else { return }
            lock.withLock {
                self.questions.removeAll { $0.q.id == first.q.id }
                self.showQuestion()
            }
        }
    }

    @MainActor func stop() {
        let agent = work?.agent
        lock.withLock {
            stops += 1
            if let agent { policy.stop(agent: agent) }
        }
        work = nil
    }

    // MARK: showing

    private func show(_ w: Work) {
        DispatchQueue.main.async {
            self.quiet?.cancel()
            if self.work != w { self.work = w }
        }
    }

    /// The agent thinks between two steps: it is still at it.
    private func goQuiet() {
        DispatchQueue.main.async {
            let item = DispatchWorkItem { self.work = nil }
            self.quiet?.cancel()
            self.quiet = item
            DispatchQueue.main.asyncAfter(deadline: .now() + 15, execute: item)
        }
    }
}
