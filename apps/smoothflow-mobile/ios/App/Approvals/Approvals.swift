import Foundation
import Observation
import UIKit

/// Sign-ins on the Mac that this phone may approve (SMOODEV-4325). The crypto is
/// `PhoneApproval`, shared with SmoothFlow Guard on the Mac.
@MainActor
@Observable
final class Approvals {
    /// The Mac whose vault this phone may open.
    struct Mac: Codable, Equatable, Sendable {
        var name: String
        /// Its signing key, from the code.
        var key: Data
        /// What finds this phone's own key in the chip.
        var blob: Data
        var phone: String
        var lasting: Data
        /// The Mac said this phone may answer. Until then the finger there is missing.
        var isIn = false
    }

    struct Waiting: Identifiable, Equatable, Sendable {
        var question: PhoneApproval.Question
        var signed: PhoneApproval.Signed
        var id: String { question.id }
    }

    private(set) var mac: Mac?
    private(set) var waiting: [Waiting] = []
    /// Swiped away: a bar brings it back.
    private(set) var later: Set<String> = []
    private(set) var problem: String?

    typealias Ask = @MainActor (_ with: [String: JSONValue]) async throws -> Data
    private let ask: Ask
    private let face: any FaceKey
    private let backing: any PairingBacking
    private var seen: String?
    private var isRead = false
    /// At least this long between two requests.
    var pause: Duration = .milliseconds(500)

    init(ask: @escaping Ask, face: any FaceKey, backing: any PairingBacking) {
        (self.ask, self.face, self.backing) = (ask, face, backing)
    }

    convenience init(ask: @escaping Ask) {
        #if DEBUG
            if ProcessInfo.processInfo.environment["SMOOTHFLOW_UI_TEST"] == "1" {
                self.init(ask: ask, face: PretendKey(), backing: MemoryPairingBacking())
                return
            }
        #endif
        self.init(ask: ask, face: ChipKey(), backing: KeychainPairingBacking(service: "ai.smoo.smoothflow.approvals"))
    }

    var shown: Waiting? { waiting.first { !later.contains($0.id) } }

    // MARK: connecting

    func read() async {
        guard !isRead, let json = try? await backing.read() as String?? else { return }
        isRead = true
        if mac == nil { mac = json.flatMap { try? JSONDecoder().decode(Mac.self, from: Data($0.utf8)) } }
    }

    private func keep(_ m: Mac?) async {
        mac = m
        isRead = true
        if let m, let d = try? JSONEncoder().encode(m) { await backing.write(String(decoding: d, as: UTF8.self)) } else { await backing.clear() }
    }

    /// Answers the code on the Mac's screen. What went wrong, or nil.
    func connect(_ link: PhoneApproval.Link, phone: String, name: String = UIDevice.current.name) async -> String? {
        do {
            let made = try face.make()
            let hello = PhoneApproval.Hello(link: link, phone: phone, name: PhoneApproval.shownName(name, "iPhone"), key: made.publicKey)
            _ = try await ask(["do": .string("hello"), "hello": Self.json(hello)])
            await keep(Mac(name: link.name, key: link.mac, blob: made.blob, phone: phone, lasting: PhoneApproval.lasting(link.secret)))
            (waiting, later, seen, problem) = ([], [], nil, nil)
            return nil
        } catch { return Self.said(error) }
    }

    func forget() async {
        await keep(nil)
        (waiting, later, seen, problem) = ([], [], nil, nil)
    }

    // MARK: questions

    /// Asks the Mac over and over; it answers when there is something new. Runs while the
    /// app is open and connected.
    func follow() async {
        await read()
        seen = nil
        var rounds = 0
        while !Task.isCancelled, let mac {
            // Also when it answers at once, whatever its reasons.
            defer { rounds += 1 }
            if rounds > 0 { try? await Task.sleep(for: pause) }
            if Task.isCancelled { return }
            do {
                let data = try await ask(["do": .string("questions"), "phone": .string(mac.phone), "seen": seen.map { .string($0) } ?? .null])
                guard !Task.isCancelled, self.mac?.blob == mac.blob else { continue }
                let a = try JSONDecoder().decode(PhoneApproval.Asked.self, from: data)
                await take(a, mac)
                // The finger on the Mac comes in seconds, and a Mac that lost this phone has nothing to say.
                if !a.connected { try? await Task.sleep(for: .seconds(mac.isIn ? 30 : 1)) }
            } catch is CancellationError {
                try? await Task.sleep(for: .seconds(2))
            } catch {
                waiting = []
                problem = Self.said(error)
                seen = nil
                try? await Task.sleep(for: .seconds(15))
            }
        }
    }

    private func take(_ a: PhoneApproval.Asked, _ from: Mac) async {
        // One that isn't signed by that Mac is dropped, and said nowhere: it is somebody's try.
        let new = a.questions.compactMap { s in (try? s.opened(mac: from.key, phone: from.phone)).map { Waiting(question: $0, signed: s) } }
        if waiting != new { waiting = new }
        later.formIntersection(new.map(\.id))
        seen = a.seen
        problem = a.connected || !from.isIn ? nil : "\(from.name) doesn't know this phone any more. Connect it again there: Settings, Vault."
        if a.connected, !from.isIn {
            var m = from
            m.isIn = true
            await keep(m)
        }
    }

    func putOff(_ w: Waiting) { later.insert(w.id) }
    func bringBack() { later = [] }

    /// Face ID, then the Mac fills it in. What went wrong, or nil.
    func yes(_ w: Waiting, _ choice: PhoneApproval.Question.Choice) async -> String? {
        guard let mac else { return nil }
        let q = w.question
        do {
            let secret = try await face.agree(mac.blob, with: q.half, "Sign \(q.agent) in to \(q.site)\(choice.username.isEmpty ? "" : " as \(choice.username)")")
            let sealed = try PhoneApproval.seal(.init(choice: choice.id, key: PhoneApproval.wrapping(secret, phone: mac.phone)), to: q, question: w.signed.question)
            _ = try await ask(["do": .string("yes"), "phone": .string(mac.phone), "question": .string(q.id), "signed": .string(w.signed.question.base64EncodedString()), "sealed": Self.json(sealed)])
            waiting.removeAll { $0.id == w.id }
            return nil
        } catch FaceError.cancelled {
            return nil
        } catch { return Self.said(error) }
    }

    func no(_ w: Waiting) async -> String? {
        guard let mac else { return nil }
        do {
            _ = try await ask(["do": .string("no"), "phone": .string(mac.phone), "question": .string(w.id), "proof": .string(PhoneApproval.no(w.id, mac.lasting).base64EncodedString())])
            waiting.removeAll { $0.id == w.id }
            return nil
        } catch { return Self.said(error) }
    }

    private static func json(_ v: some Encodable) throws -> JSONValue { try JSONDecoder().decode(JSONValue.self, from: JSONEncoder().encode(v)) }

    private static func said(_ e: any Error) -> String {
        switch e {
        case let FaceError.said(s): s
        case FaceError.changed: "\(ChipKey.name) on this phone was changed, so it no longer opens the vault. Connect this phone again."
        case let r as BoardStore.Refusal: r.text
        case let p as PhoneApproval.Problem: p.text
        case is CancellationError: "This phone isn't connected to your Mac right now."
        default: "That didn't work. Update SmoothFlow here and on the Mac."
        }
    }
}
