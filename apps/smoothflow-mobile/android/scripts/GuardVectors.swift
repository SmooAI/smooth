// Writes app/src/test/resources/guard-vectors.json: what the Mac's own code (SmoothFlow Guard,
// apps/smoothflow/Guard/Shared) says and computes, for the Kotlin twin to be held against.
//
//   cd apps/smoothflow-mobile/android
//   swiftc -parse-as-library -o /tmp/guard-vectors ../../smoothflow/Guard/Shared/*.swift scripts/GuardVectors.swift
//   /tmp/guard-vectors > app/src/test/resources/guard-vectors.json
//
// The keys in it are made here, for this file only. Signatures are random, so every run differs.
import CryptoKit
import Foundation

@main
enum GuardVectors {
    static func text(_ d: Data) -> String { d.base64EncodedString() }
    static func json(_ v: some Encodable) throws -> String { String(decoding: try JSONEncoder().encode(v), as: UTF8.self) }
    static func box(_ r: CGRect) -> [Double] { [r.minX, r.minY, r.width, r.height].map(Double.init) }
    static func point(_ p: CGPoint) -> [Double] { [Double(p.x), Double(p.y)] }

    static func main() throws {
        let all = try JSONSerialization.data(withJSONObject: ["screen": screen(), "talk": talk(), "window": window(), "approval": approval()], options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        FileHandle.standardOutput.write(all + Data("\n".utf8))
    }

    static func screen() throws -> [String: Any] {
        let mac = P256.Signing.PrivateKey(), macOnce = P256.KeyAgreement.PrivateKey(), face = P256.KeyAgreement.PrivateKey(), once = P256.KeyAgreement.PrivateKey()
        var reveal = ScreenLink.Reveal(phone: "phone-1", name: "Tür 7", key: face.publicKey.x963Representation, once: once.publicKey)
        reveal.salt = Data((0 ..< 32).map { UInt8($0) })
        let offer = try ScreenLink.Offer(name: "Zoë's Mac", identity: mac, once: macOnce.publicKey, to: reveal.commit)
        let t = try ScreenLink.transcript(reveal.commit, offer, reveal)
        var there = try ScreenLink.channel(face: macOnce.sharedSecretFromKeyAgreement(with: face.publicKey), once: macOnce.sharedSecretFromKeyAgreement(with: once.publicKey), transcript: t, isPhone: false)
        var here = try ScreenLink.channel(face: face.sharedSecretFromKeyAgreement(with: macOnce.publicKey), once: once.sharedSecretFromKeyAgreement(with: macOnce.publicKey), transcript: t, isPhone: true)
        let words = ["first", "second", ""].map { Data($0.utf8) }
        return try [
            "phone": reveal.phone, "name": reveal.name, "face": text(face.rawRepresentation), "once": text(once.rawRepresentation), "salt": text(reveal.salt),
            "commit": json(reveal.commit), "offer": json(offer), "reveal": json(reveal), "transcript": text(t), "digits": ScreenLink.digits(t),
            "fromMac": words.map { try text(there.seal($0)) }, "fromPhone": words.map { try text(here.seal($0)) }, "words": words.map(text),
        ]
    }

    static func talk() throws -> [String: Any] {
        let look = ScreenTalk.Look(display: 7, rect: CGRect(x: 1.5, y: 2, width: 300, height: 400.25), width: 640, height: 852)
        let id = UUID(uuidString: "0D3C4C3C-4F0B-4C8E-9A43-0C6C6E3D1B11")!
        let said: [(String, ScreenTalk.FromPhone)] = [
            ("look", .look(look)), ("drew", .drew(4_000_000_000)), ("whole", .whole), ("point", .point(display: 0, at: CGPoint(x: 10.5, y: 20))),
            ("button", .button(.right, isDown: true)), ("scroll", .scroll(CGSize(width: -3, height: 12))), ("type", .type("a\"/ü\n")), ("key", .key("cmd+shift+s")),
            ("agents", .agents), ("answer", .answer(question: id, with: .once)), ("always", .answer(question: id, with: .always)), ("no", .answer(question: id, with: .no)),
            ("stopAgents", .stopAgents), ("takeOver", .takeOver), ("handBack", .handBack),
        ]
        let displays = ScreenTalk.choices([.init(id: 5, name: "One", size: CGSize(width: 2560, height: 1440), scale: 2, origin: .zero, takesInput: true),
                                           .init(id: 6, name: "Two", size: CGSize(width: 1920, height: 1080), scale: 1, origin: CGPoint(x: 2560, y: 0), takesInput: true)])
        var telling = displays[1]
        telling.tellsAgents = true
        let window = ScreenTalk.Display(id: ScreenTalk.agentWindow, name: "Notes", size: CGSize(width: 800, height: 600), scale: 2, origin: CGPoint(x: 10, y: 20), takesInput: false)
        let heard: [(String, ScreenTalk.FromMac)] = [
            ("asking", .asking), ("displays", .displays(displays)), ("old", .displays([.init(id: 1, name: "Old", size: CGSize(width: 10, height: 20), scale: 1)])),
            ("pointer", .pointer(display: 5, at: CGPoint(x: 1.25, y: 9))), ("ended", .ended("Your Mac said no.")),
            ("telling", .displays([telling])), ("quiet", .agents(.init())),
            ("agents", .agents(.init(work: .init(agent: "ivy", app: "Notes"), question: .init(id: id, agent: "bob", app: "Mail", isSensitive: true), isHeld: true, window: window))),
        ]
        let picture = ScreenTalk.Picture(number: 9, display: 5, rect: CGRect(x: 1.5, y: 2.25, width: 30, height: 40), parameters: [Data([1, 2]), Data([3])], data: Data([9, 8, 7]))
        let kept: [(CGPoint, UInt32)] = [(CGPoint(x: 5000, y: 1300), 0), (CGPoint(x: -4, y: 2000), 0), (CGPoint(x: 2600, y: 1090), 0), (CGPoint(x: 9999, y: 9999), 6), (CGPoint(x: 5, y: 6), 5), (CGPoint(x: 5, y: 6), 77)]
        return try [
            "said": Dictionary(uniqueKeysWithValues: said.map { ($0.0, try json($0.1)) }),
            "heard": Dictionary(uniqueKeysWithValues: heard.map { ($0.0, text(try ScreenTalk.bytes(.said($0.1)))) }),
            "picture": text(ScreenTalk.bytes(.picture(picture))),
            "kept": kept.map { ["from": point($0.0), "display": Int($0.1), "to": point(ScreenTalk.kept($0.0, on: $0.1, of: displays))] as [String: Any] },
        ]
    }

    /// One after another on the same window.
    static func window() -> [[String: Any]] {
        var w = ScreenWindow(display: CGSize(width: 4480, height: 1440), view: CGSize(width: 390, height: 700)), out: [[String: Any]] = []
        func add(_ what: String, _ with: [Double]) {
            let l = w.look(3, pixels: 3)
            out.append(["do": what, "with": with, "zoom": Double(w.zoom), "center": point(w.center), "look": box(l.rect), "size": [l.width, l.height]])
        }
        add("start", [])
        w.pinch(to: 2.5, around: CGPoint(x: 100, y: 600)); add("pinch", [2.5, 100, 600])
        w.drag(by: CGSize(width: -333.5, height: 41)); add("drag", [-333.5, 41])
        w.jump(to: w.following(CGPoint(x: 3000, y: 200))); add("follow", [3000, 200])
        w.glide(to: w.holding(CGPoint(x: 100, y: 1430)), seconds: 1 / 60); add("glide", [100, 1430, 1 / 60])
        w.pinch(to: 99, around: .zero); add("pinch", [99, 0, 0])
        w.pinch(to: 0, around: CGPoint(x: 10, y: 10)); add("pinch", [0, 10, 10])
        w.drag(by: CGSize(width: 50, height: 50)); add("drag", [50, 50])
        w.show(CGRect(x: 2700, y: 100, width: 800, height: 600)); add("show", [2700, 100, 800, 600])
        w.show(CGRect(x: -50, y: 1400, width: 10, height: 10)); add("show", [-50, 1400, 10, 10])
        w.show(CGRect(x: 0, y: 0, width: 9000, height: 9000)); add("show", [0, 0, 9000, 9000])
        return out
    }

    static func approval() throws -> [String: Any] {
        let mac = P256.Signing.PrivateKey(), phone = P256.KeyAgreement.PrivateKey(), half = P256.KeyAgreement.PrivateKey(), answer = P256.KeyAgreement.PrivateKey()
        let secret = Data((0 ..< 32).map { UInt8(255 - $0) })
        let link = PhoneApproval.Link(mac: mac.publicKey.x963Representation, secret: secret, name: "Zoë & Bob's Mac+")
        let hello = PhoneApproval.Hello(link: link, phone: "phone-1", name: "Tür 7", key: phone.publicKey.x963Representation)
        let q = PhoneApproval.Question(id: "q1", phone: "phone-1", agent: "ivy", site: "github.com/login", around: "example.com",
                                       choices: [.init(id: "a", title: "GitHub", username: "you@example.com"), .init(id: "b", title: "Work", username: "")],
                                       until: 1_900_000_000, half: half.publicKey.x963Representation, answerTo: answer.publicKey.x963Representation)
        let signed = try PhoneApproval.Signed(q, by: mac)
        let shared = try phone.sharedSecretFromKeyAgreement(with: half.publicKey), key = PhoneApproval.wrapping(shared, phone: "phone-1")
        let names = ["  My\u{202E} phone\n ", "\u{0}", String(repeating: "x", count: 50), "a\tb"]
        return try [
            "link": link.url, "secret": text(secret), "mac": text(link.mac), "linkName": link.name,
            "phoneKey": text(phone.rawRepresentation), "hello": json(hello), "lasting": text(PhoneApproval.lasting(secret)), "no": text(PhoneApproval.no("q1", PhoneApproval.lasting(secret))),
            "asked": json(PhoneApproval.Asked(connected: true, questions: [signed], seen: "s1")), "wrapping": text(key),
            "answerKey": text(answer.rawRepresentation), "sealed": json(PhoneApproval.seal(.init(choice: "b", key: key), to: q, question: signed.question)),
            "names": names.map { [$0, PhoneApproval.shownName($0, "none")] },
        ]
    }
}
