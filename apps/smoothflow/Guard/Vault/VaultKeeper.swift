import AppKit
import CryptoKit
import Foundation

/// The vault as this app runs it: the person's side (make it, add a login) and the agents'
/// side (ask that a login is filled into a page). An agent never gets a password. It gets
/// a parcel only the browser's extension can open, after the person's finger said yes.
///
/// One yes lets that agent use that login on that site for an hour. Until then only that
/// login is in memory; the vault key itself is dropped as soon as it was used.
final class VaultKeeper: ObservableObject, @unchecked Sendable {
    struct Question: Identifiable, Equatable {
        enum Kind: Equatable {
            /// Which of these logins, if any.
            case fill([VaultSummary])
            /// This browser isn't connected to the vault yet.
            case browser(Data)
        }
        var id = UUID()
        var agent: String
        var origin: String
        /// The page around it, when the sign-in form is another site's.
        var around: String?
        var kind: Kind
    }

    struct Use: Codable, Equatable, Identifiable {
        var id = UUID()
        var agent: String
        var title: String
        var origin: String
        var what: [String]
        var at: Date
    }

    struct Browser: Codable, Equatable, Identifiable {
        var key: Data
        var name: String
        var since: Date
        var id: Data { key }
    }

    enum State: Equatable { case none, locked, ready }

    // For the windows, on the main thread.
    @Published private(set) var question: Question?
    @Published private(set) var state = State.none
    @Published private(set) var logins: [VaultSummary] = []
    @Published private(set) var uses: [Use] = []
    @Published private(set) var browsers: [Browser] = []
    /// Set when an agent's request needs the window: a site to add, or a browser to connect.
    @Published var connecting: Data?

    let files: VaultFiles
    private let drawer: any VaultDrawer
    private let finger: any VaultFinger
    private let lock: VaultLock
    private let now: @Sendable () -> Date
    /// Guards what is below; signalled by an answer.
    private let gate = NSCondition()
    private var questions: [(q: Question, at: Date)] = []
    private var grants: [String: (until: Date, login: VaultLogin)] = [:]
    private var refused: [String: Date] = [:]
    /// Shorter than a harness waits for a tool, so that the agent hears why.
    var patience: TimeInterval = 45
    var openWindow: @MainActor () -> Void = {}

