import CoreGraphics
import Foundation

/// What the two say over a `ScreenLink.Channel`. The first byte says which kind it is.
enum ScreenTalk {
    /// What the phone looks at, in the display's points from its top left.
    struct Look: Codable, Equatable, Sendable {
        var display: UInt32
        var rect: CGRect
        /// The picture it wants for that, in pixels.
        var width: Int
        var height: Int
    }

    enum FromPhone: Codable, Equatable, Sendable {
        case look(Look)
        /// The last picture it drew. The Mac waits when it is too far behind.
        case drew(UInt32)
        /// It can't go on without a whole picture.
        case whole
        /// The pointer goes there, dragging what a held button holds.
        case point(display: UInt32, at: CGPoint)
        case button(Button, isDown: Bool)
        /// In points, the way the fingers went.
        case scroll(CGSize)
        case type(String)
        /// Written like "cmd+shift+s", "return" or "down".
        case key(String)
        /// Tell me about agents. Only to a Mac whose displays say `tellsAgents`: an older one
        /// gives up on a word it doesn't know. Said again now and then, as a sign of life.
        case agents
        /// Counts only for the question that is on the Mac's screen now.
        case answer(question: UUID, with: Answer)
        case stopAgents
        /// Agents wait from here on, and the window they use comes to the front.
        case takeOver
        case handBack
    }

    /// Whether an agent may use an app: for an hour, until SmoothFlow quits, or not.
    enum Answer: String, Codable, Sendable { case once, always, no }

    /// What agents do on this Mac now.
    struct Agents: Codable, Equatable, Sendable {
        struct Work: Codable, Equatable, Sendable {
            var agent: String
            var app: String
        }

        struct Question: Codable, Equatable, Identifiable, Sendable {
            var id: UUID
            var agent: String
            var app: String
            /// `always` isn't offered then, and does nothing.
            var isSensitive: Bool
        }

        var work: Work?
        var question: Question?
        /// The person has taken over.
        var isHeld = false
        /// The window the last agent used, as a display to look at: `agentWindow`. Its origin
        /// is its place among all displays, whose own top left is zero.
        var window: Display?
    }

    enum Button: String, Codable, Sendable { case left, middle, right }

    struct Display: Codable, Equatable, Identifiable, Sendable {
        var id: UInt32
        var name: String
        var size: CGSize
        /// Pixels in a point.
        var scale: CGFloat
        /// Its top left among all displays, whose own top left is zero.
        var origin: CGPoint?
        /// Whether the Mac may be used, not only seen. nil from a Mac that can't yet.
        var takesInput: Bool?
        /// Whether the Mac tells about agents when asked to. nil from one that can't yet.
        var tellsAgents: Bool?

        var place: CGRect { CGRect(origin: origin ?? .zero, size: size) }
    }

    /// Stands for all displays together, arranged as they are on the Mac.
    static let everything: UInt32 = 0
    /// Stands for the window an agent uses, which can be behind others. Only to look at.
    static let agentWindow = UInt32.max

    /// What a phone may choose from, given displays where the Mac has them: with several, all together first.
    static func choices(_ all: [Display]) -> [Display] {
        let union = all.reduce(CGRect.null) { $0.union($1.place) }
        guard let first = all.first, !union.isNull else { return [] }
        let placed = all.map { d in
            var d = d
            d.origin = CGPoint(x: d.place.minX - union.minX, y: d.place.minY - union.minY)
            return d
        }
        guard all.count > 1 else { return placed }
        return [Display(id: everything, name: "All displays", size: union.size, scale: all.map(\.scale).max() ?? 1, origin: .zero, takesInput: first.takesInput)] + placed
    }

    /// The nearest place the pointer can be: displays of different sizes leave corners without one.
    static func kept(_ p: CGPoint, on id: UInt32, of all: [Display]) -> CGPoint {
        let places = id == everything ? all.filter { $0.id != everything }.map(\.place) : all.filter { $0.id == id }.map { CGRect(origin: .zero, size: $0.size) }
        let near = places.map { r in CGPoint(x: min(max(p.x, r.minX), r.maxX - 1), y: min(max(p.y, r.minY), r.maxY - 1)) }
        return near.min { hypot($0.x - p.x, $0.y - p.y) < hypot($1.x - p.x, $1.y - p.y) } ?? p
    }

