import CryptoKit
import Foundation

/// The vault's folder, as `crates/smooth-vault/src/store.rs` writes it: `vault.toml` and
/// one encrypted file per item. Everything here needs the vault key, but none is kept.
struct VaultFiles {
    struct Meta: Equatable {
        var id: String
        var algorithm: String
        var salt: Data
        var wrappedKey: Data
        var check: Data
    }

    static let recovery = "hkdf-sha256"
    private static let checkText = Data("smooth-vault".utf8)
    let folder: URL

    private var metaFile: URL { folder.appendingPathComponent("vault.toml") }
    private var items: URL { folder.appendingPathComponent("items") }
    var exists: Bool { FileManager.default.fileExists(atPath: metaFile.path) }

    // MARK: the vault

    /// A new vault, its key, and the code that opens it when Touch ID can't.
    func create() throws -> (meta: Meta, key: SymmetricKey, code: String) {
        let has = (try? FileManager.default.contentsOfDirectory(atPath: items.path)) ?? []
        guard !exists, has.isEmpty else { throw VaultError("there is a vault already") }
        let id = UUID().uuidString.lowercased(), key = SymmetricKey(size: .bits256), code = VaultCrypto.newRecoveryCode(), salt = VaultCrypto.random(16)
        let raw = key.withUnsafeBytes { Data($0) }
        let meta = try Meta(id: id, algorithm: Self.recovery, salt: salt,
                            wrappedKey: VaultCrypto.seal(raw, key: VaultCrypto.key(recoveryCode: code, salt: salt), aad: "smooth-vault/v1/\(id)/key"),
                            check: VaultCrypto.seal(Self.checkText, key: key, aad: "smooth-vault/v1/\(id)/check"))
        try FileManager.default.createDirectory(at: items, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let text = """
        format = 1
        vault_id = "\(id)"
        wrapped_key = "\(meta.wrappedKey.base64EncodedString())"
        check = "\(meta.check.base64EncodedString())"

        [kdf]
        algorithm = "\(Self.recovery)"
        salt = "\(salt.base64EncodedString())"

        """
        try write(Data(text.utf8), to: metaFile)
        return (meta, key, code)
    }

    func meta() throws -> Meta {
        guard let text = try? String(contentsOf: metaFile, encoding: .utf8) else { throw VaultError("there is no vault yet") }
        // The two programs that write it use only `name = "text"` and `name = number`.
        var section = "", values: [String: String] = [:]
        for line in text.split(whereSeparator: \.isNewline).map({ $0.trimmingCharacters(in: .whitespaces) }) where !line.isEmpty && !line.hasPrefix("#") {
            if line.hasPrefix("["), line.hasSuffix("]") { section = line.dropFirst().dropLast() + "."; continue }
            guard let eq = line.firstIndex(of: "=") else { throw VaultError("vault.toml can't be read") }
            let value = line[line.index(after: eq)...].trimmingCharacters(in: .whitespaces)
            values[section + line[..<eq].trimmingCharacters(in: .whitespaces)] = value.trimmingCharacters(in: CharacterSet(charactersIn: "\"'"))
        }
        func bytes(_ k: String) throws -> Data {
            guard let v = values[k], let d = Data(base64Encoded: v) else { throw VaultError("vault.toml can't be read (\(k))") }
            return d
        }
        guard values["format"] == "1", let id = values["vault_id"], UUID(uuidString: id) != nil, let algorithm = values["kdf.algorithm"] else {
            throw VaultError("this vault was made by a newer Smooth: update SmoothFlow")
        }
        return try Meta(id: id, algorithm: algorithm, salt: bytes("kdf.salt"), wrappedKey: bytes("wrapped_key"), check: bytes("check"))
    }

    func key(recoveryCode: String) throws -> SymmetricKey {
        let m = try meta()
        guard m.algorithm == Self.recovery else { throw VaultError("this vault was made with th vault and opens with its passphrase. SmoothFlow can't open that kind yet.") }
        guard let raw = try? VaultCrypto.open(m.wrappedKey, key: VaultCrypto.key(recoveryCode: recoveryCode, salt: m.salt), aad: "smooth-vault/v1/\(m.id)/key"), raw.count == 32 else {
            throw VaultError("that is not this vault's recovery code")
        }
        let key = SymmetricKey(data: raw)
        try verify(key, m)
        return key
    }

    /// The folder could have been swapped for another vault.
    func verify(_ key: SymmetricKey, _ m: Meta) throws {
        guard try VaultCrypto.open(m.check, key: key, aad: "smooth-vault/v1/\(m.id)/check") == Self.checkText else { throw VaultError("this key is another vault's") }
    }

    // MARK: logins

    private func aad(_ vault: String, _ item: String) -> String { "smooth-vault/v1/\(vault)/item/\(item)" }

    func login(_ id: String, key: SymmetricKey) throws -> VaultLogin? {
        guard let u = UUID(uuidString: id), u.uuidString.lowercased() == id else { throw VaultError("no such login") }
        let plain = try VaultCrypto.open(Data(contentsOf: items.appendingPathComponent("\(id).enc")), key: key, aad: aad(meta().id, id))
        struct Kind: Decodable { var kind: String }
        guard try JSONDecoder().decode(Kind.self, from: plain).kind == "login" else { return nil }
        let login = try JSONDecoder().decode(VaultLogin.self, from: plain)
        guard login.id == id else { throw VaultError("a vault file is damaged, or not from this vault") }
        return login
    }

    /// One that can't be read doesn't hide the others.
    func logins(key: SymmetricKey) -> [VaultLogin] {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: items.path)) ?? []
        return names.filter { $0.hasSuffix(".enc") && !$0.hasPrefix(".") }
            .compactMap { name in (try? login(String(name.dropLast(4)), key: key)) ?? nil }
            .sorted { ($0.title.lowercased(), $0.id) < ($1.title.lowercased(), $1.id) }
    }

    func save(_ login: VaultLogin, key: SymmetricKey, now: Date = Date()) throws {
        var l = login
        l.title = l.title.trimmingCharacters(in: .whitespacesAndNewlines)
        l.origins = try Array(Set(l.origins.map(VaultOrigin.parse))).sorted()
        guard !l.title.isEmpty else { throw VaultError("give it a name") }
        guard !l.origins.isEmpty else { throw VaultError("give the site it is for") }
        guard !l.password.isEmpty else { throw VaultError("the password is missing") }
        l.updatedAt = max(UInt64(now.timeIntervalSince1970), l.updatedAt + 1)
        try write(VaultCrypto.seal(JSONEncoder().encode(l), key: key, aad: aad(meta().id, l.id)), to: items.appendingPathComponent("\(l.id).enc"))
    }

    func remove(_ id: String) throws {
        guard let u = UUID(uuidString: id), u.uuidString.lowercased() == id else { throw VaultError("no such login") }
        try FileManager.default.removeItem(at: items.appendingPathComponent("\(id).enc"))
    }

    /// Only this user's from its first byte, and whole or not at all.
    private func write(_ data: Data, to file: URL) throws {
        let part = file.deletingLastPathComponent().appendingPathComponent(".\(UUID().uuidString).part")
        guard FileManager.default.createFile(atPath: part.path, contents: data, attributes: [.posixPermissions: 0o600]) else { throw VaultError("the vault's folder can't be written") }
        guard rename(part.path, file.path) == 0 else {
            try? FileManager.default.removeItem(at: part)
            throw VaultError("the vault's folder can't be written")
        }
    }
}