    static let grantLasts: TimeInterval = 60 * 60
    static let refusalLasts: TimeInterval = 10 * 60
    private static let questionLasts: TimeInterval = 10 * 60
    private static let usesKept = 500
    static let defaultFolder = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".smooth/vault")

    init(folder: URL = VaultKeeper.defaultFolder, drawer: any VaultDrawer = KeychainDrawer(), finger: any VaultFinger = TouchID(), now: @escaping @Sendable () -> Date = { Date() }) {
        files = VaultFiles(folder: folder)
        self.drawer = drawer
        self.finger = finger
        self.now = now
        lock = VaultLock(drawer: drawer, finger: finger)
    }

    // MARK: what this app remembers

    private func kept<T: Decodable>(_ name: String, _: T.Type) -> T? { drawer.read(name).flatMap { try? JSONDecoder().decode(T.self, from: $0) } }
    private func keep(_ name: String, _ value: some Encodable) throws { try drawer.write(name, JSONEncoder().encode(value)) }
    private func index(_ vault: String) -> [VaultSummary] { kept("index/\(vault)", [VaultSummary].self) ?? [] }
    private var pairs: [Browser] { kept("browsers", [Browser].self) ?? [] }

    /// Reads it all again for the windows.
    func refresh() {
        let id = try? files.meta().id
        let state: State = id.map { lock.has($0) ? .ready : .locked } ?? .none
        let logins = state == .ready ? index(id!) : [], uses = kept("uses", [Use].self) ?? [], browsers = pairs
        DispatchQueue.main.async {
            self.state = state
            self.logins = logins
            self.uses = uses
            self.browsers = browsers
        }
    }

    // MARK: the person's side. All of it waits for a finger: off the main thread.

    /// The code that opens it when Touch ID can't, to be shown once.
    func create() throws -> String {
        try finger.confirm("make your vault")
        let made = try files.create()
        do { try lock.keep(made.key, vault: made.meta.id) } catch {
            // Nobody would ever see the code that opens it.
            try? FileManager.default.removeItem(at: files.folder.appendingPathComponent("vault.toml"))
            throw error
        }
        refresh()
        return made.code
    }

    func recover(code: String) throws {
        let key = try files.key(recoveryCode: code)
        try lock.keep(key, vault: files.meta().id)
        try reindex(key)
    }

    private func unlock(_ reason: String) throws -> SymmetricKey {
        let meta = try files.meta()
        let key = try lock.open(meta.id, reason)
        try files.verify(key, meta)
        return key
    }

    private func reindex(_ key: SymmetricKey) throws {
        try keep("index/\(files.meta().id)", files.logins(key: key).map(\.summary))
        refresh()
    }

    func save(_ login: VaultLogin) throws {
        let key = try unlock("save \(login.title)")
        try files.save(login, key: key, now: now())
        forget { $0.login.id == login.id }
        try reindex(key)
    }

    func read(_ id: String, title: String) throws -> VaultLogin {
        let key = try unlock("show \(title)")
        guard let l = try files.login(id, key: key) else { throw VaultError("no such login") }
        return l
    }

    func remove(_ s: VaultSummary) throws {
        let key = try unlock("delete \(s.title)")
        try files.remove(s.id)
        forget { $0.login.id == s.id }
        try reindex(key)
    }

    /// The person typed what the extension shows for its key.
    func connect(_ browser: Data, code: String, name: String) throws {
        guard let typed = VaultCrypto.normalised(code, length: 8), typed == VaultCrypto.pairingCode(for: browser).filter({ $0 != "-" }) else {
            throw VaultError("that is not the code. Click the Smooth icon in your browser's toolbar and copy it from there.")
        }
        try finger.confirm("let \(name) fill in your logins")
        try keep("browsers", pairs.filter { $0.key != browser } + [Browser(key: browser, name: name, since: now())])
        gate.withLock {
            questions.removeAll { $0.q.kind == .browser(browser) }
            gate.broadcast()
        }
        showQuestion()
        DispatchQueue.main.async { self.connecting = nil }
        refresh()
    }

    func disconnect(_ b: Browser) throws {
        try keep("browsers", pairs.filter { $0 != b })
        refresh()
    }

    private func forget(_ which: ((until: Date, login: VaultLogin)) -> Bool) {
        gate.withLock { grants = grants.filter { !which($0.value) } }
    }

    /// The Mac was locked or put to sleep: every agent asks again.
    func lockUp() { forget { _ in true } }

    // MARK: the agents' side

    func handle(_ method: String, agent: String, _ p: ComputerServer.Params) throws -> Any {
        switch method {
        case "vault.open":
            DispatchQueue.main.async { self.openWindow() }
            return ["open": true]
        case "vault.list":
            let origin = try VaultOrigin.parse(p["site"] as? String ?? "")
            return try ["site": origin, "logins": matching(origin, nil).map { ["login": $0.title, "username": $0.username, "code": $0.hasCode] as [String: Any] }]
        case "vault.fill":
            return try fill(agent: agent, p)
        default:
            throw VaultError("unknown request \(method): is SmoothFlow up to date?")
        }
    }

    private func matching(_ origin: String, _ wanted: String?) throws -> [VaultSummary] {
        let meta = try files.meta()
        guard lock.has(meta.id) else { throw VaultError("the vault is closed on this Mac. Ask your user to open it in SmoothFlow, Settings, Vault.") }
        let here = index(meta.id).filter { $0.origins.contains(origin) }
        guard let w = wanted?.lowercased(), !w.isEmpty else { return here }
        return here.filter { $0.title.lowercased() == w || $0.username.lowercased() == w }
    }

    private func fill(agent: String, _ p: ComputerServer.Params) throws -> Any {
        guard let origin = p["origin"] as? String, try VaultOrigin.parse(origin) == origin else { throw VaultError("that page's address can't be used") }
        guard let ticket = p["ticket"] as? String, 16 ... 128 ~= ticket.count,
              let key = (p["key"] as? String).flatMap({ Data(base64Encoded: $0) }), (try? P256.KeyAgreement.PublicKey(x963Representation: key)) != nil else {
            throw VaultError("the browser's extension is too old: run th chrome install and reload it")
        }
        let wants = Set(p["wants"] as? [String] ?? []).intersection(["username", "password", "code"])
        guard !wants.isEmpty else { throw VaultError("there is nothing to fill in on that page") }
        let around = (p["around"] as? String).flatMap { try? VaultOrigin.parse($0) }.flatMap { $0 == origin ? nil : $0 }
        var fitting = try matching(origin, p["login"] as? String)
        if wants == ["code"] { fitting = fitting.filter(\.hasCode) }
        guard !fitting.isEmpty else {
            throw VaultError("the vault has no \(wants == ["code"] ? "sign-in codes" : "login") for \(VaultOrigin.shown(origin))\((p["login"] as? String).map { " called \($0)" } ?? ""). Your user can add one in SmoothFlow, Settings, Vault. Don't ask them for the password.")
        }

        let until = Date() + patience
        try ask(Question(agent: agent, origin: origin, around: around, kind: .browser(key)), until: until) { self.pairs.contains { $0.key == key } ? true : nil }
        let login = try ask(Question(agent: agent, origin: origin, around: around, kind: .fill(fitting)), until: until) {
            fitting.lazy.compactMap { s in
                self.grants[Self.grantKey(agent, s.id, origin)].flatMap { $0.until > self.now() ? $0.login : nil }
            }.first
        }

        var parcel: [String: Any] = ["ticket": ticket, "origin": origin]
        // The browser compares it: an agent could have left it out of the question.
        if let around { parcel["around"] = around }
        if wants.contains("username"), !login.username.isEmpty { parcel["username"] = login.username }
        if wants.contains("password") { parcel["password"] = login.password }
        if wants.contains("code"), let t = login.totp {
            // One about to run out would be refused by the site.
            let left = t.secondsLeft(at: now())
            parcel["code"] = t.code(at: left < 4 ? now() + left + 0.5 : now())
        }
        let what = ["username", "password", "code"].filter { parcel[$0] != nil }
        // First written down, then handed over.
        try gate.withLock {
            try keep("uses", ([Use(agent: agent, title: login.title, origin: origin, what: what, at: now())] + (kept("uses", [Use].self) ?? [])).prefix(Self.usesKept).map { $0 })
        }
        refresh()
        return try ["login": login.title, "parcel": VaultCrypto.seal(JSONSerialization.data(withJSONObject: parcel), for: key)] as [String: Any]
    }

    private static func grantKey(_ agent: String, _ login: String, _ origin: String) -> String { [agent, login, origin].joined(separator: "\n") }
    private static func refusalKey(_ q: Question) -> String {
        if case .browser = q.kind { "\(q.agent)\nbrowser" } else { "\(q.agent)\n\(q.origin)" }
    }

    // MARK: asking

    /// Returns what `answer` finds, once it does; throws when the person said no, or not yet.
    @discardableResult
    private func ask<T>(_ q: Question, until: Date, _ answer: () -> T?) throws -> T {
        gate.lock()
        defer { gate.unlock() }
        while true {
            if let a = answer() { return a }
            if let r = refused[Self.refusalKey(q)], r > now() { throw VaultError("your user said no. Don't go on with this; ask them what they want.") }
            questions.removeAll { now().timeIntervalSince($0.at) > Self.questionLasts }
            if !questions.contains(where: { $0.q.agent == q.agent && $0.q.origin == q.origin && $0.q.kind == q.kind }) { questions.append((q, now())) }
            showQuestion()
            guard gate.wait(until: until) else {
                throw VaultError("your user hasn't answered yet. The question stays on their screen: tell them, then try again.")
            }
        }
    }

    private func showQuestion() {
        DispatchQueue.main.async {
            let first = self.gate.withLock {
                self.questions.removeAll { self.now().timeIntervalSince($0.at) > Self.questionLasts }
                return self.questions.first?.q
            }
            if self.question != first { self.question = first }
            guard first != nil else { return }
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.questionLasts + 1) { [weak self] in
                guard let self, self.question == first else { return }
                self.showQuestion()
            }
        }
    }

    /// Yes to one login. Waits for the finger: off the main thread.
    func approve(_ q: Question, _ s: VaultSummary) throws {
        guard case let .fill(offered) = q.kind, offered.contains(s), s.origins.contains(q.origin) else { throw VaultError("that login is not for this site") }
        let key = try unlock("sign \(q.agent) in to \(VaultOrigin.shown(q.origin))\(s.username.isEmpty ? "" : " as \(s.username)")")
        // The file decides, not the list from before.
        guard let login = try files.login(s.id, key: key), login.origins.contains(q.origin) else { throw VaultError("that login is not for this site any more") }
        gate.withLock {
            grants = grants.filter { $0.value.until > now() }
            grants[Self.grantKey(q.agent, login.id, q.origin)] = (now() + Self.grantLasts, login)
            questions.removeAll { $0.q.id == q.id }
            gate.broadcast()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.grantLasts + 1) { [weak self] in
            guard let self else { return }
            self.forget { $0.until <= self.now() }
        }
        showQuestion()
        try reindex(key)
    }

    func refuse(_ q: Question) {
        gate.withLock {
            refused[Self.refusalKey(q)] = now() + Self.refusalLasts
            questions.removeAll { $0.q.id == q.id }
            gate.broadcast()
        }
        showQuestion()
    }
}
