import CryptoKit
@testable import SmoothFlowGuard
import XCTest

private final class Box: VaultDrawer {
    var kept: [String: Data] = [:]
    func read(_ name: String) -> Data? { kept[name] }
    func write(_ name: String, _ data: Data) throws { kept[name] = data }
    func remove(_ name: String) { kept[name] = nil }
}

private final class Source: ScreenSource, @unchecked Sendable {
    var looks: [ScreenTalk.Look] = [], isRunning = false
    let displays = [ScreenTalk.Display(id: 1, name: "Studio", size: CGSize(width: 1000, height: 500), scale: 2)]
    let looked = DispatchSemaphore(value: 0)
    private var send: (@Sendable (ScreenTalk.Message) -> Void)?
    func start(_ send: @escaping @Sendable (ScreenTalk.Message) -> Void) throws { (self.send, isRunning) = (send, true) }
    func look(_ l: ScreenTalk.Look) {
        looks.append(l)
        send?(.picture(.init(number: 1, display: 1, rect: l.rect, parameters: [Data([1])], data: Data([2]))))
        looked.signal()
    }
    func drew(_: UInt32) {}
    func whole() {}
    var inputs: [ScreenTalk.FromPhone] = []
    func input(_ m: ScreenTalk.FromPhone) { inputs.append(m); looked.signal() }
    var followed: [AgentWindow?] = []
    func follow(_ w: AgentWindow?) { followed.append(w) }
    func stop() { isRunning = false }
}

/// Stands in for `ComputerUse`.
private final class Desk: AgentDesk, @unchecked Sendable {
    var tell: (@Sendable (ScreenTalk.Agents, AgentWindow?) -> Void)?
    var said: [ScreenTalk.FromPhone] = []
    let heard = DispatchSemaphore(value: 0)
    func phoneCame(_: UUID, _ tell: @escaping @Sendable (ScreenTalk.Agents, AgentWindow?) -> Void) { self.tell = tell; heard.signal() }
    func phoneSaid(_: UUID, _ m: ScreenTalk.FromPhone) { said.append(m); heard.signal() }
    func phoneLeft(_: UUID) { tell = nil; heard.signal() }
}

/// The phone's side, over a real socket pair.
private final class Phone {
    let wire: SocketWire, face: P256.KeyAgreement.PrivateKey
    private(set) var digits = ""
    private var channel: ScreenLink.Channel!

    init(_ share: ScreenShare, face: P256.KeyAgreement.PrivateKey, sealsWith: P256.KeyAgreement.PrivateKey? = nil) throws {
        var fds: [Int32] = [0, 0], on: Int32 = 1
        XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &fds), 0)
        for fd in fds { setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, 4) }
        (wire, self.face) = (SocketWire(fd: fds[0]), face)
        let mac = SocketWire(fd: fds[1])
        Thread.detachNewThread { share.serve(mac) }
        let once = P256.KeyAgreement.PrivateKey(), r = ScreenLink.Reveal(phone: "p1", name: "iPhone", key: face.publicKey.x963Representation, once: once.publicKey)
        XCTAssertTrue(try wire.write(JSONEncoder().encode(r.commit)))
        let o = try JSONDecoder().decode(ScreenLink.Offer.self, from: XCTUnwrap(wire.read()))
        try o.check(r.commit, known: nil)
        XCTAssertTrue(try wire.write(JSONEncoder().encode(r)))
        let t = try ScreenLink.transcript(r.commit, o, r), theirs = try P256.KeyAgreement.PublicKey(x963Representation: o.once)
        digits = ScreenLink.digits(t)
        channel = try ScreenLink.channel(face: (sealsWith ?? face).sharedSecretFromKeyAgreement(with: theirs), once: once.sharedSecretFromKeyAgreement(with: theirs), transcript: t, isPhone: true)
        say(.whole)
    }

    func say(_ m: ScreenTalk.FromPhone) { _ = wire.write(try! channel.seal(JSONEncoder().encode(m))) }
    func hear() -> ScreenTalk.Message? { wire.read().flatMap { try? ScreenTalk.message(channel.open($0)) } }
}

final class ScreenShareTests: XCTestCase {
    private let box = Box(), source = Source(), face = P256.KeyAgreement.PrivateKey()
    private lazy var share = ScreenShare(drawer: box, name: "Studio") { [source] in source }