    enum FromMac: Codable, Equatable, Sendable {
        /// The person at the Mac is being asked, with these digits.
        case asking
        case displays([Display])
        case pointer(display: UInt32, at: CGPoint)
        case ended(String)
        /// Only to a phone that said `agents`: an older one gives up on it.
        case agents(Agents)
    }

    struct Picture: Equatable, Sendable {
        var number: UInt32
        var display: UInt32
        /// What it shows. The phone may have moved on meanwhile and draws it where it belongs.
        var rect: CGRect
        /// VPS, SPS and PPS, with a whole picture only.
        var parameters: [Data]
        /// HEVC, each unit with four bytes of length.
        var data: Data
        var isWhole: Bool { !parameters.isEmpty }
    }

    enum Message: Equatable, Sendable {
        case said(FromMac)
        case picture(Picture)
    }

    static func bytes(_ m: Message) throws -> Data {
        switch m {
        case let .said(s): return try Data([0]) + JSONEncoder().encode(s)
        case let .picture(p):
            var d = Data([1])
            func add(_ v: UInt32) { withUnsafeBytes(of: v.bigEndian) { d.append(contentsOf: $0) } }
            add(p.number)
            add(p.display)
            for v in [p.rect.minX, p.rect.minY, p.rect.width, p.rect.height] { add(Float(v).bitPattern) }
            d.append(UInt8(p.parameters.count))
            for s in p.parameters { add(UInt32(s.count)); d.append(s) }
            return d + p.data
        }
    }

    static func message(_ data: Data) throws -> Message {
        var rest = data
        func take(_ n: Int) throws -> Data {
            guard n >= 0, rest.count >= n else { throw ScreenLink.Problem("The picture is damaged.") }
            defer { rest = rest.dropFirst(n) }
            return Data(rest.prefix(n))
        }
        func number() throws -> UInt32 { try take(4).reduce(0) { $0 << 8 | UInt32($1) } }
        func size() throws -> CGFloat {
            let f = try Float(bitPattern: number())
            guard f.isFinite else { throw ScreenLink.Problem("The picture is damaged.") }
            return CGFloat(f)
        }
        switch try take(1).first {
        case 0: return try .said(JSONDecoder().decode(FromMac.self, from: rest))
        case 1:
            let n = try number(), display = try number()
            let rect = try CGRect(x: size(), y: size(), width: size(), height: size())
            let count = try Int(take(1)[0])
            let parameters = try (0 ..< count).map { _ in try take(Int(number())) }
            return .picture(Picture(number: n, display: display, rect: rect, parameters: parameters, data: Data(rest)))
        default: throw ScreenLink.Problem("Update SmoothFlow here and on the Mac.")
        }
    }

    /// What a phone asks for is kept within what a Mac can do.
    static func bounded(_ l: Look, on d: Display) -> Look { bounded(l, on: d.size) }
    static func bounded(_ l: Look, on size: CGSize) -> Look {
        func whole(_ v: Int) -> Int { min(max(v, 64), 4096) & ~1 }
        var out = l
        (out.width, out.height) = (whole(l.width), whole(l.height))
        let r = l.rect.standardized
        let isFine = [r.minX, r.minY, r.width, r.height].allSatisfy(\.isFinite) && r.width >= 1 && r.height >= 1
        let seen = isFine ? r.intersection(CGRect(origin: .zero, size: size)) : .null
        out.rect = seen.isNull || seen.width < 1 || seen.height < 1 ? CGRect(origin: .zero, size: size) : seen
        return out
    }
}

/// The part of a display a phone shows, and how it follows the pointer.
struct ScreenWindow: Equatable, Sendable {
    /// The display and the phone's view, in points.
    var display: CGSize
    var view: CGSize
    /// Phone points for one of the Mac's.
    private(set) var zoom: CGFloat
    /// The Mac's point in the middle of the view.
    private(set) var center: CGPoint

