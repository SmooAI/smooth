import CryptoKit
import Foundation

/// The phones that may say yes. For each one the vault key is sealed to the key in that
/// phone's security chip, with a fresh other half after every use, so that what a phone
/// sent once opens nothing a second time.
struct VaultPhones {
    struct Phone: Codable, Equatable, Identifiable {
        var id: String
        var name: String
        var since: Date
        fileprivate(set) var key: Data
        fileprivate(set) var half: Data
        fileprivate(set) var sealed: Data
        fileprivate(set) var no: Data
    }

    let drawer: any VaultDrawer

    var all: [Phone] { drawer.read("phones").flatMap { try? JSONDecoder().decode([Phone].self, from: $0) } ?? [] }
    private func keep(_ p: [Phone]) throws { try drawer.write("phones", JSONEncoder().encode(p)) }
    subscript(id: String) -> Phone? { all.first { $0.id == id } }

    /// Who this Mac is to its phones. A phone keeps the public half from the code it scanned.
    func identity() throws -> P256.Signing.PrivateKey {
        if let d = drawer.read("phones/identity") { return try P256.Signing.PrivateKey(rawRepresentation: d) }
        let k = P256.Signing.PrivateKey()
        try drawer.write("phones/identity", k.rawRepresentation)
        return k
    }

    func add(_ h: PhoneApproval.Hello, secret: Data, vaultKey: SymmetricKey, vault: String, now: Date) throws {
        var p = Phone(id: h.phone, name: PhoneApproval.shownName(h.name, "Phone"), since: now, key: h.key, half: Data(), sealed: Data(), no: PhoneApproval.lasting(secret))
        try seal(vaultKey, for: &p, vault)
        try keep(all.filter { $0.id != p.id } + [p])
    }

    func remove(_ id: String) throws { try keep(all.filter { $0.id != id }) }

    /// The vault key, from what the phone's face gave. That then opens nothing any more.
    func open(_ id: String, with key: Data, vault: String) throws -> SymmetricKey {
        guard var p = self[id] else { throw VaultError("this phone isn't connected to the vault") }
        guard key.count == 32, let plain = try? AES.GCM.open(.init(combined: p.sealed), using: SymmetricKey(data: key), authenticating: Self.bound(p, vault)) else {
            throw VaultError("the question changed meanwhile: look at it again")
        }
        let vaultKey = SymmetricKey(data: plain)
        try seal(vaultKey, for: &p, vault)
        try keep(all.map { $0.id == id ? p : $0 })
        return vaultKey
    }

    private func seal(_ vaultKey: SymmetricKey, for p: inout Phone, _ vault: String) throws {
        let once = P256.KeyAgreement.PrivateKey()
        p.half = once.publicKey.x963Representation
        let key = try PhoneApproval.wrapping(once.sharedSecretFromKeyAgreement(with: .init(x963Representation: p.key)), phone: p.id)
        p.sealed = try AES.GCM.seal(vaultKey.withUnsafeBytes { Data($0) }, using: SymmetricKey(data: key), authenticating: Self.bound(p, vault)).combined!
    }

    private static func bound(_ p: Phone, _ vault: String) -> Data { Data("\(vault)\n\(p.id)".utf8) + p.key + p.half }
}
