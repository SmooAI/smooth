import Foundation
import Observation
import UIKit
import UserNotifications

/// Owns the socket and pumps its frames into the store. One per app; the views
/// call its verbs. It talks to the paired Mac at the Mac's own address, or, in
/// dev mode, to the mock flow server.
///
/// End-to-end encryption (SMOODEV-3141): once this phone is paired with the Mac
/// it talks to (`beginPairing`, from a scanned/pasted `smoothflow://pair?…`
/// link), every flow frame both ways is sealed by a `FlowE2EChannel`. The pairing key lives in the Keychain
/// (`PairingStore`); the mock flow server speaks the same protocol, so dev mode
/// exercises the exact same path.
@MainActor
@Observable
final class FlowClient {
    public let store: FlowStore
    /// Projects and their agents, over the same socket.
    @ObservationIgnored private(set) lazy var board = BoardStore(ask: { [weak self] what, with in
        guard let self else { throw CancellationError() }
        return try await askBoard(what, with)
    })
    /// Sign-ins on the Mac that wait for this phone's yes.
    @ObservationIgnored private(set) lazy var approvals = Approvals(ask: { [weak self] with in
        guard let self else { throw CancellationError() }
        return try await askBoard("vault", .object(with))
    })
    /// Agents that use the Mac's apps.
    @ObservationIgnored private(set) lazy var macAgents = MacAgents { [weak self] in
        guard let self else { throw CancellationError() }
        return try await askBoard("agents", .object([:]))
    }
    /// Tells the Mac where Apple reaches this phone, so that it can say "Approval needed" while
    /// SmoothFlow is closed. Each connection says it again: the Mac may have changed.
    func registerForPush() async {
        // A build from Xcode has an address that the Mac's key can't reach.
        #if !DEBUG
            await register(env.pushToken)
        #endif
    }

    func register(_ token: String?) async {
        guard let token, store.connection == .connected else { return }
        // A Mac that can't send any says no. There is nothing to do about it here.
        _ = try? await askBoard("push", .object(["device": .string(env.settings.deviceId), "token": .string(token)]))
    }
    /// The Mac's screen, for one time looking at it.
    func screen(atAgent: Bool = false) -> MacScreen {
        let s = makeScreen()
        s.goesToAgent = atAgent
        return s
    }

    private func makeScreen() -> MacScreen {
        var face: any FaceKey = ChipKey()
        #if DEBUG
            if ProcessInfo.processInfo.environment["SMOOTHFLOW_UI_TEST"] == "1" { face = PretendKey() }
        #endif
        return MacScreen(phone: env.settings.deviceId, mac: tailnet?.device ?? "mock", face: face, backing: screens) { [weak self] in
            struct Ticket: Decodable { var ticket: String }
            guard let self else { throw CancellationError() }
            let t = try await JSONDecoder().decode(Ticket.self, from: reached { try await self.askBoard("screen", .object([:])) })
            let base = tailnet != nil ? tailnet?.socket : URL(string: env.settings.mockURL)
            guard let url = base.flatMap({ MacSocket.phoneURL($0, device: self.env.settings.deviceId) }) else { throw CancellationError() }
            return url.appending(queryItems: [URLQueryItem(name: "screen", value: t.ticket)])
        }
    }
    /// The Macs that let this phone see their screen.
    @ObservationIgnored private let screens: any PairingBacking
    private let env: FlowEnvironment
    private let pairingStore: PairingStore
    private var socket: MacSocket?
    private var pump: Task<Void, Never>?
    private var pairingTimeout: Task<Void, Never>?
    /// The Mac at its own address that the live socket goes to; nil = the mock.
    private var tailnet: TailnetMac?
    /// The link whose Mac is being dialled for the first time.
    private var linkToSend: PairingLink?

