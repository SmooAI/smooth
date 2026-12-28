import Darwin
import Foundation

/// Where `th computer` and the `computer_*` tools reach this app: one JSON object per
/// line over a Unix socket that only this user can open. An app does the work because
/// macOS gives the permission to an app, not to a command.
final class ComputerServer: @unchecked Sendable {
    typealias Params = [String: Any]
    /// Called off the main thread; may take as long as the person needs to answer.
    typealias Handler = @Sendable (_ method: String, _ agent: String, _ params: Params) throws -> Any

    let path: String
    private let handler: Handler
    /// Takes a connection as it is, instead of answering lines.
    private let taking: (@Sendable (Int32) -> Void)?
    private var listener: Int32 = -1
    private static let maxLine = 1 << 20

    init(path: String = ComputerServer.defaultPath, handler: @escaping Handler) {
        self.path = path
        self.handler = handler
        taking = nil
    }

    init(path: String, taking: @escaping @Sendable (Int32) -> Void) {
        self.path = path
        handler = { _, _, _ in throw ComputerError("not here") }
        self.taking = taking
    }

    static var defaultPath: String { FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".smooth/computer/app.sock").path }

    func start() throws {
        let dir = (path as NSString).deletingLastPathComponent
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: dir)
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8CString)
        guard bytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else { throw ComputerError("the socket's path is too long") }
        withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: bytes.map { UInt8(bitPattern: $0) }) }
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw ComputerError("no socket: \(String(cString: strerror(errno)))") }
        unlink(path)
        let size = socklen_t(MemoryLayout<sockaddr_un>.size)
        let bound = withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, size) } }
        guard bound == 0, chmod(path, 0o600) == 0, listen(fd, 16) == 0 else {
            close(fd)
            throw ComputerError("can't listen at \(path): \(String(cString: strerror(errno)))")
        }
        listener = fd
        Thread.detachNewThread { [weak self] in
            while true {
                let c = accept(fd, nil, nil)
                if c < 0 { if errno == EINTR { continue }; return }
                var on: Int32 = 1
                setsockopt(c, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
                guard let self, Self.isOurs(c) else { close(c); continue }
                Thread.detachNewThread { self.serve(c) }
            }
        }
    }

    func stop() {
        guard listener >= 0 else { return }
        close(listener)
        listener = -1
        unlink(path)
    }

    private static func isOurs(_ fd: Int32) -> Bool {
        var uid = uid_t(), gid = gid_t()
        return getpeereid(fd, &uid, &gid) == 0 && uid == getuid()
    }

    private func serve(_ fd: Int32) {
        defer { close(fd) }
        if let taking { return taking(fd) }
        var pending = Data(), chunk = [UInt8](repeating: 0, count: 65536)
        while true {
            let n = read(fd, &chunk, chunk.count)
            guard n > 0 else { return }
            pending.append(contentsOf: chunk[0 ..< n])
            guard pending.count <= Self.maxLine else { return }
            while let end = pending.firstIndex(of: 0x0A) {
                let line = Data(pending[pending.startIndex ..< end])
                pending = Data(pending[pending.index(after: end)...])
                var out = reply(to: line)
                out.append(0x0A)
                let sent = out.withUnsafeBytes { raw -> Bool in
                    var at = 0
                    while at < raw.count {
                        let w = write(fd, raw.baseAddress! + at, raw.count - at)
                        if w <= 0 { return false }
                        at += w
                    }
                    return true
                }
                guard sent else { return }
            }
        }
    }

    func reply(to line: Data) -> Data {
        func json(_ o: [String: Any]) -> Data { (try? JSONSerialization.data(withJSONObject: o)) ?? Data(#"{"error":{"message":"no answer"}}"#.utf8) }
        guard let req = try? JSONSerialization.jsonObject(with: line) as? [String: Any], let method = req["method"] as? String else {
            return json(["error": ["message": "bad request"]])
        }
        let agent = (req["agent"] as? String).flatMap { $0.isEmpty ? nil : String($0.filter { !$0.isNewline }.prefix(60)) } ?? "An agent"
        do {
            return try json(["result": handler(method, agent, req["params"] as? Params ?? [:])])
        } catch {
            return json(["error": ["message": (error as? ComputerError)?.message ?? error.localizedDescription]])
        }
    }
}