    init(display: CGSize, view: CGSize, zoom: CGFloat? = nil, center: CGPoint? = nil) {
        (self.display, self.view) = (display, view)
        (self.zoom, self.center) = (1, center ?? CGPoint(x: display.width / 2, y: display.height / 2))
        self.zoom = min(max(zoom ?? max(1, whole), whole), Self.most)
        keepInside()
    }

    static let most: CGFloat = 4
    /// All of the display at once.
    var whole: CGFloat { min(view.width / max(display.width, 1), view.height / max(display.height, 1)) }

    var rect: CGRect {
        let s = CGSize(width: view.width / zoom, height: view.height / zoom)
        return CGRect(x: center.x - s.width / 2, y: center.y - s.height / 2, width: s.width, height: s.height)
    }

    func inView(_ p: CGPoint) -> CGPoint { CGPoint(x: (p.x - rect.minX) * zoom, y: (p.y - rect.minY) * zoom) }
    func onMac(_ p: CGPoint) -> CGPoint { CGPoint(x: rect.minX + p.x / zoom, y: rect.minY + p.y / zoom) }

    /// All of a part of the display, as large as it goes.
    mutating func show(_ r: CGRect) {
        zoom = min(max(min(view.width / max(r.width, 1), view.height / max(r.height, 1)), whole), Self.most)
        jump(to: CGPoint(x: r.midX, y: r.midY))
    }

    /// The place under the fingers stays there.
    mutating func pinch(to z: CGFloat, around p: CGPoint) {
        let before = onMac(p)
        zoom = min(max(z, whole), Self.most)
        let after = onMac(p)
        center.x += before.x - after.x
        center.y += before.y - after.y
        keepInside()
    }

    mutating func drag(by d: CGSize) {
        center.x -= d.width / zoom
        center.y -= d.height / zoom
        keepInside()
    }

    /// Where it has to go so that the pointer is comfortably in view. Nowhere while the
    /// pointer moves in the middle: following every move would make reading impossible.
    func following(_ p: CGPoint, calm: CGFloat = 0.3) -> CGPoint {
        let r = rect.insetBy(dx: rect.width * calm / 2, dy: rect.height * calm / 2)
        var w = self
        w.center.x += p.x < r.minX ? p.x - r.minX : max(0, p.x - r.maxX)
        w.center.y += p.y < r.minY ? p.y - r.minY : max(0, p.y - r.maxY)
        w.keepInside()
        return w.center
    }

    /// With the pointer in the middle, as far as the display goes.
    func holding(_ p: CGPoint) -> CGPoint {
        var w = self
        w.center = p
        w.keepInside()
        return w.center
    }

    /// There at once.
    mutating func jump(to c: CGPoint) {
        center = c
        keepInside()
    }

    /// One frame of the way there, the same speed at any frame rate.
    mutating func glide(to c: CGPoint, seconds: CGFloat) {
        let k = 1 - exp(-12 * min(max(seconds, 0), 0.1))
        center.x += (c.x - center.x) * k
        center.y += (c.y - center.y) * k
        if hypot(c.x - center.x, c.y - center.y) * zoom < 0.5 { center = c }
        keepInside()
    }

    /// What to ask the Mac for: some more around it, so that moving shows no gap.
    func look(_ id: UInt32, pixels: CGFloat, around: CGFloat = 0.25) -> ScreenTalk.Look {
        // Moved inside, not cut off: another size would start the video over.
        let s = CGSize(width: min(rect.width * (1 + 2 * around), display.width), height: min(rect.height * (1 + 2 * around), display.height))
        let r = CGRect(x: min(max(rect.midX - s.width / 2, 0), display.width - s.width), y: min(max(rect.midY - s.height / 2, 0), display.height - s.height), width: s.width, height: s.height)
        return .init(display: id, rect: r, width: Int(r.width * zoom * pixels), height: Int(r.height * zoom * pixels))
    }

    private mutating func keepInside() {
        func kept(_ c: CGFloat, _ seen: CGFloat, _ all: CGFloat) -> CGFloat { seen >= all ? all / 2 : min(max(c, seen / 2), all - seen / 2) }
        center = CGPoint(x: kept(center.x, view.width / zoom, display.width), y: kept(center.y, view.height / zoom, display.height))
    }
}
