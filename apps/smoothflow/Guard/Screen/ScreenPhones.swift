import CryptoKit
import Foundation

/// The phones that may see this Mac's screen, and who this Mac is to them. In the Keychain,
/// for this app only: a list in a file is one an agent could add to.
struct ScreenPhones {
    struct Phone: Codable, Equatable, Identifiable {
        var id: String
        var name: String
        var key: Data
        var since: Date
    }

    let drawer: any VaultDrawer

    var all: [Phone] { drawer.read("screen/phones").flatMap { try? JSONDecoder().decode([Phone].self, from: $0) } ?? [] }

    /// The same phone with another key is a stranger.
    func knows(_ r: ScreenLink.Reveal) -> Bool { all.contains { $0.id == r.phone && $0.key == r.key } }

    func add(_ r: ScreenLink.Reveal, now: Date) throws {
        let p = Phone(id: r.phone, name: PhoneApproval.shownName(r.name, "Phone"), key: r.key, since: now)
        try drawer.write("screen/phones", JSONEncoder().encode(all.filter { $0.id != p.id } + [p]))
    }

    func remove(_ id: String) throws { try drawer.write("screen/phones", JSONEncoder().encode(all.filter { $0.id != id })) }

    func identity() throws -> P256.Signing.PrivateKey {
        if let d = drawer.read("screen/identity") { return try P256.Signing.PrivateKey(rawRepresentation: d) }
        let k = P256.Signing.PrivateKey()
        try drawer.write("screen/identity", k.rawRepresentation)
        return k
    }
}
