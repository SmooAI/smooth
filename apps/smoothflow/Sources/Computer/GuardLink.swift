import AppKit
import SwiftUI

/// SmoothFlow Guard, seen from SmoothFlow: keeps it open, shows its permissions, and asks
/// it to ask macOS. The Guard itself says why it is a separate app (`Guard/main.swift`).
@MainActor
final class GuardLink: ObservableObject {
    struct Status: Equatable {
        var canUseApps = false
        var canSeeScreen = false
        /// Allowed by now, but the running Guard can't use it yet.
        var canSeeAfterRestart = false
        var always: [String] = []

        init() {}
        init(_ answer: [String: Any]) {
            canUseApps = answer["access"] as? Bool ?? false
            canSeeScreen = answer["screen"] as? Bool ?? false
            canSeeAfterRestart = answer["screenAfterRestart"] as? Bool ?? false
            always = answer["always"] as? [String] ?? []
        }
    }

    /// A phone that sees and controls this Mac with only a face.
    struct Phone: Identifiable, Equatable {
        var id: String
        var name: String
        var since: Date

        init?(_ a: [String: Any]) {
            guard let id = a["id"] as? String, let name = a["name"] as? String, let since = a["since"] as? Double else { return nil }
            (self.id, self.name, self.since) = (id, name, Date(timeIntervalSince1970: since))
        }
    }

    @Published private(set) var phones: [Phone] = []

    /// nil: it doesn't answer.
    @Published private(set) var status: Status?
    private var minding: Timer?
    /// macOS tells an app that it may see the screen only when the app starts.
    private var isWaitingForScreen = false
    /// Once is enough: a restart also locks the vault.
    private var hasRestartedForScreen = false

    /// The one that ships in SmoothFlow. It never runs from there: for the screen, macOS
    /// looks at the outermost app, so the Guard's own permission would not count.
    nonisolated static var shipped: URL { Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/SmoothFlow Guard.app") }
    nonisolated static let id = Bundle(url: shipped)?.bundleIdentifier ?? "ai.smoo.smoothflow.guard"
    /// The one that runs. Test builds have another id, and so another place.
    nonisolated static var bundle: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent(id, isDirectory: true).appendingPathComponent(shipped.lastPathComponent, isDirectory: true)
    }

    /// Brings `to` up to date with `from`. Only while no Guard runs from it.
    nonisolated static func install(_ from: URL, to: URL) throws {
        let files = FileManager.default
        guard !files.contentsEqual(atPath: from.path, andPath: to.path) else { return }
        let dir = to.deletingLastPathComponent(), fresh = dir.appendingPathComponent("new-\(UUID().uuidString).app")
        try files.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? files.removeItem(at: fresh) }
        try files.copyItem(at: from, to: fresh)
        // The person already let SmoothFlow in, and this is a part of it.
        for f in [fresh] + (files.enumerator(at: fresh, includingPropertiesForKeys: nil)?.compactMap { $0 as? URL } ?? []) {
            removexattr(f.path, "com.apple.quarantine", XATTR_NOFOLLOW)
        }
        if files.fileExists(atPath: to.path) { try files.removeItem(at: to) }
        try files.moveItem(at: fresh, to: to)
    }

    func start() {
        open()
        // It may crash, or the person may quit it.
        minding = Timer.scheduledTimer(withTimeInterval: 10, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.open() }
        }
    }

    func end() {
        minding?.invalidate()
        minding = nil
        running?.terminate()
    }

    /// Any copy of it: two would fight over one socket.
    private var running: NSRunningApplication? {
        NSWorkspace.shared.runningApplications.first { $0.bundleIdentifier == Self.id && !$0.isTerminated }
    }

    private func open() {
        guard running == nil, FileManager.default.fileExists(atPath: Self.shipped.path) else { return }
        do { try Self.install(Self.shipped, to: Self.bundle) } catch { return NSLog("SmoothFlow Guard couldn't be put in place: \(error)") }
        // Through macOS, not as a child: a child would use SmoothFlow's permissions, not its own.
        let c = NSWorkspace.OpenConfiguration()
        c.activates = false
        c.addsToRecentItems = false
        NSWorkspace.shared.openApplication(at: Self.bundle, configuration: c) { _, error in
            if let error { NSLog("SmoothFlow Guard didn't open: \(error)") }
        }
    }

    private var isRestarting = false

    func refresh() async {
        guard !isRestarting else { return }
        status = await ask("status").map(Status.init)
        guard !isRestarting else { return }
        if status?.canSeeScreen == true { isWaitingForScreen = false }
        if let s = status, !s.canSeeScreen, isWaitingForScreen || (s.canSeeAfterRestart && !hasRestartedForScreen) {
            hasRestartedForScreen = hasRestartedForScreen || s.canSeeAfterRestart
            isWaitingForScreen = false
            isRestarting = true
            defer { isRestarting = false }
            running?.terminate()
            try? await Task.sleep(for: .seconds(1))
            open()
            try? await Task.sleep(for: .seconds(2))
            status = await ask("status").map(Status.init)
        }
    }

    /// Puts the Guard in macOS's list, so that there is a switch to turn on.
    func permit(screen: Bool) async {
        _ = await ask("permit", ["what": screen ? "screen" : "apps"])
        if screen { isWaitingForScreen = true }
    }

    func forget(_ bundleId: String) async {
        _ = await ask("forget", ["app": bundleId])
        await refresh()
    }

    func refreshPhones() async {
        phones = (await ask("phones")?["phones"] as? [[String: Any]] ?? []).compactMap(Phone.init)
    }

    func forgetPhone(_ id: String) async {
        _ = await ask("phones.forget", ["phone": id])
        await refreshPhones()
    }

    /// The vault's window is the Guard's: nothing of it passes through here.
    func openVault() async {
        NSApp.yieldActivation(toApplicationWithBundleIdentifier: Self.id)
        _ = await ask("vault.open")
    }

    private func ask(_ method: String, _ params: [String: Any] = [:]) async -> [String: Any]? {
        guard let line = try? JSONSerialization.data(withJSONObject: ["method": method, "agent": "SmoothFlow", "params": params]) else { return nil }
        return await withCheckedContinuation { done in
            DispatchQueue.global().async { done.resume(returning: Self.exchange(line, at: Self.socketPath)) }
        }
    }

    nonisolated static var socketPath: String { FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".smooth/computer/app.sock").path }

    /// One request, one answer. nil when nobody answers.
    nonisolated static func exchange(_ line: Data, at path: String) -> [String: Any]? {
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8CString)
        guard bytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else { return nil }
        withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: bytes.map { UInt8(bitPattern: $0) }) }
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var on: Int32 = 1, patience = timeval(tv_sec: 3, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &patience, socklen_t(MemoryLayout<timeval>.size))
        let size = socklen_t(MemoryLayout<sockaddr_un>.size)
        guard withUnsafePointer(to: &addr, { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, size) } }) == 0 else { return nil }
        let out = line + [0x0A]
        guard out.withUnsafeBytes({ write(fd, $0.baseAddress, $0.count) }) == out.count else { return nil }
        var got = Data(), chunk = [UInt8](repeating: 0, count: 4096)
        while !got.contains(0x0A), got.count < 1 << 16 {
            let n = read(fd, &chunk, chunk.count)
            guard n > 0 else { return nil }
            got.append(contentsOf: chunk[0 ..< n])
        }
        return (try? JSONSerialization.jsonObject(with: got) as? [String: Any])?["result"] as? [String: Any]
    }
}

