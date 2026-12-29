import AppKit
import CryptoKit
import Foundation

/// The vault as this app runs it: the person's side (make it, add a login) and the agents'
/// side (ask that a login is filled into a page). An agent never gets a password. It gets
/// a parcel only the browser's extension can open, after the person's finger said yes, or
/// their face on a phone they connected.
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
        /// The phone that said yes; nil is this Mac.
        var by: String?
    }

    private typealias Grant = (until: Date, login: VaultLogin, by: String?)
    private struct Asked {
        var q: Question
        var at: Date
        /// For a phone's answer to this question and no other.
        let answer = P256.KeyAgreement.PrivateKey()
    }

    /// A code on the screen, waiting for a phone.
    enum Joining: Equatable {
        case shown(PhoneApproval.Link)
        /// This one answered; the finger is next.
        case answered(PhoneApproval.Hello, PhoneApproval.Link)
        case done(String)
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
    @Published private(set) var phones: [VaultPhones.Phone] = []
    @Published private(set) var joining: Joining?
    /// Set when an agent's request needs the window: a site to add, or a browser to connect.
    @Published var connecting: Data?

    let files: VaultFiles
    private let drawer: any VaultDrawer
    private let finger: any VaultFinger
    private let lock: VaultLock
    private let phoneBook: VaultPhones
    /// One phone at a time: its key is sealed anew after every use.
    private let phoneTurn = NSLock()
    private let now: @Sendable () -> Date
    /// Guards what is below; signalled by an answer.
    private let gate = NSCondition()
    private var questions: [Asked] = []
    private var grants: [String: Grant] = [:]
    /// The code on the screen, until a phone used it.
    private var link: (link: PhoneApproval.Link, until: Date)?
    private var refused: [String: Date] = [:]
    /// Shorter than a harness waits for a tool, so that the agent hears why.
    var patience: TimeInterval = 45
    /// How long a phone waits for something new before it asks again.
    var phonePatience: TimeInterval = 20
    var openWindow: @MainActor () -> Void = {}

    static let grantLasts: TimeInterval = 60 * 60
    static let refusalLasts: TimeInterval = 10 * 60
    private static let questionLasts: TimeInterval = 10 * 60
    private static let usesKept = 500
    static let codeLasts: TimeInterval = 5 * 60
    static let defaultFolder = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".smooth/vault")

    init(folder: URL = VaultKeeper.defaultFolder, drawer: any VaultDrawer = KeychainDrawer(), finger: any VaultFinger = TouchID(), now: @escaping @Sendable () -> Date = { Date() }) {
        files = VaultFiles(folder: folder)
        self.drawer = drawer
        self.finger = finger
        self.now = now
        lock = VaultLock(drawer: drawer, finger: finger)
        phoneBook = VaultPhones(drawer: drawer)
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
        let logins = state == .ready ? index(id!) : [], uses = kept("uses", [Use].self) ?? [], browsers = pairs, phones = phoneBook.all
        DispatchQueue.main.async {
            self.state = state
            self.logins = logins
            self.uses = uses
            self.browsers = browsers
            self.phones = phones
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

    private func forget(_ which: (Grant) -> Bool) {
        gate.withLock { grants = grants.filter { !which($0.value) } }
    }

    /// The Mac was locked or put to sleep: every agent asks again.
    func lockUp() { forget { _ in true } }

    // MARK: phones

    /// Shows a code for one phone.
    func showCode() throws {
        let link = try PhoneApproval.Link(mac: phoneBook.identity().publicKey.x963Representation, secret: VaultCrypto.random(32),
                                          name: PhoneApproval.shownName(Host.current().localizedName ?? "", "your Mac"))
        gate.withLock { self.link = (link, now() + Self.codeLasts) }
        DispatchQueue.main.async { self.joining = .shown(link) }
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.codeLasts) { [weak self] in
            if self?.joining == .shown(link) { self?.hideCode() }
        }
    }

    func hideCode() {
        gate.withLock { link = nil }
        DispatchQueue.main.async { self.joining = nil }
    }

    /// The finger that lets the phone in. The person sees its name first.
    func join(_ h: PhoneApproval.Hello, _ link: PhoneApproval.Link) throws {
        guard h.isRight(for: link) else { throw VaultError("that phone didn't scan the code") }
        let key = try unlock("let \(h.name) approve sign-ins with Face ID")
        try phoneTurn.withLock { try phoneBook.add(h, secret: link.secret, vaultKey: key, vault: files.meta().id, now: now()) }
        gate.withLock { gate.broadcast() }
        DispatchQueue.main.async { self.joining = .done(h.name) }
        refresh()
    }

    func disconnect(_ p: VaultPhones.Phone) throws {
        try phoneTurn.withLock { try phoneBook.remove(p.id) }
        gate.withLock { gate.broadcast() }
        refresh()
    }

    /// All of this comes through the daemon, where agents can speak too. What counts is
    /// proven: by the code's secret, by the phone's key, or it says nothing new.
    private func phone(_ method: String, _ p: ComputerServer.Params) throws -> Any {
        func read<T: Decodable>(_: T.Type, _ v: Any?) throws -> T {
            guard let v, let d = try? JSONSerialization.data(withJSONObject: v), let t = try? JSONDecoder().decode(T.self, from: d) else {
                throw VaultError("SmoothFlow on the phone and on the Mac don't fit together: update both")
            }
            return t
        }
        switch method {
        case "vault.phone.hello":
            var h = try read(PhoneApproval.Hello.self, p["hello"])
            let shown = gate.withLock { () -> PhoneApproval.Link? in
                guard let l = link, l.until > now(), h.isRight(for: l.link) else { return nil }
                link = nil
                return l.link
            }
            guard let shown else { throw VaultError("that code isn't on your Mac's screen any more: show a new one") }
            guard 8 ... 80 ~= h.phone.count, (try? P256.KeyAgreement.PublicKey(x963Representation: h.key)) != nil else { throw VaultError("that phone can't be used") }
            // The proof covers the name it sent; what the person reads is cleaned.
            let name = PhoneApproval.shownName(h.name, "Phone")
            if name != h.name { h = PhoneApproval.Hello(link: shown, phone: h.phone, name: name, key: h.key) }
            DispatchQueue.main.async { [h] in self.joining = .answered(h, shown) }
            return ["ok": true]
        case "vault.phone.questions":
            return try JSONSerialization.jsonObject(with: JSONEncoder().encode(phoneQuestions(p["phone"] as? String ?? "", seen: p["seen"] as? String)))
        case "vault.phone.yes":
            let sealed = try read(PhoneApproval.Sealed.self, p["sealed"])
            try phoneYes(p["phone"] as? String ?? "", p["question"] as? String ?? "", signed: (p["signed"] as? String).flatMap { Data(base64Encoded: $0) } ?? Data(), sealed)
            return ["ok": true]
        case "vault.phone.no":
            let id = p["question"] as? String ?? "", mac = (p["proof"] as? String).flatMap { Data(base64Encoded: $0) } ?? Data()
            guard let who = phoneBook[p["phone"] as? String ?? ""], PhoneApproval.isNo(mac, id, who.no) else { throw VaultError("this phone isn't connected to the vault") }
            if let a = gate.withLock({ questions.first { $0.q.id.uuidString == id } }) { refuse(a.q) }
            return ["ok": true]
        default:
            throw VaultError("unknown request \(method): is SmoothFlow up to date?")
        }
    }

    /// Waits until there is something this phone hasn't `seen`.
    private func phoneQuestions(_ id: String, seen: String?) throws -> PhoneApproval.Asked {
        let until = Date() + phonePatience
        gate.lock()
        defer { gate.unlock() }
        while true {
            let who = phoneBook[id]
            questions.removeAll { now().timeIntervalSince($0.at) > Self.questionLasts }
            let open = who == nil ? [] : questions.filter { if case .fill = $0.q.kind { true } else { false } }
            let state = ([who.map { $0.half.base64EncodedString() } ?? "-"] + open.map(\.q.id.uuidString)).joined(separator: " ")
            let token = Data(SHA256.hash(data: Data(state.utf8))).prefix(12).base64EncodedString()
            if token != seen || !gate.wait(until: until) {
                guard let who else { return .init(connected: false, questions: [], seen: token) }
                let key = try phoneBook.identity()
                return try .init(connected: true, questions: open.map { try .init(Self.forPhone($0, who), by: key) }, seen: token)
            }
        }
    }

    /// Which question a connected phone could answer now. Its number says nothing about it.
    var waitsForThePhone: String? {
        let id = gate.withLock {
            questions.first { a in
                if case .fill = a.q.kind { now().timeIntervalSince(a.at) <= Self.questionLasts } else { false }
            }?.q.id.uuidString
        }
        return phoneBook.all.isEmpty ? nil : id
    }

    private static func forPhone(_ a: Asked, _ who: VaultPhones.Phone) -> PhoneApproval.Question {
        guard case let .fill(logins) = a.q.kind else { preconditionFailure("only logins go to a phone") }
        return .init(id: a.q.id.uuidString, phone: who.id, agent: a.q.agent, site: VaultOrigin.shown(a.q.origin), around: a.q.around.map(VaultOrigin.shown),
                     choices: logins.map { .init(id: $0.id, title: $0.title, username: $0.username) },
                     until: Int((a.at + questionLasts).timeIntervalSince1970), half: who.half, answerTo: a.answer.publicKey.x963Representation)
    }

    /// `signed` is the question as the phone saw it. It is bound into the seal, and has to be
    /// what this Mac asks now: same agent, site and logins.
    private func phoneYes(_ id: String, _ question: String, signed: Data, _ sealed: PhoneApproval.Sealed) throws {
        phoneTurn.lock()
        defer { phoneTurn.unlock() }
        guard let who = phoneBook[id] else { throw VaultError("this phone isn't connected to the vault") }
        guard let a = gate.withLock({ questions.first { $0.q.id.uuidString == question && now().timeIntervalSince($0.at) <= Self.questionLasts } }), case let .fill(offered) = a.q.kind else {
            throw VaultError("that was already answered, or nobody waits for it any more")
        }
        guard let seen = try? JSONDecoder().decode(PhoneApproval.Question.self, from: signed), seen == Self.forPhone(a, who),
              let yes = try? PhoneApproval.open(sealed, with: a.answer, question: signed) else {
            throw VaultError("the question changed meanwhile: look at it again")
        }
        guard let s = offered.first(where: { $0.id == yes.choice }) else { throw VaultError("that login is not for this site") }
        try allow(a.q, s, key: phoneBook.open(id, with: yes.key, vault: files.meta().id), by: who.name)
    }

    // MARK: the agents' side

    func handle(_ method: String, agent: String, _ p: ComputerServer.Params) throws -> Any {
        if method.hasPrefix("vault.phone.") { return try phone(method, p) }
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
        let grant = try ask(Question(agent: agent, origin: origin, around: around, kind: .fill(fitting)), until: until) {
            fitting.lazy.compactMap { s in
                self.grants[Self.grantKey(agent, s.id, origin)].flatMap { $0.until > self.now() ? $0 : nil }
            }.first
        }
        let login = grant.login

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
            try keep("uses", ([Use(agent: agent, title: login.title, origin: origin, what: what, at: now(), by: grant.by)] + (kept("uses", [Use].self) ?? [])).prefix(Self.usesKept).map { $0 })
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
            if !questions.contains(where: { $0.q.agent == q.agent && $0.q.origin == q.origin && $0.q.kind == q.kind }) {
                questions.append(Asked(q: q, at: now()))
                // Phones wait for one.
                gate.broadcast()
            }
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
        try allow(q, s, key: key, by: nil)
    }

    private func allow(_ q: Question, _ s: VaultSummary, key: SymmetricKey, by: String?) throws {
        // The file decides, not the list from before.
        guard let login = try files.login(s.id, key: key), login.origins.contains(q.origin) else { throw VaultError("that login is not for this site any more") }
        gate.withLock {
            grants = grants.filter { $0.value.until > now() }
            grants[Self.grantKey(q.agent, login.id, q.origin)] = (now() + Self.grantLasts, login, by)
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