    /// The Macs this phone has paired with (Keychain-backed).
    public private(set) var pairings: [FlowPairing] = []
    /// A pairing in flight (link scanned, waiting for the Mac's reply).
    public private(set) var pendingPairing: PendingPairing?
    /// One line about the last pairing attempt, for the Pair screen.
    public var pairingMessage: String?
    /// The encrypted channel to the Mac we're talking to, once paired.
    private var e2e: FlowE2EChannel?
    /// A pairing is under way, from the first dial to the Mac's answer.
    public var isPairing: Bool { pendingPairing != nil || linkToSend != nil }
    /// True while frames to the current Mac are sealed.
    public var encrypted: Bool { e2e?.isOpen == true }
    /// The pairing in use for the current Mac, if any.
    public var currentPairing: FlowPairing? { e2e?.pairing }

    init(env: FlowEnvironment, store: FlowStore = FlowStore(), pairingStore: PairingStore = PairingStore(), screens: (any PairingBacking)? = nil) {
        #if DEBUG
            let isPretend = ProcessInfo.processInfo.environment["SMOOTHFLOW_UI_TEST"] == "1"
        #else
            let isPretend = false
        #endif
        self.screens = screens ?? (isPretend ? MemoryPairingBacking() : KeychainPairingBacking(service: "ai.smoo.smoothflow.screen"))
        self.env = env
        self.store = store
        self.pairingStore = pairingStore
    }

    // MARK: - Connection

    /// Tear down any live socket and dial whatever the settings now point at.
    public func reconnect() { dial(tailnet: env.settings.useMock ? nil : env.settings.tailnetMac) }

    private func dial(tailnet mac: TailnetMac?) {
        teardown()
        tailnet = mac
        store.reset()
        board.reset()
        dropDiffRequests()
        store.connection = .connecting
        e2e = nil

        let settings = env.settings
        let url: URL
        if let mac {
            guard let direct = mac.socket.flatMap({ MacSocket.phoneURL($0, device: settings.deviceId) }) else {
                store.connection = .offline("This Mac's address isn't valid. Pair it again.")
                return
            }
            url = direct
        } else if settings.useMock {
            guard let mock = URL(string: settings.mockURL) else {
                store.connection = .offline("Mock URL isn't valid. Fix it in Connect.")
                return
            }
            url = mock
        } else {
            pump = Task { [weak self] in await self?.findPairedMac() }
            return
        }
        let socket = MacSocket(url: url)
        self.socket = socket
        pump = Task { [weak self] in
            guard let self else { return }
            pairings = await pairingStore.load()
            for await event in await socket.connect() {
                // One that was on its way when the socket was given up.
                if Task.isCancelled { return }
                await handle(event)
            }
        }
    }

    static let locked = "Unlock this phone, then try again."

    /// The settings name no Mac. If this phone is paired with one all the same, go back to it.
    private func findPairedMac() async {
        let known = await pairingStore.read()
        guard !Task.isCancelled else { return }
        pairings = known ?? []
        guard let last = pairings.last(where: { $0.address != nil }), let address = last.address else {
            store.connection = .offline(known == nil ? Self.locked : "Scan the code on your Mac: Settings, Phones.")
            return
        }
        // The Mac knows this phone by the name it had when they paired.
        if let name = last.phoneDevice { env.settings.deviceId = name }
        useTailnet(TailnetMac(device: last.daemonDevice, address: address))
    }

    private func teardown() {
        pump?.cancel()
        pump = nil
        let old = socket
        socket = nil
        if let old { Task { await old.close() } }
        dropBoardAsks()
    }

    // MARK: - Projects (SMOODEV-4311)

    private var boardAsks: [Int: CheckedContinuation<Data, Error>] = [:]

    /// What was asked on a socket that is gone gets no answer any more. Waiting for one took
    /// 35 seconds, and then blamed the Mac for being too old.
    private func dropBoardAsks() {
        let waiting = boardAsks.values
        boardAsks = [:]
        for ask in waiting { ask.resume(throwing: CancellationError()) }
    }

    /// Coming back to the app, its connection takes a moment to come back as well.
    private func reached<T>(_ ask: () async throws -> T) async throws -> T {
        let until = Date() + 12
        while true {
            do { return try await ask() } catch is CancellationError {
                try Task.checkCancellation()
                guard Date() < until else { throw CancellationError() }
                try await Task.sleep(for: .milliseconds(250))
            }
        }
    }

