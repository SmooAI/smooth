import Foundation
import Security

/// Where the pairings JSON lives: the Keychain in the app, memory in tests
/// (an unsigned test host — `CODE_SIGNING_ALLOWED=NO` — has no Keychain).
protocol PairingBacking: Sendable {
    func read() async -> String?
    func write(_ json: String) async
    func clear() async
}

/// One item in this phone's Keychain. It stays on this device, out of backups.
struct KeychainPairingBacking: PairingBacking {
    var service = "ai.smoo.smoothflow.pairings"

    private var item: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: "pairings"]
    }

    func read() async -> String? {
        var found: CFTypeRef?
        let ask = item.merging([kSecReturnData as String: true, kSecMatchLimit as String: kSecMatchLimitOne]) { $1 }
        guard SecItemCopyMatching(ask as CFDictionary, &found) == errSecSuccess, let data = found as? Data else { return nil }
        return String(decoding: data, as: UTF8.self)
    }

    func write(_ json: String) async {
        SecItemDelete(item as CFDictionary)
        let new: [String: Any] = [
            kSecValueData as String: Data(json.utf8),
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        SecItemAdd(item.merging(new) { $1 } as CFDictionary, nil)
    }

    func clear() async { SecItemDelete(item as CFDictionary) }
}

actor MemoryPairingBacking: PairingBacking {
    private var value: String?
    init() {}
    func read() -> String? { value }
    func write(_ json: String) { value = json }
    func clear() { value = nil }
}

/// The Macs this phone has paired with (SMOODEV-3141) — one `FlowPairing` per
/// daemon device, JSON in the Keychain. The pairing key is the secret that
/// opens every frame between the two, so it lives nowhere else.
actor PairingStore {
    private let backing: PairingBacking
    private var cache: [FlowPairing]?

    init(backing: PairingBacking = KeychainPairingBacking()) {
        self.backing = backing
    }

    func load() async -> [FlowPairing] {
        if let cache { return cache }
        let decoded = await backing.read().flatMap { Data($0.utf8) }.flatMap { try? JSONDecoder().decode([FlowPairing].self, from: $0) } ?? []
        cache = decoded
        return decoded
    }

    func pairing(for daemonDevice: String) async -> FlowPairing? {
        await load().first { $0.daemonDevice == daemonDevice }
    }

    /// Insert or replace (re-pairing the same Mac rotates its key).
    func upsert(_ pairing: FlowPairing) async {
        var all = await load().filter { $0.daemonDevice != pairing.daemonDevice }
        all.append(pairing)
        await persist(all)
    }

    func remove(_ daemonDevice: String) async {
        await persist(await load().filter { $0.daemonDevice != daemonDevice })
    }

    func removeAll() async { await persist([]) }

    private func persist(_ all: [FlowPairing]) async {
        cache = all
        if all.isEmpty {
            await backing.clear()
        } else if let data = try? JSONEncoder().encode(all) {
            await backing.write(String(decoding: data, as: UTF8.self))
        }
    }
}

/// `smoothflow://pair?…` from the Camera app / a pasted link.
enum PairingDeepLink {
    static func link(from url: URL) -> PairingLink? {
        guard PairingLink.looksLike(url.absoluteString) else { return nil }
        return try? PairingLink.parse(url.absoluteString)
    }
}
