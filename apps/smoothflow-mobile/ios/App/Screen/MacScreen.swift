import CryptoKit
import Foundation
import Observation
import UIKit

/// The Mac's screen on this phone (SMOODEV-4327): one connection, from Face ID until it is closed.
@MainActor
@Observable
final class MacScreen: Identifiable {
    enum State: Equatable {
        case connecting
        /// The Mac shows the same digits and somebody there has to allow it.
        case compare(String)
        case live
        case ended(String)
    }

    /// What this phone keeps for a Mac that allowed it.
    struct Known: Codable, Equatable, Sendable {
        /// The Mac's signing key.
        var mac: Data
        /// What finds this phone's own key in the chip.
        var blob: Data
        var key: Data
        /// The Mac was still asking when this was kept. The same key has to come back for its yes to count.
        var isAsked: Bool?
    }

    /// Somebody else answered than the Mac that was asking.
    fileprivate struct OtherMac: Error {}

    private(set) var state: State = .connecting
    private(set) var displays: [ScreenTalk.Display] = []
    private(set) var display: ScreenTalk.Display?
    /// Follows the Mac's pointer until the person moves the picture themselves.
    var follows = true
    @ObservationIgnored private(set) var pointer: CGPoint?
    /// Whether fingers move the Mac's pointer. Otherwise they move the picture.
    var isUsable: Bool { display?.takesInput == true }
    /// What agents do on the Mac now. nil from a Mac that doesn't tell.
    private(set) var agents: ScreenTalk.Agents?
    /// Shows the window an agent uses, whatever covers it there.
    var isWatching: Bool { display?.id == ScreenTalk.agentWindow }
    /// To the agent's window, as soon as the Mac says where that is.
    @ObservationIgnored var goesToAgent = false
    /// Asked for here, so this phone goes to what the person took over.
    @ObservationIgnored private var isTakingOver = false
    @ObservationIgnored private var isHandingBack = false
    /// When this phone last said that it is still there.
    @ObservationIgnored private var listenedAt: Double = 0
    /// Where the Mac last had it.
    @ObservationIgnored private var reported: CGPoint?
    /// Moved here and not told yet.
    @ObservationIgnored private var isMoved = false
    /// Until then the fingers know better than the Mac, whose word is older.
    @ObservationIgnored private var ownUntil: Double = 0
    @ObservationIgnored private var gliding = CGSize.zero
    @ObservationIgnored private var unscrolled = CGSize.zero
    /// What goes to the Mac, for the tests.
    @ObservationIgnored var onSay: ((ScreenTalk.FromPhone) -> Void)?
    @ObservationIgnored var window: ScreenWindow? {
        didSet {
            let all = window.map { $0.zoom <= $0.whole * 1.05 } ?? false
            if all != seesAll { seesAll = all }
        }
    }
    private(set) var seesAll = false
    /// The first picture can be here before the view is.
    @ObservationIgnored var onPicture: ((ScreenDecoder.Shown) -> Void)? { didSet { if let last { onPicture?(last) } } }
    @ObservationIgnored private var last: ScreenDecoder.Shown?
    /// The phone's view, in points.
    @ObservationIgnored private var view = CGSize.zero

    /// A fresh address for one connection.
    private let address: @MainActor () async throws -> URL
    private let phone: String, mac: String
    private let face: any FaceKey
    private let backing: any PairingBacking
    @ObservationIgnored private var line: ScreenLine?
    @ObservationIgnored private var running: Task<Void, Never>?
    /// Closed only because the person left the app.
    @ObservationIgnored private var isAway = false
    @ObservationIgnored private var asked: ScreenTalk.Look?
    @ObservationIgnored private var askedAt: Double = 0

    init(phone: String, mac: String, face: any FaceKey, backing: any PairingBacking, address: @escaping @MainActor () async throws -> URL) {
        (self.phone, self.mac, self.face, self.backing, self.address) = (phone, mac, face, backing, address)
    }

