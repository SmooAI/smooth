import AppKit
import CryptoKit

/// Where pictures come from. Its calls come on one thread, its answers on any.
protocol ScreenSource: AnyObject, Sendable {
    var displays: [ScreenTalk.Display] { get throws }
    /// `send` returns when the picture is on its way.
    func start(_ send: @escaping @Sendable (ScreenTalk.Message) -> Void) throws
    func look(_ l: ScreenTalk.Look)
    func drew(_ number: UInt32)
    func whole()
    /// A finger or a key.
    func input(_ m: ScreenTalk.FromPhone)
    /// What `agentWindow` stands for from here on.
    func follow(_ w: AgentWindow?)
    func stop()
}

/// Lets a phone the person allowed see and use this Mac, says so while it lasts, and stops it.
final class ScreenShare: ObservableObject, @unchecked Sendable {
    struct Question: Identifiable, Equatable {
        var id = UUID()
        var name: String
        /// The phone shows the same.
        var digits: String
    }

    struct Problem: Error { let text: String; init(_ t: String) { text = t } }

    @Published private(set) var question: Question?
    /// The phone that sees the screen now.
    @Published private(set) var watcher: String?

    /// Who knows about agents.
    weak var desk: (any AgentDesk)?
    private let phones: ScreenPhones
    private let name: String
    private let source: @Sendable () throws -> any ScreenSource
    /// Guards what follows; signalled by an answer.
    private let lock = NSCondition()
    private var asked: (q: Question, key: Data, answer: Bool?, isOld: Bool, isGone: Bool)?
    private var current: (id: UUID, wire: any ScreenWire, bye: (String) -> Void)?
    private var server: ComputerServer?
    /// Enough to leave the phone's app and get to this Mac another way.
    var patience: TimeInterval = 300

    init(drawer: any VaultDrawer = KeychainDrawer(), name: String = Host.current().localizedName ?? "Mac", source: @escaping @Sendable () throws -> any ScreenSource) {
        (phones, self.name, self.source) = (ScreenPhones(drawer: drawer), PhoneApproval.shownName(name, "Mac"), source)
    }

    static var defaultPath: String { ((ComputerServer.defaultPath as NSString).deletingLastPathComponent as NSString).appendingPathComponent("screen.sock") }

    func start() {
        let s = ComputerServer(path: Self.defaultPath, taking: { [weak self] fd in self?.serve(SocketWire(fd: fd)) })
        do { try s.start(); server = s } catch { NSLog("the screen isn't shared: \(error)") }
    }

    func end(_ why: String = "SmoothFlow was closed on your Mac.") {
        server?.stop()
        server = nil
        stop(why)
    }

    /// One phone's connection, from the first word to the last.
    func serve(_ wire: any ScreenWire) {
        do {
            var (channel, phone) = try meet(wire)
            let sending = NSLock()
            let send: @Sendable (ScreenTalk.Message) -> Void = { m in
                // The counter and the wire have to agree about the order.
                sending.withLock { if let d = try? ScreenTalk.bytes(m), let sealed = try? channel.seal(d) { _ = wire.write(sealed) } }
            }
            func heard() throws -> ScreenTalk.FromPhone? {
                guard let d = wire.read() else { return nil }
                return try JSONDecoder().decode(ScreenTalk.FromPhone.self, from: sending.withLock { try channel.open(d) })
            }
            // Only the face opens the key this was sealed with. Nobody is asked before that.
            guard try heard() == .whole else { return }
            do {
                // Before the question: the phone keeps its key once it hears the displays, so a yes
                // followed by "switch on See the screen" was asked for again every time.
                func ready() throws -> (any ScreenSource, [ScreenTalk.Display]) {
                    let source = try self.source(), displays = try source.displays
                    guard !displays.isEmpty else { throw Problem("Your Mac has no display on right now.") }
                    return (source, displays)
                }
                var (source, displays) = try ready()
                if !phones.knows(phone.reveal) {
                    send(.said(.asking))
                    try ask(phone.reveal, phone.digits, wire)
                    // Displays may have come or gone since.
                    (source, displays) = try ready()
                }
                let id = UUID(), shown = PhoneApproval.shownName(phone.reveal.name, "A phone")
                take(id, wire, shown) { why in send(.said(.ended(why))) }
                defer { leave(id) }
                let desk = desk, pictures = source
                if desk != nil { for i in displays.indices { displays[i].tellsAgents = true } }
                send(.said(.displays(displays)))
                try source.start(send)
                defer { source.stop() }
                defer { desk?.phoneLeft(id) }
                let agents = Told()
                var isListening = false, isWatching = false
                while let m = try heard() {
                    switch m {
                    case let .look(l):
                        isWatching = l.display == ScreenTalk.agentWindow
                        guard let d = isWatching ? agents.window : displays.first(where: { $0.id == l.display }) else { continue }
                        source.look(ScreenTalk.bounded(l, on: d))
                    case let .drew(n): source.drew(n)
                    case .whole: source.whole()
                    // A click on the picture of a window would land on whatever covers it. Letting go is fine.
                    case .button(_, isDown: false): source.input(m)
                    case .point, .button, .scroll, .type, .key: if !isWatching { source.input(m) }
                    case .agents where !isListening:
                        isListening = true
                        desk?.phoneCame(id) { a, w in
                            agents.window = a.window
                            pictures.follow(w)
                            send(.said(.agents(a)))
                        }
                    case .agents, .answer, .stopAgents, .takeOver, .handBack: if isListening { desk?.phoneSaid(id, m) }
                    }
                }
            } catch let p as Problem { send(.said(.ended(p.text))) }
        } catch { NSLog("screen: a connection ended: \(error)") }
        wire.hangUp()
    }

