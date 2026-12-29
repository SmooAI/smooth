import AppKit
import Combine
import SwiftUI

/// Agents using this Mac's apps: asks the person per app, shows who is at work, and
/// stops them or lets the person take over, here or on their phone. The work itself is
/// `ComputerEngine`'s, one call at a time.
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
    /// The person has taken over: agents wait.
    @Published private(set) var isHeld = false

    private let engine = ComputerEngine()
    private let queue = DispatchQueue(label: "ai.smoo.smoothflow.computer", qos: .userInitiated)
    /// Guards the policy, the questions and everything below; signalled by an answer, and
    /// when agents may go on or have to stop.
    private let lock = NSCondition()
    private var policy = ComputerPolicy()
    /// The first is on screen. One stays until it is answered or old, so that the
    /// person can answer after the agent stopped waiting.
    private var questions: [(q: Question, at: Date)] = []
    private static let questionLasts: TimeInterval = 10 * 60
    /// Raised by Stop: work asked for before it is refused.
    private var stops = 0
    private var isHolding = false
    /// Only then is a phone missed when it is gone.
    private var isHeldByPhone = false
    private var phoneHeard = Date.distantPast
    /// Without a word from the phone that took over for this long, it is a Stop.
    static let phoneLasts: TimeInterval = 10 * 60
    /// Raised when the person's turn ends. What an agent saw before that may have changed.
    private var turns = 0
    /// agent + app → the turn in which the agent last saw it.
    private var seen: [String: Int] = [:]
    /// What the last agent used, for the phone to look at.
    private var last: ComputerEngine.App?
    private var phones: [UUID: Phone] = [:]
    private var quiet: DispatchWorkItem?
    private var ticks: DispatchSourceTimer?
    private var changes: Set<AnyCancellable> = []
    private let looking = DispatchQueue(label: "ai.smoo.smoothflow.computer.phone", qos: .userInitiated)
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
        screen?.desk = self
        Publishers.CombineLatest3($question, $work, $isHeld).receive(on: DispatchQueue.main).sink { [weak self] _ in MainActor.assumeIsolated { self?.tellPhones() } }.store(in: &changes)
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
    private static let reading: Set<String> = ["snapshot", "screenshot"]

    func handle(_ method: String, agent: String, _ p: ComputerServer.Params) throws -> Any {
        let stopsBefore = lock.withLock { stops }, until = Date() + patience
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
        // Names only, for the phone's Home. Answers and Stop come over the phone's sealed line.
        case "now":
            var out = DispatchQueue.main.sync { nowInNames }
            // Only that a sign-in waits for the phone, and whether somebody is at the Mac: a
            // notification is for a person who isn't (SMOODEV-4340).
            if let id = vault?.waitsForThePhone { out["signIn"] = id }
            if let any = CGEventType(rawValue: ~0) { out["idle"] = CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: any) }
            return out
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
            try waitForThePerson(stopsBefore, until)
            try allow(agent, app: name, bundleId: found.bundleId, isActing: false, until: until)
            try run(method, stopsBefore, until, agent, name, found.bundleId) {
                try ComputerEngine.open(found.url)
                if let app = ComputerEngine.running().first(where: { $0.bundleId == found.bundleId }) { used(app) }
            }
            return "\(name) is open"
        default:
            break
        }
        let app = try ComputerEngine.find(text(p, "app"), in: ComputerEngine.running())
        // Before the person is asked for something that can't work yet.
        guard method == "screenshot" || AXIsProcessTrusted() else { throw ComputerError(ComputerEngine.needsAccess) }
        guard method != "screenshot" || CGPreflightScreenCaptureAccess() else { throw ComputerError(ComputerEngine.needsScreen) }
        lock.withLock { seen[Self.key(agent, app.bundleId)] = seen[Self.key(agent, app.bundleId)] ?? turns }
        try waitForThePerson(stopsBefore, until)
        try allow(agent, app: app.name, bundleId: app.bundleId, isActing: Self.acting.contains(method), until: until)
        return try run(method, stopsBefore, until, agent, app.name, app.bundleId) { [engine] in
            used(app)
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

    /// On the main thread.
    var nowInNames: [String: Any] {
        var out: [String: Any] = ["held": isHeld]
        if let work { out["work"] = ["agent": work.agent, "app": work.app] }
        if let question { out["question"] = ["agent": question.agent, "app": question.app] }
        return out
    }

    private func text(_ p: ComputerServer.Params, _ key: String) throws -> String {
        guard let s = p[key] as? String, !s.isEmpty else { throw ComputerError("\(key) is missing") }
        return s
    }

    func run<T>(_ method: String, _ stopsBefore: Int, _ until: Date, _ agent: String, _ app: String, _ bundleId: String, _ body: () throws -> T) throws -> T {
        show(Work(agent: agent, app: app))
        defer { goQuiet() }
        let key = Self.key(agent, bundleId)
        while true {
            try waitForThePerson(stopsBefore, until)
            let done = try queue.sync { () -> T? in
                // The person may have taken over while another agent's call ran.
                let turn = try lock.withLock { () -> Int? in
                    guard stops == stopsBefore else { throw Self.stopped }
                    if !isHolding, Self.acting.contains(method), let before = seen[key], before < turns {
                        throw ComputerError("your user used the Mac meanwhile, so \(app) may look different now: take a new snapshot and go on from there.")
                    }
                    return isHolding ? nil : turns
                }
                guard let turn else { return nil }
                let out = try body()
                if Self.reading.contains(method) { lock.withLock { seen[key] = turn } }
                return out
            }
            if let done { return done }
        }
    }

    private static let stopped = ComputerError("your user pressed Stop. Don't go on with this; ask them what they want.")
    private static func key(_ agent: String, _ bundleId: String) -> String { agent + "\n" + bundleId }
    private func used(_ app: ComputerEngine.App) { lock.withLock { last = app } }

    /// Returns once agents may go on.
    private func waitForThePerson(_ stopsBefore: Int, _ until: Date) throws {
        lock.lock()
        defer { lock.unlock() }
        while true {
            guard stops == stopsBefore else { throw Self.stopped }
            guard isHolding else { return }
            guard lock.wait(until: until) else {
                throw ComputerError("your user took over and uses the Mac themselves now. Don't try again right away; once they hand it back, take a new snapshot.")
            }
        }
    }

    // MARK: asking

    /// Returns when the person said yes; throws when not, or not yet.
    func allow(_ agent: String, app: String, bundleId: String, isActing: Bool, until: Date? = nil) throws {
        lock.lock()
        defer { lock.unlock() }
        let until = until ?? Date() + patience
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

    /// With an id, only while that question is the one shown.
    @MainActor func answer(_ a: ComputerPolicy.Answer, to id: UUID? = nil) {
        guard let q = question, id == nil || id == q.id else { return }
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
            // Held without a name to it, a Stop is for all of them.
            if let agent { policy.stop(agent: agent) } else if isHolding { policy.stopAll() }
            endHold()
            last = nil
        }
        (work, isHeld) = (nil, false)
    }

    // MARK: taking over

    /// Agents wait from here on, and the person finds in front what they were using.
    @MainActor func takeOver(byPhone: Bool = false) {
        let app = lock.withLock { () -> ComputerEngine.App? in
            guard !isHolding else { return nil }
            (isHolding, isHeldByPhone, phoneHeard) = (true, byPhone, now())
            return last
        }
        isHeld = true
        quiet?.cancel()
        // After the call that runs now.
        if let app { queue.async { [engine] in engine.raise(app) } }
    }

    @MainActor func handBack() {
        lock.withLock { endHold() }
        isHeld = false
        goQuiet()
    }

    /// With the lock held.
    private func endHold() {
        if isHolding { turns += 1 }
        (isHolding, isHeldByPhone) = (false, false)
        lock.broadcast()
    }

    /// While the person held it they went away: a Stop, and nobody goes on without a new yes.
    @MainActor func leftAlone() {
        guard lock.withLock({ isHolding }) else { return }
        lock.withLock { policy.stopAll() }
        stop()
    }

    @MainActor private func leaveIfPhoneIsGone() {
        if lock.withLock({ isHolding && isHeldByPhone && now().timeIntervalSince(phoneHeard) >= Self.phoneLasts }) { leftAlone() }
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
            guard !self.isHeld else { return }
            let item = DispatchWorkItem { self.work = nil }
            self.quiet?.cancel()
            self.quiet = item
            DispatchQueue.main.asyncAfter(deadline: .now() + 15, execute: item)
        }
    }
}