    func open() {
        close()
        isAway = false
        (state, displays, display, window, pointer, asked, last) = (.connecting, [], nil, nil, nil, nil, nil)
        (reported, isMoved, ownUntil, gliding, unscrolled) = (nil, false, 0, .zero, .zero)
        (agents, isTakingOver, isHandingBack, listenedAt) = (nil, false, false, 0)
        running = Task { [weak self] in
            guard let self else { return }
            do { try await run() } catch {
                guard !Task.isCancelled else { return }
                end(Self.said(error))
            }
        }
    }

    func close() {
        running?.cancel()
        running = nil
        line?.hangUp()
        line = nil
    }

    private func end(_ why: String) {
        guard running != nil else { return }
        state = .ended(why)
        close()
    }

    /// iOS cuts the connection soon after; better to say so than to show an old picture.
    func left() {
        guard running != nil else { return }
        // The digits stay for a look back: the person may be on their way to the Mac's question.
        if case .compare = state { close() } else {
            goesToAgent = goesToAgent || isWatching
            end("Closed while you were in another app.")
        }
        isAway = true
    }

    func back() { if isAway { open() } }

    private func run() async throws {
        var all = try await read()
        let known = all[mac]
        let line = try await ScreenLine(url: address())
        self.line = line
        defer { line.hangUp() }
        let channel: ScreenLink.Channel, digits: String, kept: Known
        do {
            (channel, digits, kept) = try await line.meet(phone: phone, name: UIDevice.current.name, known: known, face: face)
        } catch is OtherMac {
            all[mac] = nil
            await write(all)
            throw FaceError.said("Your Mac didn't answer as before. Connect again and compare the numbers.")
        } catch FaceError.changed {
            // The chip threw the key away: from here on this is a new phone to the Mac.
            all[mac] = nil
            await write(all)
            throw FaceError.said("\(ChipKey.name) on this phone was changed. Connect again; your Mac will ask once more.")
        }
        try Task.checkCancellation()
        line.seal(with: channel)
        let decoder = ScreenDecoder(onShown: { [weak self] s in Task { @MainActor in self?.show(s) } }, onLost: { [weak line] in line?.say(.whole) })
        line.say(.whole)
        var isCompared = known != nil
        while let m = try await line.hear() {
            try Task.checkCancellation()
            switch m {
            case .said(.asking):
                isCompared = true
                // Before the digits show: with them the person may leave for the Mac.
                var waiting = kept
                waiting.isAsked = true
                all[mac] = waiting
                await write(all)
                state = .compare(digits)
            case let .said(.displays(d)):
                // Somebody in between would like to skip it, and be typed to.
                guard isCompared else { throw ScreenLink.Problem("Your Mac didn't ask about this phone. Connect again and compare the numbers.") }
                all[mac] = kept
                await write(all)
                began(d)
            case let .said(.pointer(id, at)): moved(id, at)
            case let .said(.agents(a)): heard(a)
            case let .said(.ended(why)):
                if all[mac]?.isAsked == true {
                    all[mac] = nil
                    await write(all)
                }
                throw ScreenLink.Problem(why)
            case let .picture(p): decoder.take(p)
            }
        }
        throw ScreenLink.Problem("The connection to your Mac was lost.")
    }

    // MARK: looking

    func began(_ d: [ScreenTalk.Display]) {
        displays = d
        state = .live
        if let first = d.first(where: { $0.id == display?.id }) ?? d.first { choose(first) }
        // Not to an older Mac: it gives up on a word it doesn't know.
        if tellsAgents { say(.agents) }
    }

    private var tellsAgents: Bool { displays.contains { $0.tellsAgents == true } }

    func choose(_ d: ScreenTalk.Display) {
        guard d != display else { return }
        let before = display?.id == d.id ? window : nil
        display = d
        (reported, isMoved) = (nil, false)
        if d.id == ScreenTalk.agentWindow {
            // All of it at first. When it grows on the Mac, who saw all of it still does.
            let zoom = before.map { $0.zoom <= $0.whole * 1.01 ? 0 : $0.zoom } ?? 0
            pointer = nil
            window = view.width > 0 ? ScreenWindow(display: d.size, view: view, zoom: zoom, center: before?.center) : nil
        } else {
            window = view.width > 0 ? ScreenWindow(display: d.size, view: view, center: pointer) : nil
        }
        asked = nil
    }