/// Settings ▸ Phones: who sees and controls this Mac without being asked about again.
struct ScreenPhonesList: View {
    @ObservedObject var link: GuardLink

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.md, style: .continuous)
        VStack(alignment: .leading, spacing: Theme.Space.sm) {
            Text("Phones that may see and control this Mac").font(Theme.TextStyle.callout.weight(.medium)).foregroundStyle(Color(Theme.ink))
            if link.phones.isEmpty {
                Text("None yet. Tap the display button at the top of SmoothFlow on your phone, then allow it here once.")
                    .font(Theme.TextStyle.caption)
                    .foregroundStyle(Color(Theme.muted))
                    .fixedSize(horizontal: false, vertical: true)
            }
            ForEach(link.phones) { p in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(p.name).font(Theme.TextStyle.body).foregroundStyle(Color(Theme.ink))
                        Text("Allowed \(p.since.formatted(date: .abbreviated, time: .shortened))").font(Theme.TextStyle.caption).foregroundStyle(Color(Theme.muted))
                    }
                    Spacer()
                    Button("Forget") { Task { await link.forgetPhone(p.id) } }
                        .buttonStyle(PresenceSecondaryButtonStyle())
                        .controlSize(.small)
                        .help("Your Mac asks again the next time this phone connects.")
                }
            }
        }
        .padding(Theme.Space.md)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(Theme.surface), in: shape)
        .overlay(shape.strokeBorder(Color(Theme.border), lineWidth: 1))
        .task { await link.refreshPhones() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in Task { await link.refreshPhones() } }
    }
}

/// Settings ▸ Permissions: the apps every agent may use until SmoothFlow quits.
struct ComputerAllowedList: View {
    @ObservedObject var link: GuardLink

    var body: some View {
        if let always = link.status?.always, !always.isEmpty {
            VStack(alignment: .leading, spacing: Theme.Space.sm) {
                Text("APPS AGENTS MAY USE UNTIL SMOOTHFLOW QUITS")
                    .font(Theme.TextStyle.sectionHeader)
                    .tracking(0.7)
                    .foregroundStyle(Color(Theme.faint))
                ForEach(always, id: \.self) { id in
                    HStack {
                        Text(Self.name(id)).font(Theme.TextStyle.body).foregroundStyle(Color(Theme.ink))
                        Spacer()
                        Button("Ask again") { Task { await link.forget(id) } }.buttonStyle(PresenceSecondaryButtonStyle()).controlSize(.small)
                    }
                }
            }
        }
    }

    static func name(_ bundleId: String) -> String {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleId)?.deletingPathExtension().lastPathComponent ?? bundleId
    }
}
