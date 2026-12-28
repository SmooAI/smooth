import CryptoKit
@testable import SmoothFlowGuard
import XCTest

final class ScreenLinkTests: XCTestCase {
    private let identity = P256.Signing.PrivateKey(), macOnce = P256.KeyAgreement.PrivateKey()
    private let face = P256.KeyAgreement.PrivateKey(), phoneOnce = P256.KeyAgreement.PrivateKey()

    private func reveal() -> ScreenLink.Reveal { .init(phone: "p1", name: "iPhone", key: face.publicKey.x963Representation, once: phoneOnce.publicKey) }
    private func offer(_ c: ScreenLink.Commit) throws -> ScreenLink.Offer { try .init(name: "Studio", identity: identity, once: macOnce.publicKey, to: c) }

    private func ends(phoneFace: P256.KeyAgreement.PrivateKey? = nil) throws -> (phone: ScreenLink.Channel, mac: ScreenLink.Channel) {
        let r = reveal(), o = try offer(r.commit), t = try ScreenLink.transcript(r.commit, o, r)
        return try (
            ScreenLink.channel(face: (phoneFace ?? face).sharedSecretFromKeyAgreement(with: macOnce.publicKey), once: phoneOnce.sharedSecretFromKeyAgreement(with: macOnce.publicKey), transcript: t, isPhone: true),
            ScreenLink.channel(face: macOnce.sharedSecretFromKeyAgreement(with: face.publicKey), once: macOnce.sharedSecretFromKeyAgreement(with: phoneOnce.publicKey), transcript: t, isPhone: false)
        )
    }

    func testBothEndsUnderstandEachOther() throws {
        var (phone, mac) = try ends()
        for i in 0 ..< 3 {
            XCTAssertEqual(try mac.open(phone.seal(Data("up \(i)".utf8))), Data("up \(i)".utf8))
            XCTAssertEqual(try phone.open(mac.seal(Data("down \(i)".utf8))), Data("down \(i)".utf8))
        }
        XCTAssertEqual(try phone.open(mac.seal(Data())), Data())
    }

    func testAnotherPhonesKeyOpensNothing() throws {
        var (phone, mac) = try ends(phoneFace: .init())
        XCTAssertThrowsError(try mac.open(phone.seal(Data("hi".utf8))))
        XCTAssertThrowsError(try phone.open(mac.seal(Data("picture".utf8))))
    }

    func testNothingRepeatedSkippedChangedOrSentBackOpens() throws {
        var (phone, mac) = try ends()
        let a = try phone.seal(Data("a".utf8)), b = try phone.seal(Data("b".utf8))
        XCTAssertThrowsError(try mac.open(b))
        XCTAssertThrowsError(try phone.open(a))
        var bent = a
        bent[bent.startIndex] ^= 1
        XCTAssertThrowsError(try mac.open(bent))
        XCTAssertThrowsError(try mac.open(Data(a.prefix(5))))
        XCTAssertEqual(try mac.open(a), Data("a".utf8))
        XCTAssertThrowsError(try mac.open(a))
        XCTAssertEqual(try mac.open(b), Data("b".utf8))
    }

    func testTheOfferIsFromTheMacThePhoneKnows() throws {
        let r = reveal(), o = try offer(r.commit)
        XCTAssertNoThrow(try o.check(r.commit, known: nil))
        XCTAssertNoThrow(try o.check(r.commit, known: identity.publicKey.x963Representation))
        XCTAssertThrowsError(try o.check(r.commit, known: P256.Signing.PrivateKey().publicKey.x963Representation))
        XCTAssertThrowsError(try o.check(reveal().commit, known: nil), "signed for another phone's connection")
        var other = o
        other.once = P256.KeyAgreement.PrivateKey().publicKey.x963Representation
        XCTAssertThrowsError(try other.check(r.commit, known: nil))
        other = o
        other.name = "Your Mac"
        XCTAssertThrowsError(try other.check(r.commit, known: nil))
    }

    func testThePhoneCantChooseItsKeysAfterSeeingTheMacs() throws {
        let r = reveal(), o = try offer(r.commit)
        var other = r
        other.key = P256.KeyAgreement.PrivateKey().publicKey.x963Representation
        XCTAssertThrowsError(try ScreenLink.transcript(r.commit, o, other))
        other = r
        other.name = "Somebody else"
        XCTAssertThrowsError(try ScreenLink.transcript(r.commit, o, other))
        var newer = r.commit
        newer.v = 2
        XCTAssertThrowsError(try ScreenLink.transcript(newer, o, r))
    }

    func testTheDigitsAreTheSameOnBothAndOtherwiseDiffer() throws {
        let r = reveal(), o = try offer(r.commit), d = try ScreenLink.digits(ScreenLink.transcript(r.commit, o, r))
        let sent = try JSONDecoder().decode(ScreenLink.Offer.self, from: JSONEncoder().encode(o))
        XCTAssertEqual(d, try ScreenLink.digits(ScreenLink.transcript(r.commit, sent, r)))
        XCTAssertNotNil(d.range(of: #"^\d{3} \d{3}$"#, options: .regularExpression), d)
        let between = try ScreenLink.Offer(name: "Studio", identity: .init(), once: P256.KeyAgreement.PrivateKey().publicKey, to: r.commit)
        XCTAssertNotEqual(try ScreenLink.transcript(r.commit, o, r), try ScreenLink.transcript(r.commit, between, r))
        XCTAssertEqual(ScreenLink.digits(Data("x".utf8)).count, 7)
    }
}