    @MainActor private func until(_ what: String, _ done: () -> Bool) {
        let end = Date() + 5
        while !done(), Date() < end { RunLoop.main.run(until: Date() + 0.01) }
        XCTAssertTrue(done(), what)
    }

    @MainActor func testFingersReachTheMacOnlyOnceAllowed() throws {
        share.patience = 5
        let phone = try Phone(share, face: face)
        XCTAssertEqual(phone.hear(), .said(.asking))
        until("the question") { share.question != nil }
        phone.say(.type("too early"))
        share.answer(false, to: share.question!)
        guard case .said(.ended) = phone.hear() else { return XCTFail("it was allowed") }
        XCTAssertTrue(source.inputs.isEmpty)
        until("the answer is taken") { share.question == nil }

        let other = try Phone(share, face: face)
        XCTAssertEqual(other.hear(), .said(.asking))
        until("the question") { share.question != nil }
        share.answer(true, to: share.question!)
        XCTAssertEqual(other.hear(), .said(.displays(source.displays)))
        other.say(.button(.left, isDown: true))
        XCTAssertEqual(source.looked.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(source.inputs, [.button(.left, isDown: true)])
    }

    @MainActor func testANewPhoneIsAskedAboutOnceAndThenSees() throws {
        let phone = try Phone(share, face: face)
        XCTAssertEqual(phone.hear(), .said(.asking))
        until("the question") { share.question != nil }
        XCTAssertEqual(share.question?.digits, phone.digits)
        XCTAssertFalse(source.isRunning)
        share.answer(true, to: share.question!)
        XCTAssertEqual(phone.hear(), .said(.displays(source.displays)))
        until("who sees it") { share.watcher == "iPhone" && share.question == nil }
        phone.say(.look(.init(display: 1, rect: CGRect(x: 900, y: 0, width: 400, height: 400), width: 800, height: 800)))
        guard case let .picture(p) = phone.hear() else { return XCTFail("no picture") }
        XCTAssertEqual(p.rect, CGRect(x: 900, y: 0, width: 100, height: 400))
        share.stop("Stopped on your Mac.")
        XCTAssertEqual(phone.hear(), .said(.ended("Stopped on your Mac.")))
        XCTAssertNil(phone.hear())
        until("nobody sees it") { share.watcher == nil && !source.isRunning }

        let again = try Phone(share, face: face)
        XCTAssertEqual(again.hear(), .said(.displays(source.displays)), "it is known now")
        try share.forget("p1")
        XCTAssertEqual(again.hear(), .said(.ended("Your Mac no longer allows this phone.")))
        XCTAssertEqual(try Phone(share, face: face).hear(), .said(.asking))
    }

    @MainActor func testNoIsNo() throws {
        let phone = try Phone(share, face: face)
        XCTAssertEqual(phone.hear(), .said(.asking))
        until("the question") { share.question != nil }
        share.answer(false, to: share.question!)
        XCTAssertEqual(phone.hear(), .said(.ended("Your Mac said no.")))
        XCTAssertTrue(share.allowed.isEmpty)
        XCTAssertFalse(source.isRunning)
    }

    @MainActor func testWithoutTheFaceNobodyIsEvenAsked() throws {
        try ScreenPhones(drawer: box).add(.init(phone: "p1", name: "iPhone", key: face.publicKey.x963Representation, once: face.publicKey), now: Date())
        let thief = try Phone(share, face: face, sealsWith: .init())
        XCTAssertNil(thief.hear())
        RunLoop.main.run(until: Date() + 0.1)
        XCTAssertNil(share.question)
        XCTAssertFalse(source.isRunning)
    }

    @MainActor func testAKnownNameWithAnotherKeyIsAStranger() throws {
        try ScreenPhones(drawer: box).add(.init(phone: "p1", name: "iPhone", key: face.publicKey.x963Representation, once: face.publicKey), now: Date())
        let other = try Phone(share, face: .init())
        XCTAssertEqual(other.hear(), .said(.asking))
        until("the question") { share.question != nil }
        let second = try Phone(share, face: .init())
        XCTAssertEqual(second.hear(), .said(.asking))
        XCTAssertEqual(second.hear(), .said(.ended("Your Mac is already asking about a phone. Answer that first.")))
        XCTAssertEqual(share.question?.digits, other.digits)
        share.answer(false, to: share.question!)
        XCTAssertEqual(other.hear(), .said(.ended("Your Mac said no.")))
    }

    @MainActor func testAPhoneThatWentAwayDoesntBlockTheNext() throws {
        let gone = try Phone(share, face: face)
        XCTAssertEqual(gone.hear(), .said(.asking))
        until("the question") { share.question != nil }
        gone.wire.hangUp()
        let other = try Phone(share, face: .init())
        XCTAssertEqual(other.hear(), .said(.asking))
        until("the other's question") { share.question?.digits == other.digits }
        share.answer(true, to: share.question!)
        XCTAssertEqual(other.hear(), .said(.displays(source.displays)))
    }

    /// Somebody who sees the Mac through another app on the same phone has to leave SmoothFlow to answer.
    @MainActor func testAYesCountsForAPhoneThatLeft() throws {
        let gone = try Phone(share, face: face)
        XCTAssertEqual(gone.hear(), .said(.asking))
        until("the question") { share.question != nil }
        gone.wire.hangUp()
        RunLoop.main.run(until: Date() + 0.8)
        XCTAssertEqual(share.question?.digits, gone.digits, "it waits for the person")
        share.answer(true, to: share.question!)
        until("the question goes") { share.question == nil }
        XCTAssertFalse(source.isRunning)
        XCTAssertNil(share.watcher)
        XCTAssertEqual(try Phone(share, face: face).hear(), .said(.displays(source.displays)))
    }

    @MainActor func testAPhoneThatLeftIsntAskedAboutForever() throws {
        share.patience = 0.5
        let gone = try Phone(share, face: face)
        XCTAssertEqual(gone.hear(), .said(.asking))
        until("the question") { share.question != nil }
        gone.wire.hangUp()
        until("the question goes") { share.question == nil }
        XCTAssertTrue(share.allowed.isEmpty)
    }

    @MainActor func testTheSamePhoneAskingAgainReplacesItsQuestion() throws {
        let first = try Phone(share, face: face)
        XCTAssertEqual(first.hear(), .said(.asking))
        until("the question") { share.question != nil }
        let old = share.question!
        let again = try Phone(share, face: face)
        XCTAssertEqual(first.hear(), .said(.ended("This phone asked again.")))
        until("the new question") { share.question?.digits == again.digits }
        share.answer(true, to: old)
        XCTAssertTrue(share.allowed.isEmpty, "an answer to the old digits allows nothing")
        share.answer(true, to: share.question!)
        XCTAssertEqual(again.hear(), .said(.asking))
        XCTAssertEqual(again.hear(), .said(.displays(source.displays)))
    }

    @MainActor func testNobodyIsAskedWhileTheScreenCantBeSeen() throws {
        let shut = ScreenShare(drawer: box, name: "Studio") { throw ScreenShare.Problem("Switch it on.") }
        let phone = try Phone(shut, face: face)
        XCTAssertEqual(phone.hear(), .said(.ended("Switch it on.")))
        RunLoop.main.run(until: Date() + 0.1)
        XCTAssertNil(shut.question)
        XCTAssertTrue(shut.allowed.isEmpty)
    }

    @MainActor func testThePhonesAreListedWithoutTheirKeysAndForgotten() throws {
        try ScreenPhones(drawer: box).add(.init(phone: "p1", name: "iPhone", key: face.publicKey.x963Representation, once: face.publicKey), now: Date(timeIntervalSince1970: 5))
        let use = ComputerUse(screen: share)
        let listed = try XCTUnwrap((use.handle("phones", agent: "SmoothFlow", [:]) as? [String: Any])?["phones"] as? [[String: Any]])
        XCTAssertEqual(listed.map(\.keys.count), [3])
        XCTAssertEqual(listed.first?["name"] as? String, "iPhone")
        XCTAssertEqual(listed.first?["since"] as? Double, 5)
        _ = try use.handle("phones.forget", agent: "SmoothFlow", ["phone": "p1"])
        XCTAssertTrue(share.allowed.isEmpty)
    }

    private func known() throws -> Phone {
        try ScreenPhones(drawer: box).add(.init(phone: "p1", name: "iPhone", key: face.publicKey.x963Representation, once: face.publicKey), now: Date())
        return try Phone(share, face: face)
    }

    /// An older phone gives up on a word it doesn't know, so it must never get this one.
    @MainActor func testAPhoneHearsAboutAgentsOnlyOnceItAsks() throws {
        let desk = Desk()
        share.desk = desk
        let phone = try known()
        guard case let .said(.displays(d)) = phone.hear() else { return XCTFail("no displays") }
        XCTAssertEqual(d.map(\.tellsAgents), [true])
        // Before it asked, it can't say anything about them either.
        phone.say(.takeOver)
        phone.say(.look(.init(display: 1, rect: CGRect(x: 0, y: 0, width: 100, height: 100), width: 100, height: 100)))
        guard case .picture = phone.hear() else { return XCTFail("no picture") }
        XCTAssertNil(desk.tell)
        XCTAssertEqual(desk.said, [])

        phone.say(.agents)
        XCTAssertEqual(desk.heard.wait(timeout: .now() + 5), .success)
        let window = AgentWindow(id: 9, frame: CGRect(x: 100, y: 50, width: 400, height: 300))
        let now = ScreenTalk.Agents(work: .init(agent: "ivy", app: "Notes"), window: window.display(named: "Notes", from: .zero))
        desk.tell?(now, window)
        XCTAssertEqual(phone.hear(), .said(.agents(now)))
        XCTAssertEqual(source.followed, [window])
        // Again is a sign of life.
        for m: ScreenTalk.FromPhone in [.agents, .answer(question: UUID(), with: .no), .takeOver, .handBack, .stopAgents] {
            phone.say(m)
            XCTAssertEqual(desk.heard.wait(timeout: .now() + 5), .success)
            XCTAssertEqual(desk.said.last, m)
        }
        phone.wire.hangUp()
        until("it is gone") { desk.tell == nil }
    }

    /// A Mac that knows nothing of agents doesn't say it does.
    @MainActor func testWithoutAgentsNothingIsPromised() throws {
        guard case let .said(.displays(d)) = try known().hear() else { return XCTFail("no displays") }
        XCTAssertNil(d.first?.tellsAgents)
    }

    @MainActor func testTheAgentsWindowIsOnlyLookedAt() throws {
        let desk = Desk()
        share.desk = desk
        let phone = try known()
        _ = phone.hear()
        phone.say(.agents)
        XCTAssertEqual(desk.heard.wait(timeout: .now() + 5), .success)
        func look(_ id: UInt32) { phone.say(.look(.init(display: id, rect: CGRect(x: 300, y: 0, width: 500, height: 100), width: 100, height: 100))) }
        // No window yet: nothing to show, and nothing to click on.
        look(ScreenTalk.agentWindow)
        phone.say(.button(.left, isDown: true))
        // Heard after both.
        phone.say(.agents)
        XCTAssertEqual(desk.heard.wait(timeout: .now() + 5), .success)
        XCTAssertTrue(source.looks.isEmpty && source.inputs.isEmpty)
        let window = AgentWindow(id: 9, frame: CGRect(x: 100, y: 50, width: 400, height: 300))
        desk.tell?(.init(window: window.display(named: "Notes", from: .zero)), window)
        guard case .said(.agents) = phone.hear() else { return XCTFail("not told") }
        look(ScreenTalk.agentWindow)
        XCTAssertEqual(source.looked.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(source.looks.map(\.rect), [CGRect(x: 300, y: 0, width: 100, height: 100)], "kept inside the window")
        for m: ScreenTalk.FromPhone in [.point(display: 1, at: .zero), .button(.left, isDown: true), .scroll(.init(width: 0, height: 5)), .type("a"), .key("return"), .button(.left, isDown: false)] { phone.say(m) }
        XCTAssertEqual(source.looked.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(source.inputs, [.button(.left, isDown: false)], "only letting go")
        look(1)
        XCTAssertEqual(source.looked.wait(timeout: .now() + 5), .success)
        phone.say(.type("a"))
        XCTAssertEqual(source.looked.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(source.inputs.last, .type("a"))
    }

    @MainActor func testNobodyThereIsNo() throws {
        share.patience = 0.1
        let phone = try Phone(share, face: face)
        XCTAssertEqual(phone.hear(), .said(.asking))
        XCTAssertEqual(phone.hear(), .said(.ended("Nobody answered on your Mac.")))
        until("the question goes") { share.question == nil }
    }
}
