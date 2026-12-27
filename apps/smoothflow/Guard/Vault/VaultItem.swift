import CryptoKit
import Foundation

/// A login as the vault's files hold it (`crates/smooth-vault/src/item.rs`). Cards and
/// addresses that `th vault` stored are left alone: agents can't use them yet.
struct VaultLogin: Codable, Equatable, Identifiable {
    var id: String
    var title: String
    var origins: [String]
    var updatedAt: UInt64
    var kind = "login"
    var username: String
    var password: String
    var totp: VaultTotp?

    enum CodingKeys: String, CodingKey {
        case id, title, origins, updatedAt = "updated_at", kind, username, password, totp
    }

    static func new(now: Date = Date()) -> VaultLogin {
        VaultLogin(id: UUID().uuidString.lowercased(), title: "", origins: [], updatedAt: UInt64(now.timeIntervalSince1970), username: "", password: "", totp: nil)
    }

    var summary: VaultSummary { VaultSummary(id: id, title: title, username: username, origins: origins, hasCode: totp != nil) }
}

/// What may be shown without the fingerprint, and what an agent may hear for a site it asks about.
struct VaultSummary: Codable, Equatable, Identifiable {
    var id: String
    var title: String
    var username: String
    var origins: [String]
    var hasCode: Bool
}

/// A web origin, compared as text with the one the browser reports. Stricter than a browser:
/// what it would have to rewrite (other alphabets, odd ways to write an address) is refused,
/// so that the two can't disagree about which site a name means.
enum VaultOrigin {
    static func parse(_ input: String) throws -> String {
        let s = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { throw VaultError("the site is missing") }
        let full = s.contains("://") ? s : "https://" + s
        guard let m = full.wholeMatch(of: #/(?i)(https?)://(\[::1\]|[a-z0-9.\-]+)(?::([0-9]{1,5}))?(?:[/?\#].*)?/#) else {
            throw VaultError("\(s) is not a site's address: copy it from the browser")
        }
        let scheme = m.1.lowercased(), host = m.2.lowercased()
        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        let isNumeric = labels.last.map { $0.allSatisfy(\.isNumber) || $0.hasPrefix("0x") } ?? false
        if isNumeric {
            guard labels.count == 4, labels.allSatisfy({ l in UInt8(l).map { String($0) == l } ?? false }) else { throw VaultError("\(s) is not a site's address") }
        } else if host != "[::1]", labels.contains(where: { $0.isEmpty || $0.hasPrefix("-") || $0.hasSuffix("-") }) {
            throw VaultError("\(s) is not a site's address")
        }
        let isLocal = host == "[::1]" || host == "localhost" || host.hasSuffix(".localhost") || (isNumeric && host.hasPrefix("127."))
        guard scheme == "https" || isLocal else { throw VaultError("only https sites: \(s) would send the password in the open") }
        var out = "\(scheme)://\(host)"
        if let p = m.3 {
            guard let port = UInt16(p), port > 0 else { throw VaultError("\(s) has no such port") }
            if port != (scheme == "https" ? 443 : 80) { out += ":\(port)" }
        }
        return out
    }

    /// Without the scheme, to show.
    static func shown(_ origin: String) -> String { origin.hasPrefix("https://") ? String(origin.dropFirst(8)) : origin }
}

/// Codes that change every 30 seconds (RFC 6238).
struct VaultTotp: Codable, Equatable {
    var seed: String
    var algorithm: String = "sha1"
    var digits: Int = 6
    var period: Int = 30

    /// The site's setup key, or the `otpauth://` address behind its QR code.
    static func parse(_ input: String) throws -> VaultTotp {
        let s = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard s.lowercased().hasPrefix("otpauth://") else { return try VaultTotp(seed: s).checked() }
        guard let u = URLComponents(string: s), u.host?.lowercased() == "totp" else { throw VaultError("only time-based codes work") }
        var t = VaultTotp(seed: "")
        for q in u.queryItems ?? [] {
            let v = q.value ?? ""
            switch q.name.lowercased() {
            case "secret": t.seed = v
            case "algorithm": t.algorithm = v.lowercased()
            case "digits": t.digits = Int(v) ?? 0
            case "period": t.period = Int(v) ?? 0
            default: break
            }
        }
        return try t.checked()
    }

    private func checked() throws -> VaultTotp {
        var t = self
        t.seed = seed.uppercased().filter { !$0.isWhitespace && $0 != "-" && $0 != "=" }
        guard let key = Self.base32(t.seed), !key.isEmpty else { throw VaultError("that is not a setup key for codes") }
        guard ["sha1", "sha256", "sha512"].contains(algorithm), 6 ... 8 ~= digits, 1 ... 300 ~= period else { throw VaultError("that kind of code isn't supported") }
        return t
    }

    func code(at date: Date) -> String {
        let key = SymmetricKey(data: Self.base32(seed) ?? Data())
        let count = withUnsafeBytes(of: (UInt64(max(0, date.timeIntervalSince1970)) / UInt64(max(1, period))).bigEndian) { Data($0) }
        let mac: [UInt8] = switch algorithm {
        case "sha256": Array(HMAC<SHA256>.authenticationCode(for: count, using: key))
        case "sha512": Array(HMAC<SHA512>.authenticationCode(for: count, using: key))
        default: Array(HMAC<Insecure.SHA1>.authenticationCode(for: count, using: key))
        }
        let at = Int(mac[mac.count - 1] & 15)
        let n = mac.withUnsafeBytes { UInt32(bigEndian: $0.loadUnaligned(fromByteOffset: at, as: UInt32.self)) } & 0x7FFF_FFFF
        let size = min(8, max(6, digits))
        let s = String(n % UInt32(pow(10, Double(size))))
        return String(repeating: "0", count: size - s.count) + s
    }

    func secondsLeft(at date: Date) -> Double { Double(period) - date.timeIntervalSince1970.truncatingRemainder(dividingBy: Double(period)) }

    /// Unpadded; leftover bits must be zero, as the Rust side requires.
    static func base32(_ s: String) -> Data? {
        var out = Data(), bits: UInt32 = 0, count = 0
        guard ![1, 3, 6].contains(s.utf8.count % 8) else { return nil }
        for c in s.utf8 {
            let v: UInt8
            switch c {
            case 65 ... 90: v = c - 65
            case 50 ... 55: v = c - 50 + 26
            default: return nil
            }
            bits = bits << 5 | UInt32(v)
            count += 5
            if count >= 8 { count -= 8; out.append(UInt8(bits >> UInt32(count) & 0xFF)); bits &= (1 << UInt32(count)) - 1 }
        }
        return bits == 0 ? out : nil
    }
}
