import CryptoKit
@testable import SmoothFlow
import XCTest

/// The phone's half of a yes. The Mac's half is in SmoothFlowGuardTests, the crypto is shared.
@MainActor
final class ApprovalsTests: XCTestCase {
    /// SmoothFlow Guard, as far as the phone notices.
    private final class Guarded {
        let identity = P256.Signing.PrivateKey(), secret = Data(repeating: 7, count: 32), once = P256.KeyAgreement.PrivateKey(), answer = P256.KeyAgreement.PrivateKey()
        var hello: PhoneApproval.Hello?
        var isIn = true
        var questions: [PhoneApproval.Signed] = []
        var said: [[String: JSONValue]] = []
        var refusal: String?
        var link: PhoneApproval.Link { .init(mac: identity.publicKey.x963Representation, secret: secret, name: "Ada's Mac") }

        func question(by key: P256.Signing.PrivateKey? = nil, phone: String = "phone-1") throws -> PhoneApproval.Signed {
            try .init(.init(id: "q1", phone: phone, agent: "ivy", site: "github.com", choices: [.init(id: "l1", title: "GitHub", username: "ada")], until: 1,
                            half: once.publicKey.x963Representation, answerTo: answer.publicKey.x963Representation), by: key ?? identity)
        }

        func answer(_ w: [String: JSONValue]) throws -> Data {
            said.append(w)
            if let refusal { throw BoardStore.Refusal(text: refusal) }
            if w["do"] == .string("hello") { hello = try read(w["hello"]) }
            if w["do"] == .string("questions") { return try JSONEncoder().encode(PhoneApproval.Asked(connected: isIn, questions: questions, seen: "\(said.count)")) }
            return Data("{}".utf8)
        }

        func read<T: Decodable>(_ v: JSONValue?) throws -> T { try JSONDecoder().decode(T.self, from: JSONEncoder().encode(XCTUnwrap(v))) }
    }

    /// Says yes, or doesn't.
    private struct Face: FaceKey {
        var error: FaceError?
        func make() throws -> (blob: Data, publicKey: Data) { try PretendKey().make() }
        func agree(_ blob: Data, with half: Data, _ r: String) async throws -> SharedSecret {
            if let error { throw error }
            return try await PretendKey().agree(blob, with: half, r)
        }
    }

    private let mac = Guarded(), kept = MemoryPairingBacking()
    private func phone(_ face: Face = Face()) -> Approvals {
        let a = Approvals(ask: { [mac] in try mac.answer($0) }, face: face, backing: kept)
        a.pause = .milliseconds(20)
        return a
    }

    /// Runs `follow` until `when`.
    private func follow(_ a: Approvals, until when: () -> Bool) async {
        let t = Task { await a.follow() }
        for _ in 0 ..< 200 where !when() { try? await Task.sleep(for: .milliseconds(10)) }
        t.cancel()
        XCTAssertTrue(when())
    }

    func testYesOpensTheVaultKeyForThatQuestionOnly() async throws {
        let a = phone()
        let none = await a.connect(mac.link, phone: "phone-1", name: "iPhone")
        XCTAssertNil(none)
        let hello = try XCTUnwrap(mac.hello)
        XCTAssertTrue(hello.isRight(for: mac.link))
        XCTAssertEqual(a.mac?.isIn, false)

        mac.questions = [try mac.question()]
        await follow(a) { a.shown != nil }
        XCTAssertEqual(a.mac?.isIn, true)
        let w = try XCTUnwrap(a.shown)
        let wrong = await a.yes(w, w.question.choices[0])
        XCTAssertNil(wrong)
        let sent = try XCTUnwrap(mac.said.last { $0["do"] == .string("yes") })
        let sealed: PhoneApproval.Sealed = try mac.read(sent["sealed"])
        let yes = try PhoneApproval.open(sealed, with: mac.answer, question: w.signed.question)
        let key = try PhoneApproval.wrapping(mac.once.sharedSecretFromKeyAgreement(with: .init(x963Representation: hello.key)), phone: "phone-1")
        XCTAssertEqual(yes, .init(choice: "l1", key: key))
        XCTAssertThrowsError(try PhoneApproval.open(sealed, with: mac.answer, question: mac.question().question + Data(" ".utf8)))
        XCTAssertNil(a.shown)

        let again = phone()
        await again.read()
        XCTAssertEqual(again.mac, a.mac, "it is remembered")
        await again.forget()
        let json = await kept.read()
        XCTAssertNil(json)
    }

    func testAQuestionThatTheMacDidNotSignIsNotShown() async throws {
        let a = phone()
        _ = await a.connect(mac.link, phone: "phone-1", name: "iPhone")
        mac.questions = [try mac.question(by: .init()), try mac.question(phone: "phone-2")]
        await follow(a) { a.mac?.isIn == true }
        XCTAssertTrue(a.waiting.isEmpty)
    }

    func testWithoutTheFaceNothingIsSent() async throws {
        for (error, said) in [(FaceError.cancelled, nil), (.said("no face"), "no face")] as [(FaceError, String?)] {
            let a = phone(Face(error: error))
            _ = await a.connect(mac.link, phone: "phone-1", name: "iPhone")
            mac.questions = [try mac.question()]
            await follow(a) { a.shown != nil }
            let w = try XCTUnwrap(a.shown)
            let why = await a.yes(w, w.question.choices[0])
            XCTAssertEqual(why, said)
            XCTAssertEqual(a.waiting, [w], "it still waits")
            XCTAssertFalse(mac.said.contains { $0["do"] == .string("yes") })
        }
    }

    func testAMacThatAnswersAtOnceIsNotAskedWithoutEnd() async throws {
        let a = phone()
        a.pause = .milliseconds(100)
        _ = await a.connect(mac.link, phone: "phone-1", name: "iPhone")
        let t = Task { await a.follow() }
        try await Task.sleep(for: .milliseconds(450))
        t.cancel()
        XCTAssertTrue(2 ... 6 ~= mac.said.count, "\(mac.said.count)")
    }

    func testNoAndLater() async throws {
        let a = phone()
        _ = await a.connect(mac.link, phone: "phone-1", name: "iPhone")
        mac.questions = [try mac.question()]
        await follow(a) { a.shown != nil }
        let w = try XCTUnwrap(a.shown)
        a.putOff(w)
        XCTAssertNil(a.shown)
        XCTAssertEqual(a.waiting.count, 1)
        a.bringBack()
        XCTAssertEqual(a.shown, w)
        let why = await a.no(w)
        XCTAssertNil(why)
        guard case let .string(proof) = mac.said.last?["proof"] else { return XCTFail("no proof") }
        XCTAssertTrue(PhoneApproval.isNo(Data(base64Encoded: proof)!, "q1", PhoneApproval.lasting(mac.secret)))
    }

    func testAMacThatRefusesOrForgotSaysSo() async throws {
        let a = phone()
        mac.refusal = "that code isn't on your Mac's screen any more"
        let why = await a.connect(mac.link, phone: "phone-1", name: "iPhone")
        XCTAssertEqual(why, mac.refusal)
        XCTAssertNil(a.mac)
        mac.refusal = nil
        _ = await a.connect(mac.link, phone: "phone-1", name: "iPhone")
        await follow(a) { a.mac?.isIn == true }
        mac.isIn = false
        await follow(a) { a.problem != nil }
        XCTAssertEqual(a.problem?.contains("doesn't know this phone"), true)
    }
}
