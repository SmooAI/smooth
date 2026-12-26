import Foundation
import Network
import Observation
import UIKit

/// Finds Macs that have Settings ▸ Phones open, and asks one to pair (SMOODEV-4312;
/// the Mac's side is `flow_nearby.rs`).
///
/// Two ways to hear a Mac: Bonjour on the local network, and a packet the Mac sends
/// to its owner's phones over Tailscale, which has no broadcast and tells an app
/// nothing about the machines on it.
@MainActor
@Observable
final class MacFinder {
    private(set) var state: NearbyMacsState = .idle

    @ObservationIgnored private let deviceId: () -> String
    /// The Mac said yes: here is its pairing link.
    @ObservationIgnored private let onLink: (PairingLink) -> Void
    @ObservationIgnored private var browser: NWBrowser?
    @ObservationIgnored private var listener: NWListener?
    @ObservationIgnored private var asking: Task<Void, Never>?
    @ObservationIgnored private var macs: [String: URL] = [:]

    init(deviceId: @escaping () -> String, onLink: @escaping (PairingLink) -> Void) {
        self.deviceId = deviceId
        self.onLink = onLink
    }

    func start() {
        stop()
        state = .searching([])
        let browser = NWBrowser(for: .bonjourWithTXTRecord(type: "_smoothflow._tcp", domain: nil), using: .tcp)
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            let found = results.compactMap { result -> URL? in
                guard case let .bonjour(record) = result.metadata else { return nil }
                return record["u"].flatMap(URL.init(string:))
            }
            MainActor.assumeIsolated { found.forEach { self?.heard($0) } }
        }
        browser.start(queue: .main)
        self.browser = browser

