import AppKit

/// The window an agent uses, wherever it is on this Mac and whatever covers it.
struct AgentWindow: Equatable, Sendable {
    var id: CGWindowID
    /// Among all displays, in macOS's own coordinates.
    var frame: CGRect
    /// Pixels in a point, on the display it is on.
    var scale: CGFloat = 2

    /// The front one of an app, as `ComputerEngine.screenshot` chooses it. Asking macOS for
    /// this needs no permission.
    static func front(of pid: pid_t) -> AgentWindow? {
        let all = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        guard var w = front(of: pid, in: all) else { return nil }
        w.scale = display(at: CGPoint(x: w.frame.midX, y: w.frame.midY)).flatMap { CGDisplayCopyDisplayMode($0) }.map { CGFloat($0.pixelWidth) / CGFloat(max($0.width, 1)) } ?? 2
        return w
    }

    /// The list has the frontmost first.
    static func front(of pid: pid_t, in windows: [[String: Any]]) -> AgentWindow? {
        let mine = windows.compactMap { w -> (AgentWindow, Bool)? in
            guard w[kCGWindowOwnerPID as String] as? pid_t == pid, w[kCGWindowLayer as String] as? Int == 0, let id = w[kCGWindowNumber as String] as? CGWindowID,
                  let bounds = w[kCGWindowBounds as String] as? NSDictionary, let r = CGRect(dictionaryRepresentation: bounds), r.width > 50, r.height > 50 else { return nil }
            return (AgentWindow(id: id, frame: r), w[kCGWindowIsOnscreen as String] as? Bool ?? false)
        }
        return (mine.first { $0.1 } ?? mine.first)?.0
    }

    private static func display(at p: CGPoint) -> CGDirectDisplayID? {
        var id: CGDirectDisplayID = 0, n: UInt32 = 0
        return CGGetDisplaysWithPoint(p, 1, &id, &n) == .success && n > 0 ? id : nil
    }

    /// As the phone hears of it. `corner` is the top left of all displays together.
    func display(named name: String, from corner: CGPoint) -> ScreenTalk.Display {
        .init(id: ScreenTalk.agentWindow, name: name, size: frame.size, scale: scale, origin: CGPoint(x: frame.minX - corner.x, y: frame.minY - corner.y), takesInput: false)
    }
}

/// Tells a phone what agents do, and takes what the person says there. `ComputerUse` is one.
protocol AgentDesk: AnyObject, Sendable {
    /// Calls `tell` now and whenever something changes, in order, never on the main thread.
    func phoneCame(_ id: UUID, _ tell: @escaping @Sendable (ScreenTalk.Agents, AgentWindow?) -> Void)
    func phoneSaid(_ id: UUID, _ m: ScreenTalk.FromPhone)
    func phoneLeft(_ id: UUID)
}