    /// The window as the phone was last told of it.
    private final class Told: @unchecked Sendable {
        private let lock = NSLock()
        private var kept: ScreenTalk.Display?
        var window: ScreenTalk.Display? {
            get { lock.withLock { kept } }
            set { lock.withLock { kept = newValue } }
        }
    }

    private func meet(_ wire: any ScreenWire) throws -> (ScreenLink.Channel, (reveal: ScreenLink.Reveal, digits: String)) {
        func said<T: Decodable>(_: T.Type) throws -> T {
            guard let d = wire.read() else { throw Problem("gone") }
            return try JSONDecoder().decode(T.self, from: d)
        }
        let commit = try said(ScreenLink.Commit.self), once = P256.KeyAgreement.PrivateKey()
        let offer = try ScreenLink.Offer(name: name, identity: phones.identity(), once: once.publicKey, to: commit)
        guard try wire.write(JSONEncoder().encode(offer)) else { throw Problem("gone") }
        let reveal = try said(ScreenLink.Reveal.self)
        let t = try ScreenLink.transcript(commit, offer, reveal)
        let channel = try ScreenLink.channel(face: once.sharedSecretFromKeyAgreement(with: .init(x963Representation: reveal.key)),
                                             once: once.sharedSecretFromKeyAgreement(with: .init(x963Representation: reveal.once)), transcript: t, isPhone: false)
        return (channel, (reveal, ScreenLink.digits(t)))
    }

    /// Returns once the person allowed it.
    private func ask(_ r: ScreenLink.Reveal, _ digits: String, _ wire: any ScreenWire) throws {
        lock.lock()
        defer { lock.unlock() }
        // The same phone tries again: its new digits count. Another one would hide the digits of the first.
        if asked?.key == r.key {
            asked?.isOld = true
            lock.broadcast()
        }
        // A question whose phone left still counts, but not before one whose phone is here.
        let free = Date() + 1
        while asked != nil, Date() < free {
            if asked?.isGone == true { asked?.isOld = true; lock.broadcast() }
            _ = lock.wait(until: min(free, Date() + 0.05))
        }
        guard asked == nil else { throw Problem("Your Mac is already asking about a phone. Answer that first.") }
        let q = Question(name: PhoneApproval.shownName(r.name, "A phone"), digits: digits)
        asked = (q, r.key, nil, false, false)
        DispatchQueue.main.async { self.question = q }
        defer {
            asked = nil
            lock.broadcast()
            DispatchQueue.main.async { if self.question == q { self.question = nil } }
        }
        let until = Date() + patience
        while asked?.answer == nil {
            if asked?.isOld == true { throw Problem("This phone asked again.") }
            // The person may be on their way here: iOS cuts the line as soon as they leave the app.
            // A yes is remembered, and the phone comes back with the key that was allowed.
            if wire.isGone { asked?.isGone = true }
            guard Date() < until else { throw Problem("Nobody answered on your Mac.") }
            _ = lock.wait(until: min(until, Date() + 0.25))
        }
        guard asked?.answer == true else { throw Problem("Your Mac said no.") }
        do { try phones.add(r, now: Date()) } catch { throw Problem("Your Mac couldn't remember this phone: \(error.localizedDescription)") }
        if wire.isGone { throw Problem("gone") }
    }

    @MainActor func answer(_ yes: Bool, to q: Question) {
        lock.withLock {
            guard asked?.q == q else { return }
            asked?.answer = yes
            lock.broadcast()
        }
    }

    /// The newest wins: a phone that lost its connection comes back before the old one is given up.
    private func take(_ id: UUID, _ wire: any ScreenWire, _ name: String, _ bye: @escaping (String) -> Void) {
        let old = lock.withLock { () -> (any ScreenWire)? in
            defer { current = (id, wire, bye) }
            return current?.wire
        }
        old?.hangUp()
        DispatchQueue.main.async { self.watcher = name }
    }

    private func leave(_ id: UUID) {
        lock.withLock {
            guard current?.id == id else { return }
            current = nil
            DispatchQueue.main.async { self.watcher = nil }
        }
    }

    func stop(_ why: String) {
        guard let c = lock.withLock({ current }) else { return }
        // Off the main thread: a slow phone may still be taking a picture.
        DispatchQueue.global().async {
            c.bye(why)
            c.wire.hangUp()
        }
        // It goes even when the phone takes nothing any more.
        DispatchQueue.global().asyncAfter(deadline: .now() + 1) { c.wire.hangUp() }
    }

    var allowed: [ScreenPhones.Phone] { phones.all }
    func forget(_ id: String) throws { try phones.remove(id); stop("Your Mac no longer allows this phone.") }
}