    // MARK: agents

    func heard(_ a: ScreenTalk.Agents) {
        let wasHeld = agents?.isHeld ?? false
        if agents != a { agents = a }
        if a.isHeld {
            if goesToAgent || !wasHeld && (isTakingOver || isWatching) { goToDisplay(with: a.window) }
            (isTakingOver, goesToAgent) = (false, false)
        } else if let w = a.window {
            if goesToAgent || isHandingBack || isWatching { choose(w) }
            (goesToAgent, isHandingBack) = (false, false)
        } else if isWatching { goToDisplay(with: nil) }
    }

    /// The agent's own window, or back to the whole screen.
    func watch(_ isOn: Bool) {
        if isOn, let w = agents?.window { choose(w) } else if !isOn { goToDisplay(with: nil) }
    }

    func takeOver() {
        (isTakingOver, isHandingBack) = (true, false)
        say(.takeOver)
    }

    /// Whoever gives it back wants to see what comes of it.
    func handBack() {
        isHandingBack = true
        say(.handBack)
    }

    func stopAgents() {
        (goesToAgent, isHandingBack) = (false, false)
        say(.stopAgents)
    }

    func answer(_ q: ScreenTalk.Agents.Question, _ a: ScreenTalk.Answer) {
        guard !(q.isSensitive && a == .always) else { return }
        say(.answer(question: q.id, with: a))
    }

    /// The display the window is on, with the pointer in the middle of it, where fingers count.
    private func goToDisplay(with w: ScreenTalk.Display?) {
        guard let w else {
            if isWatching, let first = displays.first { choose(first) }
            return
        }
        let at = CGPoint(x: w.place.midX, y: w.place.midY)
        guard let d = displays.first(where: { $0.id != ScreenTalk.everything && $0.place.contains(at) }) ?? displays.first else { return }
        let r = w.place.offsetBy(dx: -d.place.minX, dy: -d.place.minY)
        choose(d)
        window?.show(r)
        if isUsable {
            pointer = ScreenTalk.kept(CGPoint(x: r.midX, y: r.midY), on: d.id, of: displays)
            isMoved = true
        } else { follows = false }
    }

    func resized(to v: CGSize) {
        guard v != view, v.width > 0, v.height > 0 else { return }
        // The keyboard takes some of the height; only turning the phone changes the width.
        let isTurned = view.width != v.width
        view = v
        guard let display else { return }
        // Turned: who saw all of it still does.
        let sawAll = isTurned && window.map { $0.zoom <= $0.whole * 1.01 } ?? false
        window = ScreenWindow(display: display.size, view: v, zoom: sawAll ? 0 : window?.zoom, center: window?.center ?? pointer)
    }

    /// All of it, or back to reading size at the pointer.
    func zoomOut(_ isOut: Bool) {
        guard let w = window else { return }
        window?.pinch(to: isOut ? w.whole : max(1, w.whole * 2), around: pointer.map(w.inView) ?? CGPoint(x: view.width / 2, y: view.height / 2))
    }

    func moved(_ id: UInt32, _ at: CGPoint) {
        // From before the Mac knew.
        if isWatching { return }
        if id != display?.id {
            // Said before the Mac knew what is looked at.
            if display?.id == ScreenTalk.everything { return }
            guard follows, let d = displays.first(where: { $0.id == id }) else { pointer = nil; return }
            pointer = at
            return choose(d)
        }
        reported = at
        if !isMoved, ownUntil == 0 { pointer = at }
    }

    // MARK: using

    /// Like on a trackpad: a quick finger goes further.
    func move(by d: CGSize, speed: CGFloat) {
        guard let display, let w = window else { return }
        let k = (1 + min(max(speed - 150, 0) / 700, 1.5)) / w.zoom, from = pointer ?? w.center
        pointer = ScreenTalk.kept(CGPoint(x: from.x + d.width * k, y: from.y + d.height * k), on: display.id, of: displays)
        isMoved = true
    }

    /// Where the pointer is here is where it has to be there.
    private func tellPointer(isAsked: Bool = false) {
        guard isUsable, let display, isMoved || isAsked else { return }
        let at = pointer ?? window?.center ?? .zero
        (pointer, isMoved) = (at, false)
        say(.point(display: display.id, at: at))
    }