// MARK: - the phone

extension ComputerUse: AgentDesk {
    final class Phone: @unchecked Sendable {
        /// Its own: a slow phone holds up only itself.
        private let queue = DispatchQueue(label: "ai.smoo.smoothflow.computer.tell")
        private let tell: @Sendable (ScreenTalk.Agents, AgentWindow?) -> Void
        /// Used on `looking` only.
        private var told: (ScreenTalk.Agents, AgentWindow?)?

        init(_ tell: @escaping @Sendable (ScreenTalk.Agents, AgentWindow?) -> Void) { self.tell = tell }

        func hear(_ a: ScreenTalk.Agents, _ w: AgentWindow?) {
            guard told?.0 != a || told?.1 != w else { return }
            told = (a, w)
            queue.async { [tell] in tell(a, w) }
        }
    }

    func phoneCame(_ id: UUID, _ tell: @escaping @Sendable (ScreenTalk.Agents, AgentWindow?) -> Void) {
        DispatchQueue.main.async {
            // One that comes too late finds it stopped.
            self.leaveIfPhoneIsGone()
            self.lock.withLock { (self.phones[id], self.phoneHeard) = (Phone(tell), self.now()) }
            self.tellPhones()
        }
    }

    func phoneLeft(_ id: UUID) { DispatchQueue.main.async { self.lock.withLock { self.phones[id] = nil } } }

