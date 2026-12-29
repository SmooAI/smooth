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
    @ObservationIgnored var window: ScreenWindow?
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
        if case .compare = state { close() } else { end("Closed while you were in another app.") }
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
        while let m = try await line.hear() {
            try Task.checkCancellation()
            switch m {
            case .said(.asking):
                // Before the digits show: with them the person may leave for the Mac.
                var waiting = kept
                waiting.isAsked = true
                all[mac] = waiting
                await write(all)
                state = .compare(digits)
            case let .said(.displays(d)):
                all[mac] = kept
                await write(all)
                began(d)
            case let .said(.pointer(id, at)): moved(id, at)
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
    }

    func choose(_ d: ScreenTalk.Display) {
        guard d != display else { return }
        display = d
        window = view.width > 0 ? ScreenWindow(display: d.size, view: view, center: pointer) : nil
        asked = nil
    }

    func resized(to v: CGSize) {
        guard v != view, v.width > 0, v.height > 0 else { return }
        view = v
        guard let display else { return }
        // Turned: who saw all of it still does.
        let sawAll = window.map { $0.zoom <= $0.whole * 1.01 } ?? false
        window = ScreenWindow(display: display.size, view: v, zoom: sawAll ? 0 : window?.zoom, center: window?.center ?? pointer)
    }

    func moved(_ id: UInt32, _ at: CGPoint) {
        if id != display?.id {
            guard follows, let d = displays.first(where: { $0.id == id }) else { pointer = nil; return }
            pointer = at
            return choose(d)
        }
        pointer = at
    }

    /// Once for every frame the phone draws.
    func tick(seconds: Double, now: Double, scale: CGFloat, isPinching: Bool) {
        guard state == .live, let display, var w = window else { return }
        if follows, let pointer {
            w.glide(to: w.following(pointer), seconds: seconds)
            window = w
        }
        let l = w.look(display.id, pixels: scale)
        // Every size starts the video over, so not at every step of a pinch.
        guard l != asked, now - askedAt > (isPinching ? 0.25 : 0.04) else { return }
        (asked, askedAt) = (l, now)
        line?.say(.look(l))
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
        do {
            return try await backing.read().flatMap { try? JSONDecoder().decode([String: Known].self, from: Data($0.utf8)) } ?? [:]
        } catch { throw FaceError.said(FlowClient.locked) }
    }

    private func write(_ all: [String: Known]) async {
        if let d = try? JSONEncoder().encode(all) { await backing.write(String(decoding: d, as: UTF8.self)) }
    }

    /// The Mac is asked about this phone again the next time.
    func forget() async {
        guard var all = try? await read() else { return }
        all[mac] = nil
        await write(all)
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