    func press(_ b: ScreenTalk.Button, isDown: Bool) {
        guard isUsable else { return }
        tellPointer(isAsked: isDown)
        say(.button(b, isDown: isDown))
    }

    func click(_ b: ScreenTalk.Button = .left) {
        press(b, isDown: true)
        press(b, isDown: false)
    }

    func scroll(by d: CGSize) {
        gliding = .zero
        unscrolled = CGSize(width: unscrolled.width + d.width, height: unscrolled.height + d.height)
    }

    /// It goes on for a moment, as everywhere on a phone.
    func fling(_ perSecond: CGSize) { gliding = hypot(perSecond.width, perSecond.height) > 250 ? perSecond : .zero }

    func type(_ s: String) { if isUsable, !s.isEmpty { say(.type(s)) } }
    func key(_ s: String) { if isUsable { say(.key(s)) } }

    private func say(_ m: ScreenTalk.FromPhone) {
        line?.say(m)
        onSay?(m)
    }

    private func use(seconds: Double, now: Double) {
        if isMoved { ownUntil = now + 0.8 }
        tellPointer()
        if ownUntil > 0, now > ownUntil {
            ownUntil = 0
            if let reported { pointer = reported }
        }
        if gliding != .zero {
            unscrolled = CGSize(width: unscrolled.width + gliding.width * seconds, height: unscrolled.height + gliding.height * seconds)
            let k = exp(-3.5 * seconds)
            gliding = CGSize(width: gliding.width * k, height: gliding.height * k)
            if hypot(gliding.width, gliding.height) < 20 { gliding = .zero }
        }
        // The Mac takes whole points; the rest waits for the next frame.
        let whole = CGSize(width: unscrolled.width.rounded(.towardZero), height: unscrolled.height.rounded(.towardZero))
        if whole != .zero {
            unscrolled = CGSize(width: unscrolled.width - whole.width, height: unscrolled.height - whole.height)
            say(.scroll(whole))
        }
    }

    /// Once for every frame the phone draws.
    func tick(seconds: Double, now: Double, scale: CGFloat, isPinching: Bool) {
        guard state == .live, let display, var w = window else { return }
        // So that the Mac can tell a phone that only looks from one that is gone.
        if tellsAgents, now - listenedAt > 20 {
            if listenedAt > 0 { say(.agents) }
            listenedAt = now
        }
        // Before the pointer: the Mac takes none while it thinks this phone only looks at a window.
        if asked == nil {
            let l = w.look(display.id, pixels: scale)
            (asked, askedAt) = (l, now)
            say(.look(l))
        }
        if isUsable {
            use(seconds: seconds, now: now)
            if let pointer {
                // Its picture moves under the pointer, as fast as the finger.
                let to = w.holding(pointer)
                if ownUntil > now { w.jump(to: to) } else { w.glide(to: to, seconds: seconds) }
                window = w
            }
        } else if follows, let pointer {
            w.glide(to: w.following(pointer), seconds: seconds)
            window = w
        }
        let l = w.look(display.id, pixels: scale)
        // Every size starts the video over, so not at every step of a pinch.
        guard l != asked, now - askedAt > (isPinching ? 0.25 : 0.04) else { return }
        (asked, askedAt) = (l, now)
        say(.look(l))
    }

    func show(_ s: ScreenDecoder.Shown) {
        // Said for one that comes too late as well: the Mac counts them.
        line?.say(.drew(s.number))
        guard s.display == display?.id else { return }
        last = s
        onPicture?(s)
    }

    // MARK: what is kept

    private func read() async throws -> [String: Known] {
        do { return try await Self.read(backing) } catch { throw FaceError.said(FlowClient.locked) }
    }

    private func write(_ all: [String: Known]) async { await Self.write(all, to: backing) }

    private static func read(_ backing: any PairingBacking) async throws -> [String: Known] {
        try await backing.read().flatMap { try? JSONDecoder().decode([String: Known].self, from: Data($0.utf8)) } ?? [:]
    }