        // Fails when another copy of the app holds the port; Bonjour is still there then.
        let listener = try? NWListener(using: .udp, on: Self.port)
        listener?.newConnectionHandler = { [weak self] connection in
            connection.start(queue: .main)
            connection.receiveMessage { data, _, _, _ in
                connection.cancel()
                guard let data, let url = Self.address(in: data) else { return }
                MainActor.assumeIsolated { self?.heard(url) }
            }
        }
        listener?.start(queue: .main)
        self.listener = listener
    }

    func stop() {
        browser?.cancel()
        listener?.cancel()
        asking?.cancel()
        (browser, listener, asking) = (nil, nil, nil)
        macs = [:]
        state = .idle
    }

    /// Ask that Mac. It shows the number we get back, and the person clicks there.
    func ask(_ mac: NearbyMac) {
        guard let url = macs[mac.id] else { return }
        asking?.cancel()
        // The same for the whole question, so the Mac knows us when we come back.
        let ticket = UUID().uuidString
        asking = Task {
            // The person may switch apps to reach the Mac's screen. iOS gives us about half a minute then.
            let time = UIApplication.shared.beginBackgroundTask()
            defer { UIApplication.shared.endBackgroundTask(time) }
            do {
                let link = try await askUntilAnswered(url, ticket) { self.state = .confirming(mac: mac, code: $0) }
                guard !Task.isCancelled else { return }
                stop()
                onLink(link)
            } catch {
                guard !Task.isCancelled else { return }
                state = .failed((error as? Refusal)?.message ?? "\(mac.name) didn't answer. Is Tailscale on, there and on this phone?")
            }
        }
    }

    private func heard(_ url: URL) {
        guard let name = Self.name(of: url), macs[name] != url else { return }
        macs[name] = url
        if case .searching = state {
            state = .searching(macs.keys.sorted().map { NearbyMac(id: $0, name: $0) })
        }
    }

    struct Refusal: Error { var message: String }

    /// Once the Mac has shown the number, a lost connection only means this app was
    /// paused: ask again with the same ticket.
    private func askUntilAnswered(_ url: URL, _ ticket: String, number show: @escaping (String) -> Void) async throws -> PairingLink {
        let giveUp = ContinuousClock.now + Self.patience
        var shown = false
        while true {
            do {
                return try await knock(url, ticket) { shown = true; show($0) }
            } catch let error where Self.isWorthAskingAgain(error, shown: shown) && !Task.isCancelled && ContinuousClock.now < giveUp {
                try await Task.sleep(for: .seconds(1))
            }
        }
    }

    /// The Mac's own limit (`KNOCK_TTL`).
    nonisolated private static let patience: Duration = .seconds(300)

    nonisolated static func isWorthAskingAgain(_ error: Error, shown: Bool) -> Bool {
        shown && !(error is Refusal) && !(error is CancellationError) && !(error is DecodingError)
    }

    private func knock(_ url: URL, _ ticket: String, number show: @escaping (String) -> Void) async throws -> PairingLink {
        guard let host = url.host(), await Self.isOnTailnet(host) else {
            throw Refusal(message: "Turn on Tailscale on this phone, then try again.")
        }
        guard let socket = TailnetMac(device: "", address: url).socket,
              let dial = MacSocket.phoneURL(socket, device: deviceId())
        else { throw URLError(.badURL) }
        let task = URLSession.shared.webSocketTask(with: dial)
        task.resume()
        defer { task.cancel(with: .normalClosure, reason: nil) }
        return try await withTaskCancellationHandler {
            let ask = ["channel": "flow", "type": "flow.knock", "label": UIDevice.current.name, "platform": "ios", "ticket": ticket]
            try await task.send(.string(String(decoding: JSONEncoder().encode(ask), as: UTF8.self)))
            while true {
                guard case let .string(text) = try await task.receive() else { continue }
                let answer = try JSONDecoder().decode(Answer.self, from: Data(text.utf8))
                if let url = answer.url { return try PairingLink.parse(url) }
                guard let number = answer.number else { throw Refusal(message: answer.message ?? "The Mac said no.") }
                show(number)
            }
        } onCancel: {
            task.cancel(with: .normalClosure, reason: nil)
        }
    }

    private struct Answer: Decodable {
        var number: String?
        var url: String?
        var message: String?
    }

    // MARK: what counts as a Mac

    nonisolated private static let port: NWEndpoint.Port = 8449

    /// The address in a Mac's packet.
    nonisolated static func address(in packet: Data) -> URL? {
        struct Hello: Decodable { var smoothflow: Int; var url: URL }
        return (try? JSONDecoder().decode(Hello.self, from: packet))?.url
    }

    /// `studio` from `https://studio.tail1234.ts.net:8447`; nil for anything else.
    nonisolated static func name(of url: URL) -> String? {
        guard url.scheme == "https", let host = url.host(), host.hasSuffix(".ts.net") else { return nil }
        return host.split(separator: ".").first.map(String.init)
    }

    /// A `.ts.net` name can also be a public site (Tailscale Funnel), and anyone on
    /// the same Wi-Fi can announce one. Only an address inside the tailnet will do.
    nonisolated static func isOnTailnet(_ host: String) async -> Bool {
        await Task.detached {
            var found: UnsafeMutablePointer<addrinfo>?
            guard getaddrinfo(host, nil, nil, &found) == 0 else { return false }
            defer { freeaddrinfo(found) }
            var all: [String] = []
            for info in sequence(first: found, next: { $0?.pointee.ai_next }) {
                guard let info else { break }
                var text = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                getnameinfo(info.pointee.ai_addr, info.pointee.ai_addrlen, &text, socklen_t(text.count), nil, 0, NI_NUMERICHOST)
                all.append(String(cString: text))
            }
            return !all.isEmpty && all.allSatisfy(isTailnetAddress)
        }.value
    }

    /// 100.64.0.0/10 or fd7a:115c:a1e0::/48.
    nonisolated static func isTailnetAddress(_ text: String) -> Bool {
        if let v4 = IPv4Address(text) {
            return v4.rawValue[0] == 100 && (64 ... 127).contains(v4.rawValue[1])
        }
        return IPv6Address(text)?.rawValue.prefix(6) == Data([0xFD, 0x7A, 0x11, 0x5C, 0xA1, 0xE0])
    }
}
