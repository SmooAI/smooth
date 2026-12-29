import AppKit
import Carbon.HIToolbox

/// The phone's fingers and keys, as if they were at this Mac.
final class ScreenInput {
    /// Where a display is, in the coordinates of all of them.
    private let place: (UInt32) -> CGRect?
    private let post: (CGEvent) -> Void
    private let now: () -> TimeInterval
    private var at: CGPoint?
    private var held: [ScreenTalk.Button] = []
    private var last: (button: ScreenTalk.Button, at: CGPoint, time: TimeInterval, count: Int64)?

    init(place: @escaping (UInt32) -> CGRect?, post: @escaping (CGEvent) -> Void = { $0.post(tap: .cghidEventTap) }, now: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }) {
        (self.place, self.post, self.now) = (place, post, now)
    }

    func take(_ m: ScreenTalk.FromPhone) {
        switch m {
        case let .point(id, p):
            guard let r = place(id), p.x.isFinite, p.y.isFinite else { return }
            let to = CGPoint(x: r.minX + min(max(p.x, 0), r.width - 1), y: r.minY + min(max(p.y, 0), r.height - 1))
            let from = at ?? to
            at = to
            mouse(held.last.map(Self.dragged) ?? .mouseMoved, held.last ?? .left) {
                $0.setIntegerValueField(.mouseEventDeltaX, value: Int64(to.x - from.x))
                $0.setIntegerValueField(.mouseEventDeltaY, value: Int64(to.y - from.y))
            }
        case let .button(b, true):
            guard !held.contains(b), let at else { return }
            held.append(b)
            let near = last.map { $0.button == b && now() - $0.time < NSEvent.doubleClickInterval && hypot($0.at.x - at.x, $0.at.y - at.y) < 6 } ?? false
            last = (b, at, now(), near ? min((last?.count ?? 0) + 1, 3) : 1)
            mouse(Self.down(b), b)
        case let .button(b, false): release(b)
        case let .scroll(d):
            guard d.width.isFinite, d.height.isFinite else { return }
            func whole(_ v: CGFloat) -> Int32 { Int32(min(max(v, -4000), 4000).rounded()) }
            guard let ev = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 2, wheel1: whole(d.height), wheel2: whole(d.width), wheel3: 0) else { return }
            if let at { ev.location = at }
            post(ev)
        case let .type(s): for c in s { type(c) }
        case let .key(k): if let k = ComputerKey(k) { press(k) }
        case .look, .drew, .whole: break
        }
    }

    /// A phone that is gone holds nothing down.
    func letGo() { for b in held { release(b) } }

    private func release(_ b: ScreenTalk.Button) {
        guard held.contains(b) else { return }
        held.removeAll { $0 == b }
        mouse(Self.up(b), b)
    }

    private func mouse(_ type: CGEventType, _ b: ScreenTalk.Button, _ also: (CGEvent) -> Void = { _ in }) {
        guard let at, let ev = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: at, mouseButton: Self.number(b)) else { return }
        // Moving isn't a click; what goes with one says which it is.
        if type != .mouseMoved { ev.setIntegerValueField(.mouseEventClickState, value: last?.count ?? 1) }
        also(ev)
        post(ev)
    }

    private static func number(_ b: ScreenTalk.Button) -> CGMouseButton { switch b { case .left: .left; case .right: .right; case .middle: .center } }
    private static func down(_ b: ScreenTalk.Button) -> CGEventType { switch b { case .left: .leftMouseDown; case .right: .rightMouseDown; case .middle: .otherMouseDown } }
    private static func up(_ b: ScreenTalk.Button) -> CGEventType { switch b { case .left: .leftMouseUp; case .right: .rightMouseUp; case .middle: .otherMouseUp } }
    private static func dragged(_ b: ScreenTalk.Button) -> CGEventType { switch b { case .left: .leftMouseDragged; case .right: .rightMouseDragged; case .middle: .otherMouseDragged } }

    /// The character itself, whatever keyboard layout the Mac has. The key goes along for apps that look at that.
    private func type(_ c: Character) {
        if c == "\n" || c == "\r" || c == "\r\n" { return ComputerKey("return").map(press) ?? () }
        if c == "\t" { return ComputerKey("tab").map(press) ?? () }
        let units = Array(String(c).utf16), key = ComputerKey(c == " " ? "space" : c.lowercased())
        for isDown in [true, false] {
            guard let ev = CGEvent(keyboardEventSource: nil, virtualKey: key?.code ?? 0, keyDown: isDown) else { return }
            ev.flags = c.isUppercase ? .maskShift : []
            ev.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            post(ev)
        }
    }

    /// With the modifiers pressed and released as keys too: the app switcher waits for ⌘ to go up.
    private func press(_ k: ComputerKey) {
        var flags: CGEventFlags = []
        let around = [(CGEventFlags.maskControl, kVK_Control), (.maskAlternate, kVK_Option), (.maskShift, kVK_Shift), (.maskCommand, kVK_Command)].filter { k.flags.contains($0.0) }
        func send(_ code: CGKeyCode, _ isDown: Bool) {
            guard let ev = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: isDown) else { return }
            // Arrows and function keys carry flags of their own.
            ev.flags = ev.flags.subtracting([.maskControl, .maskAlternate, .maskShift, .maskCommand]).union(flags)
            post(ev)
        }
        for (f, code) in around { flags.insert(f); send(CGKeyCode(code), true) }
        send(k.code, true)
        send(k.code, false)
        for (f, code) in around.reversed() { flags.remove(f); send(CGKeyCode(code), false) }
    }
}