    private static func write(_ all: [String: Known], to backing: any PairingBacking) async {
        if let d = try? JSONEncoder().encode(all) { await backing.write(String(decoding: d, as: UTF8.self)) }
    }

    /// That Mac is asked about this phone again the next time.
    static func forget(_ mac: String, in backing: any PairingBacking) async {
        guard var all = try? await read(backing), all.removeValue(forKey: mac) != nil else { return }
        await write(all, to: backing)
    }

    private static func said(_ e: any Error) -> String {
        switch e {
        case let FaceError.said(s): s
        case FaceError.cancelled: "\(ChipKey.name) is needed to see your Mac's screen."
        case let r as BoardStore.Refusal: r.text
        case let p as ScreenLink.Problem: p.text
        case is CancellationError: "This phone isn't connected to your Mac right now."
        case is DecodingError: "Update SmoothFlow here and on the Mac."
        default: "The connection to your Mac was lost."
        }
    }
}

/// The socket for the screen: first the handshake, then sealed messages in order.
final class ScreenLine: @unchecked Sendable {
    private let task: URLSessionWebSocketTask
    /// Guards the channel: the counters have to agree with the order on the wire.
    private let lock = NSLock()
    private var channel: ScreenLink.Channel?

    init(url: URL, session: URLSession = .shared) {
        task = session.webSocketTask(with: url)
        task.maximumMessageSize = MacSocket.maximumMessageBytes
        task.resume()
    }

    func hangUp() { task.cancel(with: .goingAway, reason: nil) }

    private func receive() async throws -> Data {
        struct Refused: Decodable { var error: String }
        switch try await task.receive() {
        case let .data(d): return d
        // The daemon's own words, before the Guard has the line.
        case let .string(s): throw ScreenLink.Problem((try? JSONDecoder().decode(Refused.self, from: Data(s.utf8)))?.error ?? "Update SmoothFlow here and on the Mac.")
        @unknown default: throw ScreenLink.Problem("Update SmoothFlow here.")
        }
    }

    func meet(phone: String, name: String, known: MacScreen.Known?, face: any FaceKey) async throws -> (ScreenLink.Channel, String, MacScreen.Known) {
        let own: (blob: Data, publicKey: Data) = if let known { (known.blob, known.key) } else { try face.make() }
        let once = P256.KeyAgreement.PrivateKey()
        let reveal = ScreenLink.Reveal(phone: phone, name: PhoneApproval.shownName(name, "iPhone"), key: own.publicKey, once: once.publicKey), commit = reveal.commit
        try await task.send(.data(JSONEncoder().encode(commit)))
        let offer = try await JSONDecoder().decode(ScreenLink.Offer.self, from: receive())
        if let known, known.isAsked == true, known.mac != offer.mac { throw MacScreen.OtherMac() }
        try offer.check(commit, known: known?.mac)
        let secret = try await face.agree(own.blob, with: offer.once, "See \(PhoneApproval.shownName(offer.name, "your Mac"))'s screen")
        try await task.send(.data(JSONEncoder().encode(reveal)))
        let t = try ScreenLink.transcript(commit, offer, reveal)
        let channel = try ScreenLink.channel(face: secret, once: once.sharedSecretFromKeyAgreement(with: .init(x963Representation: offer.once)), transcript: t, isPhone: true)
        return (channel, ScreenLink.digits(t), .init(mac: offer.mac, blob: own.blob, key: own.publicKey))
    }

    func seal(with c: ScreenLink.Channel) { lock.withLock { channel = c } }

    func say(_ m: ScreenTalk.FromPhone) {
        lock.withLock {
            guard let d = try? JSONEncoder().encode(m), let sealed = try? channel?.seal(d) else { return }
            // In the order of the calls; an error shows in `hear`.
            task.send(.data(sealed)) { _ in }
        }
    }

    /// nil once the Mac hung up.
    func hear() async throws -> ScreenTalk.Message? {
        let d: Data
        do { d = try await receive() } catch let p as ScreenLink.Problem { throw p } catch { return nil }
        return try ScreenTalk.message(lock.withLock {
            guard let plain = try channel?.open(d) else { throw ScreenLink.Problem("The connection was tampered with.") }
            return plain
        })
    }
}
