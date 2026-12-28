import Darwin
import Foundation

/// Whole messages over the socket from the daemon: four bytes of length, then the message.
protocol ScreenWire: AnyObject, Sendable {
    /// nil when the other side is gone.
    func read() -> Data?
    func write(_ d: Data) -> Bool
    func hangUp()
    /// Whether the other side hung up, without reading or waiting.
    var isGone: Bool { get }
}

final class SocketWire: ScreenWire, @unchecked Sendable {
    /// A phone only says small things.
    static let most = 64 * 1024
    private let fd: Int32
    private let writing = NSLock()

    /// The one who made `fd` closes it, after `read` ended.
    init(fd: Int32) { self.fd = fd }

    func read() -> Data? {
        guard let head = take(4) else { return nil }
        let n = head.reduce(0) { $0 << 8 | Int($1) }
        return n <= Self.most ? take(n) : nil
    }

    private func take(_ n: Int) -> Data? {
        var d = Data(count: n), at = 0
        while at < n {
            let got = d.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress! + at, n - at) }
            if got < 0, errno == EINTR { continue }
            guard got > 0 else { return nil }
            at += got
        }
        return d
    }

    func write(_ d: Data) -> Bool {
        writing.withLock {
            let all = withUnsafeBytes(of: UInt32(d.count).bigEndian) { Data($0) } + d
            return all.withUnsafeBytes { raw in
                var at = 0
                while at < raw.count {
                    let n = Darwin.write(fd, raw.baseAddress! + at, raw.count - at)
                    if n < 0, errno == EINTR { continue }
                    guard n > 0 else { return false }
                    at += n
                }
                return true
            }
        }
    }

    func hangUp() { shutdown(fd, SHUT_RDWR) }

    var isGone: Bool {
        var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        guard poll(&p, 1, 0) > 0 else { return false }
        if p.revents & Int16(POLLHUP | POLLERR | POLLNVAL) != 0 { return true }
        var byte: UInt8 = 0
        return recv(fd, &byte, 1, MSG_PEEK | MSG_DONTWAIT) == 0
    }
}