    /// How long an answer may take, and what it means when none came. A Mac from before
    /// `flow.board` never answers; `th` itself has 30 s, and five minutes for a clone. A piece
    /// of a photo is half a megabyte, which a phone with one bar needs minutes for.
    static func limit(_ what: String, _ with: JSONValue) -> (seconds: Int, tooLate: any Error) {
        if what == "attach" { return (180, CancellationError()) }
        let isClone = if case let .object(o) = with { o["clone"] != nil } else { false }
        return (isClone ? 310 : 35, BoardStore.tooOld)
    }

    private func askBoard(_ what: String, _ with: JSONValue) async throws -> Data {
        guard store.connection == .connected else { throw CancellationError() }
        diffSeq += 1
        let seq = diffSeq
        let (seconds, tooLate) = Self.limit(what, with)
        let limit = Task { [weak self] in
            try await Task.sleep(for: .seconds(seconds))
            self?.answerBoard(seq, .failure(tooLate))
        }
        defer { limit.cancel() }
        return try await withCheckedThrowingContinuation { waiting in
            boardAsks[seq] = waiting
            send(.board(ask: what, with: with, seq: seq))
        }
    }

    /// Whichever comes first, the answer or the limit; the other finds nobody waiting.
    @discardableResult
    private func answerBoard(_ seq: Int, _ result: Result<Data, Error>) -> Bool {
        guard let waiting = boardAsks.removeValue(forKey: seq) else { return false }
        waiting.resume(with: result)
        return true
    }

    private func handle(_ event: MacSocketEvent) async {
        switch event {
        case .connected:
            if let tailnet {
                if let link = linkToSend {
                    linkToSend = nil
                    await sendPairing(link)
                } else if await openChannel(for: tailnet.device) {
                    store.connection = .connected
                    send(.hello)
                } else if await pairingStore.read() == nil {
                    store.connection = .offline(Self.locked)
                } else {
                    forgetTailnetMac("This phone isn't paired with that Mac any more. Scan its code again.")
                }
            } else {
                store.connection = .connected
                // The mock has one identity; a pairing made against it is keyed by
                // the device it announced in flow.pair.ok.
                await openChannel(for: env.settings.mockDaemonDevice)
                send(.hello)
            }
        case let .disconnected(reason):
            // The first dial to a new Mac is the pairing screen's business until its time is up.
            store.connection = linkToSend == nil ? .offline(reason) : .connecting
            // The socket re-dials by itself; `.connected` opens the channel and says hello again.
            e2e = nil
            // Replies to requests sent on the dead socket never come; without this a
            // listing in flight swallowed the hello's refetch and the tab hung.
            dropDiffRequests()
            dropBoardAsks()
        case let .frame(data):
            await receive(data)
        }
    }