    func phoneSaid(_ id: UUID, _ m: ScreenTalk.FromPhone) {
        DispatchQueue.main.async {
            self.leaveIfPhoneIsGone()
            guard self.lock.withLock({
                guard self.phones[id] != nil else { return false }
                self.phoneHeard = self.now()
                return true
            }) else { return }
            switch m {
            case let .answer(q, a):
                guard let shown = self.question, shown.id == q, !(shown.isSensitive && a == .always) else { return }
                self.answer(a.policy, to: q)
            case .stopAgents: self.stop()
            case .takeOver: self.takeOver(byPhone: true)
            case .handBack: self.handBack()
            default: break
            }
        }
    }

    /// Whatever changed, and where the window is now, which nobody tells.
    @MainActor private func tellPhones() {
        leaveIfPhoneIsGone()
        let (phones, last, isHolding) = lock.withLock { (Array(self.phones.values), self.last, self.isHolding) }
        let needsTicks = !phones.isEmpty || isHolding
        if needsTicks, ticks == nil {
            let t = DispatchSource.makeTimerSource(queue: .main)
            t.schedule(deadline: .now() + 0.25, repeating: 0.25, leeway: .milliseconds(50))
            t.setEventHandler { [weak self] in MainActor.assumeIsolated { self?.tellPhones() } }
            t.resume()
            ticks = t
        } else if !needsTicks {
            ticks?.cancel()
            ticks = nil
        }
        guard !phones.isEmpty else { return }
        let a = ScreenTalk.Agents(work: work.map { .init(agent: $0.agent, app: $0.app) },
                                  question: question.map { .init(id: $0.id, agent: $0.agent, app: $0.app, isSensitive: $0.isSensitive) }, isHeld: isHeld)
        looking.async {
            let w = last.flatMap { AgentWindow.front(of: $0.pid) }
            var a = a
            a.window = w?.display(named: last?.name ?? "", from: ScreenCapture.corner)
            for p in phones { p.hear(a, w) }
        }
    }
}

private extension ScreenTalk.Answer {
    var policy: ComputerPolicy.Answer { switch self { case .once: .once; case .always: .always; case .no: .no } }
}