    /// One inbound frame: a pairing reply, an e2e control frame, sealed data, or
    /// (unpaired) a plain flow frame.
    private func receive(_ data: Data) async {
        if let pending = pendingPairing {
            do {
                if let pairing = try pending.finish(data) {
                    await completePairing(pairing)
                    return
                }
            } catch {
                pendingPairing = nil
                pairingTimeout?.cancel()
                pairingMessage = "Pairing failed — show a fresh QR on the Mac and scan again. (\(describe(error)))"
                if tailnet != nil { reconnect() }
                return
            }
        }
        guard var channel = e2e else {
            // Unpaired: plain frames apply — except the Mac telling us it insists on encryption.
            if let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any], obj["type"] as? String == "flow.error", obj["code"] as? String == "e2e_required" {
                pairingMessage = "This Mac only accepts encrypted frames — pair it first."
            }
            apply(data)
            return
        }
        let inbound = channel.handle(data)
        e2e = channel
        switch inbound {
        case let .plain(d):
            apply(d)
        case .opened:
            var ch = channel
            let queued = ch.drainQueued()
            e2e = ch
            for wire in queued { await sendRaw(wire) }
        case let .data(d):
            apply(d)
        case let .refused(code, message):
            // The Mac no longer knows this pairing (revoked / re-paired elsewhere):
            // forget it here too, and say so — silently downgrading is the one thing
            // this layer must never do.
            if code == "e2e_revoked" || code == "e2e_not_paired" {
                let p = channel.pairing
                await pairingStore.remove(p.daemonDevice)
                pairings = await pairingStore.load()
                e2e = nil
                pairingMessage = "\(p.daemonLabel) no longer trusts this phone — pair it again. (\(message))"
                if tailnet?.device == p.daemonDevice { forgetTailnetMac("\(p.daemonLabel) no longer trusts this phone. Scan its code again.") }
            } else if code == "e2e_required" {
                pairingMessage = "This Mac only accepts encrypted frames — pair it first."
            }
        case let .dropped(reason):
            #if DEBUG
                print("[flow] dropped e2e frame: \(reason)")
            #endif
        }
    }

    private func apply(_ data: Data) {
        guard let inbound = FlowFrames.decode(data) else { return }
        switch inbound {
        case let .output(id, _, bytes):
            // Live terminal bytes go straight to the attached surface, in arrival
            // order (the socket preserves it) — never through the
            // observable store, which would re-render SwiftUI ~30×/s for nothing.
            terminals[id]?.sink(bytes)
            return
        case .hello:
            store.apply(inbound)
            // A hello follows every (re)dial and every pairing: an engine that
            // just met this socket has no attach for us, so ask again. Detach
            // first so an engine that DID keep one never runs two tmux clients.
            for (id, t) in terminals {
                send(.detach(id: id))
                send(.attach(id: id, cols: t.cols, rows: t.rows))
            }
            // An open Diff tab lost its listing with the connection.
            for id in openDiffs { requestDiff(sessionId: id) }
        case let .board(ref, status, data):
            answerBoard(ref, Result { try BoardStore.unwrap(status: status, data: data) })
            return
        case let .error(e) where e.ref.map({ answerBoard($0, .failure(BoardStore.Refusal(text: e.message))) }) == true:
            return
        case let .error(e):
            // A diff request's error comes back with our seq as `ref`: show it on the
            // Diff screen, verbatim (`stale`, `blocked`), never as a generic banner.
            if let ref = e.ref, let req = diffRequests.removeValue(forKey: ref) {
                store.setDiffNotice(req.session, DiffNotice(text: e.message, isError: true, code: e.code))
                if let page = req.page { store.endPage(req.session, base: page.base, path: page.path) }
                if let base = req.listing { diffInFlight.remove(Self.listingKey(req.session, base)) }
                // The hunk changed under us: the spec says refresh.
                if e.code == "stale" { requestDiff(sessionId: req.session) }
            } else {
                store.apply(inbound)
            }
        case let .diff(id, base, path, _):
            store.apply(inbound)
            // Replies carry no seq: a listing is matched by (id, base). One in flight per
            // pair; a refresh asked for meanwhile goes out now that this one landed.
            if path == nil {
                let key = Self.listingKey(id, base)
                diffInFlight.remove(key)
                if diffRefetch.remove(key) != nil, base == store.diffBase(id) { requestDiff(sessionId: id) }
            }
        case let .diffChanged(id):
            if openDiffs.contains(id) {
                store.dropDiffs(id, except: store.diffBase(id))
                requestDiff(sessionId: id)
            } else {
                // Nobody is looking: forget it, so the next open fetches fresh.
                store.dropDiffs(id, except: nil)
            }
        default:
            store.apply(inbound)
        }
        syncBadge()
    }

    // MARK: - Diff (th-26f5b9)

    private struct DiffRequest {
        let session: String
        var page: (base: DiffBase, path: String)?
        /// A whole-listing request for this base.
        var listing: DiffBase?
    }

    /// seq → what asked, so `flow.error.ref` lands on the right screen. Never pruned
    /// on success (the engine only echoes seq on errors); the map stays small —
    /// one entry per tap — and is cleared with the connection.
    private var diffRequests: [Int: DiffRequest] = [:]
    private var diffSeq = 0
    /// Sessions whose Diff tab is on screen: they refresh on `flow.diff.changed`.
    private var openDiffs: Set<String> = []
    /// `id|base` listings asked for and not yet answered — one in flight per pair. A hunk
    /// action brings both `flow.diff.result` and `flow.diff.changed`, and a `stale` error
    /// refreshes too; without this the same diff would be fetched twice.
    private var diffInFlight: Set<String> = []
    /// Listings to ask for again once the in-flight one lands (it may predate the change).
    private var diffRefetch: Set<String> = []

    private static func listingKey(_ id: String, _ base: DiffBase) -> String { "\(id)|\(base.rawValue)" }

    private func nextDiffSeq(_ session: String, page: (base: DiffBase, path: String)? = nil, listing: DiffBase? = nil) -> Int {
        diffSeq += 1
        diffRequests[diffSeq] = DiffRequest(session: session, page: page, listing: listing)
        return diffSeq
    }

    private func dropDiffRequests() {
        diffRequests = [:]
        diffInFlight = []
        diffRefetch = []
        store.endAllPages()
    }

    public func diffAppeared(sessionId: String) { openDiffs.insert(sessionId) }
    public func diffDisappeared(sessionId: String) { openDiffs.remove(sessionId) }

    /// The full listing of the session's current base (or `base`, which becomes the pick).
    public func requestDiff(sessionId: String, base: DiffBase? = nil) {
        if let base { store.setDiffBase(sessionId, base) }
        let b = base ?? store.diffBase(sessionId)
        let key = Self.listingKey(sessionId, b)
        guard !diffInFlight.contains(key) else {
            diffRefetch.insert(key)
            return
        }
        diffInFlight.insert(key)
        send(.diff(id: sessionId, base: b, path: nil, seq: nextDiffSeq(sessionId, listing: b)))
    }

    /// One file's hunks — a noise file being shown, or a budget stub (paging by file).
    public func requestDiffPage(sessionId: String, base: DiffBase, path: String) {
        guard store.beginPage(sessionId, base: base, path: path) else { return }
        send(.diff(id: sessionId, base: base, path: path, seq: nextDiffSeq(sessionId, page: (base, path))))
    }

    public func revertHunk(sessionId: String, base: DiffBase, hunkId: String) {
        store.setDiffNotice(sessionId, nil)
        send(.diffRevert(id: sessionId, base: base, hunkId: hunkId, seq: nextDiffSeq(sessionId)))
    }

    public func stageHunk(sessionId: String, hunkId: String, unstage: Bool) {
        store.setDiffNotice(sessionId, nil)
        let seq = nextDiffSeq(sessionId)
        send(unstage ? .diffUnstage(id: sessionId, hunkId: hunkId, seq: seq) : .diffStage(id: sessionId, hunkId: hunkId, seq: seq))
    }

    /// Every pending comment in one `flow.diff.review` — one steer. Cleared on the
    /// engine's result; kept (and the `blocked` reason shown) when refused.
    public func sendReview(sessionId: String, base: DiffBase) {
        let comments = store.comments(sessionId)
        guard !comments.isEmpty else { return }
        store.setDiffNotice(sessionId, nil)
        send(.diffReview(id: sessionId, base: base, comments: comments, seq: nextDiffSeq(sessionId)))
    }

    // MARK: - Live terminals (th-a33f6a)

    private struct TerminalAttachment {
        var cols: Int
        var rows: Int
        let sink: @MainActor (Data) -> Void
    }

    /// Session id → the surface its `flow.output` feeds. One per open Terminal tab.
    private var terminals: [String: TerminalAttachment] = [:]

    /// `flow.attach{cols,rows}`: the engine answers with a full redraw, then streams.
    public func attachTerminal(sessionId: String, cols: Int, rows: Int, sink: @escaping @MainActor (Data) -> Void) {
        terminals[sessionId] = TerminalAttachment(cols: cols, rows: rows, sink: sink)
        send(.attach(id: sessionId, cols: cols, rows: rows))
    }

    public func resizeTerminal(sessionId: String, cols: Int, rows: Int) {
        guard terminals[sessionId] != nil else { return }
        terminals[sessionId]?.cols = cols
        terminals[sessionId]?.rows = rows
        send(.resize(id: sessionId, cols: cols, rows: rows))
    }

    public func detachTerminal(sessionId: String) {
        guard terminals.removeValue(forKey: sessionId) != nil else { return }
        send(.detach(id: sessionId))
    }

    public var attachedTerminals: Set<String> { Set(terminals.keys) }

    /// Raw terminal bytes → `flow.input`.
    public func input(sessionId: String, data: Data) {
        guard !data.isEmpty else { return }
        send(.input(id: sessionId, data: data))
    }

    /// Start the encrypted session for `device` if this phone is paired with it;
    /// otherwise talk plaintext (the pre-pairing behaviour). True = encrypted.
    @discardableResult
    private func openChannel(for device: String?) async -> Bool {
        e2e = nil
        guard let device, var pairing = await pairingStore.pairing(for: device) else { return false }
        if let tailnet, pairing.address != tailnet.address || pairing.phoneDevice != env.settings.deviceId {
            pairing.address = tailnet.address
            pairing.phoneDevice = env.settings.deviceId
            await pairingStore.upsert(pairing)
        }
        var channel = FlowE2EChannel(pairing: pairing)
        let open = channel.openFrame()
        e2e = channel
        await sendRaw(open)
        return true
    }

    /// The Mac at this address is no use without a pairing: stop dialling it.
    private func forgetTailnetMac(_ why: String) {
        env.settings.tailnetMac = nil
        env.persist()
        teardown()
        tailnet = nil
        store.connection = .offline(why)
    }

    /// Talk to a Mac this phone is paired with, at its own address.
    public func useTailnet(_ mac: TailnetMac) {
        env.settings.tailnetMac = mac
        env.settings.useMock = false
        env.persist()
        reconnect()
    }

    // MARK: - Pairing (SMOODEV-3141)

    /// Pair with the Mac a scanned/pasted link names. In dev mode a link without an
    /// address is the mock's.
    public func beginPairing(_ link: PairingLink) {
        Task { await beginPairingAsync(link) }
    }

    private func beginPairingAsync(_ link: PairingLink) async {
        pairingMessage = nil
        if let address = link.direct {
            linkToSend = link
            dial(tailnet: TailnetMac(device: link.daemonDevice, address: address))
            giveUpPairing(link)
            return
        }
        guard env.settings.useMock, store.connection == .connected else {
            pairingMessage = "That code doesn't say where your Mac is. Update SmoothFlow on the Mac, turn on Tailscale, then scan a new code."
            return
        }
        await sendPairing(link)
    }

    private func sendPairing(_ link: PairingLink) async {
        guard let socket else { return }
        do {
            let pending = try PendingPairing.begin(link: link, label: UIDevice.current.name, platform: "ios")
            pendingPairing = pending
            try await socket.send(data: pending.requestFrame)
            giveUpPairing(link)
        } catch {
            pendingPairing = nil
            pairingMessage = "Couldn't start pairing: \(describe(error))"
            if tailnet != nil { reconnect() }
        }
    }

    /// Half a minute without an answer ends a pairing.
    private func giveUpPairing(_ link: PairingLink) {
        pairingTimeout?.cancel()
        pairingTimeout = Task { [weak self] in
            try? await Task.sleep(for: .seconds(30))
            guard let self, !Task.isCancelled, pendingPairing?.link == link || linkToSend == link else { return }
            pendingPairing = nil
            linkToSend = nil
            let mac = link.label.isEmpty ? "your Mac" : link.label
            guard tailnet != nil else {
                pairingMessage = "No answer from \(mac) — is it online and the QR still fresh?"
                return
            }
            pairingMessage = "No answer from \(mac). Is Tailscale on, there and on this phone?"
            reconnect()
        }
    }

    private func completePairing(_ pairing: FlowPairing) async {
        pairingTimeout?.cancel()
        pendingPairing = nil
        await pairingStore.upsert(pairing)
        pairings = await pairingStore.load()
        if let tailnet {
            env.settings.tailnetMac = TailnetMac(device: pairing.daemonDevice, address: tailnet.address)
            env.settings.useMock = false
            env.persist()
            store.connection = .connected
        } else {
            env.settings.mockDaemonDevice = pairing.daemonDevice
            env.persist()
        }
        pairingMessage = "Paired with \(pairing.daemonLabel). Frames to it are now end-to-end encrypted."
        await openChannel(for: pairing.daemonDevice)
        send(.hello)
    }

    /// Forget a Mac. The Mac keeps its side until `th flow pair revoke` — its
    /// next encrypted frame from us would simply fail, so we reconnect plain.
    public func unpair(_ daemonDevice: String) {
        // It said "Paired with" that Mac.
        pairingMessage = nil
        Task {
            await MacScreen.forget(daemonDevice, in: screens)
            await pairingStore.remove(daemonDevice)
            pairings = await pairingStore.load()
            if env.settings.tailnetMac?.device == daemonDevice {
                forgetTailnetMac("Scan the code on your Mac: Settings, Phones.")
            } else if e2e?.pairing.daemonDevice == daemonDevice {
                reconnect()
            }
        }
    }

    private func describe(_ error: Error) -> String {
        if let e = error as? FlowE2E.Error {
            switch e {
            case let .badLink(why), let .malformed(why): return why
            case .badKey: return "bad key"
            case .lowOrderPoint: return "the Mac's key is invalid"
            case .authenticationFailed: return "the reply did not authenticate"
            case .replay: return "replayed frame"
            }
        }
        return error.localizedDescription
    }

    // MARK: - Verbs

    public func send(_ frame: FlowOutbound) {
        let data = frame.encode()
        // Chained, not fire-and-forget: keystrokes, detach→attach→resize and the
        // e2e nonce counter all depend on frames leaving in the order they were made.
        let previous = sendChain
        sendChain = Task { [weak self] in
            await previous?.value
            await self?.sendSealed(data)
        }
    }

    private var sendChain: Task<Void, Never>?

    /// Seal through the channel when paired (queued until it opens), else plain.
    private func sendSealed(_ data: Data) async {
        guard var channel = e2e else {
            // Nothing readable ever goes to a Mac's own address.
            guard tailnet == nil else { return }
            await sendRaw(data)
            return
        }
        let wire = try? channel.seal(data)
        e2e = channel
        if let wire { await sendRaw(wire) }
    }

    private func sendRaw(_ data: Data) async {
        guard let socket else { return }
        try? await socket.send(data: data)
    }

    public func approve(session: FlowSession, decision: FlowDecision) {
        guard let requestId = session.attention?.requestId else { return }
        send(.approve(id: session.id, requestId: requestId, decision: decision))
        store.clearAttention(sessionId: session.id)
        syncBadge()
    }

    public func steer(sessionId: String, text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        store.appendLocalSteer(sessionId: sessionId, text: trimmed)
        send(.send(id: sessionId, text: trimmed))
    }

    /// `flow.new`. `kind` is a name from the engine's harness list (th-90c53c);
    /// nil picks the store's default — the first installed harness.
    /// `folder`: where on the Mac it starts. nil = the home folder.
    public func newSession(prompt: String, kind: String? = nil, in folder: String? = nil) {
        let trimmed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        send(.new(kind: kind ?? store.defaultKind, prompt: trimmed, worktree: folder, project: nil, pearlId: nil, title: nil))
    }

    /// A plain terminal, in the home folder unless told where.
    public func newShell(in folder: String? = nil) {
        send(.new(kind: "shell", prompt: nil, worktree: folder, project: nil, pearlId: nil, title: nil))
    }

    /// Terminal input: text plus Enter, as raw PTY bytes.
    public func typeLine(sessionId: String, text: String) {
        send(.input(id: sessionId, data: Data((text + "\r").utf8)))
    }

    public func keystroke(sessionId: String, bytes: [UInt8]) {
        send(.input(id: sessionId, data: Data(bytes)))
    }

    public func snapshot(sessionId: String) { send(.snapshot(id: sessionId)) }
    public func requestHandoff(sessionId: String) { send(.handoff(id: sessionId)) }
    public func markRead(sessionId: String) { send(.markRead(id: sessionId)) }
    public func kill(sessionId: String, resume: Bool) { send(.kill(id: sessionId, resume: resume)) }

    /// The app badge = sessions that need a human.
    private func syncBadge() {
        let count = store.needsYouCount
        Task { try? await UNUserNotificationCenter.current().setBadgeCount(count) }
    }
}
