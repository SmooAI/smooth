import AppKit
import ApplicationServices
import ScreenCaptureKit

struct ComputerError: Error, Equatable {
    var message: String
    init(_ message: String) { self.message = message }
}

/// Reads and uses other apps through accessibility, in the background: no window
/// comes to the front, and the person's pointer and focus stay where they are.
/// Runs on the server's queue; another app may take seconds to answer.
final class ComputerEngine {
    struct App {
        var pid: pid_t
        var bundleId: String
        var name: String
    }

    /// What each app's latest snapshot found, by ref. An element keeps its ref from one
    /// snapshot to the next, and a ref is never given to another one.
    private var elements: [pid_t: [Int: AXUIElement]] = [:]
    private var refs: [pid_t: [AXUIElement: Int]] = [:]
    private var nextRef = 1
    /// An app may always read itself, which is how this is tested.
    var isTrusted: () -> Bool = { AXIsProcessTrusted() }

    // MARK: apps

    static func running() -> [App] {
        NSWorkspace.shared.runningApplications
            .filter { $0.activationPolicy == .regular }
            .compactMap { a in a.bundleIdentifier.map { App(pid: a.processIdentifier, bundleId: $0, name: a.localizedName ?? $0) } }
            .sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    /// By name or bundle id, any case.
    static func find(_ wanted: String, in apps: [App]) throws -> App {
        let hits = apps.filter { $0.name.caseInsensitiveCompare(wanted) == .orderedSame || $0.bundleId.caseInsensitiveCompare(wanted) == .orderedSame }
        guard let hit = hits.first else {
            throw ComputerError("\(wanted) isn't running. Running: \(apps.map(\.name).joined(separator: ", ")). Start it with computer_open.")
        }
        guard hits.count == 1 else { throw ComputerError("Several apps match \(wanted): \(hits.map(\.bundleId).joined(separator: ", ")). Name one by its id.") }
        return hit
    }

    static func location(of wanted: String) -> (url: URL, bundleId: String)? {
        if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: wanted) { return (url, Bundle(url: url)?.bundleIdentifier ?? wanted) }
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        for dir in ["/Applications", "/System/Applications", "/System/Applications/Utilities", "\(home)/Applications"] {
            let names = (try? FileManager.default.contentsOfDirectory(atPath: dir)) ?? []
            if let hit = names.first(where: { $0.caseInsensitiveCompare(wanted + ".app") == .orderedSame }) {
                let url = URL(fileURLWithPath: dir).appendingPathComponent(hit)
                if let id = Bundle(url: url)?.bundleIdentifier { return (url, id) }
            }
        }
        return nil
    }

    static func open(_ url: URL) throws {
        let config = NSWorkspace.OpenConfiguration()
        config.activates = false
        let done = DispatchSemaphore(value: 0)
        var failure: Error?
        NSWorkspace.shared.openApplication(at: url, configuration: config) { _, error in failure = error; done.signal() }
        guard done.wait(timeout: .now() + 20) == .success else { throw ComputerError("it didn't start within 20 seconds") }
        if let failure { throw ComputerError(failure.localizedDescription) }
    }

    // MARK: reading

    func snapshot(_ app: App, find: String?) throws -> String {
        let root = try element(app)
        // Electron and Chromium build their tree only when something asks for it.
        AXUIElementSetAttributeValue(root, "AXManualAccessibility" as CFString, kCFBooleanTrue)
        guard let windows = copy(root, kAXWindowsAttribute) as? [AXUIElement], !windows.isEmpty else {
            return "\(app.name) has no open window. Its menus still work: computer_menu."
        }
        var walk = Walk(old: refs[app.pid] ?? [:], focused: copy(root, kAXFocusedUIElementAttribute))
        for w in windows { read(w, depth: 0, &walk) }
        refs[app.pid] = walk.refs
        elements[app.pid] = Dictionary(walk.refs.map { ($1, $0) }, uniquingKeysWith: { a, _ in a })
        let nodes = ComputerOutline.folded(walk.nodes)
        let shown = find.map { ComputerOutline.matching(nodes, $0) } ?? nodes
        if shown.isEmpty { return "Nothing in \(app.name) matches \"\(find ?? "")\"." }
        return ComputerOutline.text(shown, isCutOff: walk.seen >= Self.maxElements)
    }

    private struct Walk {
        var old: [AXUIElement: Int]
        var focused: CFTypeRef?
        var refs: [AXUIElement: Int] = [:]
        var nodes: [ComputerNode] = []
        var seen = 0
    }

    private static let maxElements = 3000
    private static let plain: Set<String> = ["AXGroup", "AXUnknown", "AXLayoutArea", "AXLayoutItem", "AXSplitGroup", "AXScrollArea", "AXSplitter"]

    private func read(_ e: AXUIElement, depth: Int, _ walk: inout Walk) {
        guard walk.seen < Self.maxElements, depth < 40 else { return }
        walk.seen += 1
        let role = string(e, kAXRoleAttribute)
        // computer_scroll scrolls.
        guard role != kAXScrollBarRole else { return }
        let isSecret = string(e, kAXSubroleAttribute) == (kAXSecureTextFieldSubrole as String)
        let name = [kAXTitleAttribute, kAXDescriptionAttribute, kAXPlaceholderValueAttribute, kAXHelpAttribute].lazy.map { self.string(e, $0) }.first { !$0.isEmpty } ?? ""
        let value = isSecret ? "(hidden)" : self.value(e)
        var below = depth
        // A box without a name says nothing: its contents move up.
        if !(Self.plain.contains(role) && name.isEmpty) {
            let actions = self.actions(e)
            let canAct = !Set(actions).isDisjoint(with: [kAXPressAction, kAXPickAction, kAXConfirmAction, kAXIncrementAction, kAXShowMenuAction]) || isSettable(e, kAXValueAttribute)
            var node = ComputerNode(ref: nil, role: ComputerOutline.role(role), name: name, value: value, depth: depth)
            node.isEnabled = (copy(e, kAXEnabledAttribute) as? Bool) ?? true
            node.isFocused = walk.focused.map { CFEqual($0, e) } ?? false
            node.isSelected = (copy(e, kAXSelectedAttribute) as? Bool) ?? false
            if canAct || role == kAXRowRole || role == kAXCellRole {
                if walk.old[e] == nil { walk.old[e] = nextRef; nextRef += 1 }
                node.ref = walk.old[e]
                walk.refs[e] = node.ref
            }
            walk.nodes.append(node)
            below += 1
        }
        // Long lists: only the rows on screen.
        let children = (copy(e, kAXVisibleRowsAttribute) as? [AXUIElement]) ?? (copy(e, kAXChildrenAttribute) as? [AXUIElement]) ?? []
        for c in children { read(c, depth: below, &walk) }
    }

    /// A window as PNG, in points, so that a point in it is an x/y to click.
    func screenshot(_ app: App) throws -> (path: String, size: CGSize) {
        guard CGPreflightScreenCaptureAccess() else { throw ComputerError(Self.needsScreen) }
        let done = DispatchSemaphore(value: 0)
        var result: Result<(CGImage, CGSize), Error> = .failure(ComputerError("no picture within 10 seconds"))
        Task.detached {
            do {
                let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
                let mine = content.windows.filter { $0.owningApplication?.processID == app.pid && $0.windowLayer == 0 && $0.frame.width > 50 && $0.frame.height > 50 }
                // The first is the frontmost.
                guard let w = mine.first(where: \.isOnScreen) ?? mine.first else { throw ComputerError("\(app.name) has no open window") }
                let config = SCStreamConfiguration()
                config.width = Int(w.frame.width)
                config.height = Int(w.frame.height)
                config.showsCursor = false
                result = .success((try await SCScreenshotManager.captureImage(contentFilter: SCContentFilter(desktopIndependentWindow: w), configuration: config), w.frame.size))
            } catch { result = .failure(error) }
            done.signal()
        }
        guard done.wait(timeout: .now() + 10) == .success else { throw ComputerError("no picture within 10 seconds") }
        let (image, size) = try result.get()
        let dir = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".smooth/computer")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        // One per app: pictures of someone's screen shouldn't pile up.
        let file = dir.appendingPathComponent("\(app.bundleId).png")
        guard let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else { throw ComputerError("the picture couldn't be saved") }
        try png.write(to: file, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        return (file.path, size)
    }

    // MARK: acting

    func click(_ app: App, ref: String?, point: CGPoint?, count: Int, isRight: Bool) throws {
        if let ref {
            let e = try known(app, ref)
            let actions = self.actions(e)
            if isRight, actions.contains(kAXShowMenuAction) { return try perform(e, kAXShowMenuAction) }
            // Not kAXConfirmAction: that is Return, and would send a form.
            if !isRight, count == 1, let a = [kAXPressAction, kAXPickAction].first(where: actions.contains) { return try perform(e, a) }
            if !isRight, count == 1, isSettable(e, kAXValueAttribute), AXUIElementSetAttributeValue(e, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success { return }
            if !isRight, count == 1, isSettable(e, kAXSelectedAttribute), AXUIElementSetAttributeValue(e, kAXSelectedAttribute as CFString, kCFBooleanTrue) == .success { return }
            guard let f = frame(e), f.width > 0 else { throw ComputerError("\(ref) has no place on screen to click") }
            return try click(app, at: CGPoint(x: f.midX, y: f.midY), count: count, isRight: isRight)
        }
        guard let point else { throw ComputerError("say what to click: ref, or x and y") }
        guard let w = try frontWindow(app), let f = frame(w) else { throw ComputerError("\(app.name) has no open window") }
        guard CGRect(origin: .zero, size: f.size).contains(point) else { throw ComputerError("\(Int(point.x)),\(Int(point.y)) is outside the window (\(Int(f.width))×\(Int(f.height)))") }
        try click(app, at: CGPoint(x: f.minX + point.x, y: f.minY + point.y), count: count, isRight: isRight)
    }

    private func click(_ app: App, at p: CGPoint, count: Int, isRight: Bool) throws {
        let (down, up, button): (CGEventType, CGEventType, CGMouseButton) = isRight ? (.rightMouseDown, .rightMouseUp, .right) : (.leftMouseDown, .leftMouseUp, .left)
        for n in 1 ... max(1, min(count, 3)) {
            for type in [down, up] {
                guard let ev = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: p, mouseButton: button) else { throw ComputerError("the click couldn't be made") }
                ev.setIntegerValueField(.mouseEventClickState, value: Int64(n))
                ev.postToPid(app.pid)
                usleep(20000)
            }
        }
    }

    /// Into a field: replaces what is in it, or adds to it. Without a ref: where the app's cursor is.
    func type(_ app: App, ref: String?, text: String, isAdding: Bool) throws {
        let target = try ref.map { try known(app, $0) } ?? focused(app)
        if let e = target {
            guard string(e, kAXSubroleAttribute) != (kAXSecureTextFieldSubrole as String) else {
                throw ComputerError("that is a password field: your user types passwords")
            }
            AXUIElementSetAttributeValue(e, kAXFocusedAttribute as CFString, kCFBooleanTrue)
            if ref != nil, isSettable(e, kAXValueAttribute) {
                let wanted = isAdding ? (value(e) ?? "") + text : text
                // Some apps say yes and change nothing.
                if AXUIElementSetAttributeValue(e, kAXValueAttribute as CFString, wanted as CFString) == .success, value(e) == wanted { return }
            } else if ref == nil, isSettable(e, kAXSelectedTextAttribute), AXUIElementSetAttributeValue(e, kAXSelectedTextAttribute as CFString, text as CFString) == .success {
                return
            }
            if ref != nil, !isAdding { try key(app, "cmd+a") }
        }
        for part in text.chunked(16) {
            for isDown in [true, false] {
                guard let ev = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: isDown) else { throw ComputerError("the text couldn't be typed") }
                let units = Array(part.utf16)
                ev.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                ev.postToPid(app.pid)
            }
            usleep(8000)
        }
    }

    func key(_ app: App, _ text: String) throws {
        guard let k = ComputerKey(text) else { throw ComputerError("unknown key \(text): write it like Return, Escape, Down or cmd+shift+s") }
        // One letter at a time is typing too.
        if text.count == 1 || k.flags == .maskShift, let e = try focused(app), string(e, kAXSubroleAttribute) == (kAXSecureTextFieldSubrole as String) {
            throw ComputerError("that is a password field: your user types passwords")
        }
        for isDown in [true, false] {
            guard let ev = CGEvent(keyboardEventSource: nil, virtualKey: k.code, keyDown: isDown) else { throw ComputerError("the key couldn't be pressed") }
            ev.flags = k.flags
            ev.postToPid(app.pid)
            usleep(8000)
        }
    }

    func scroll(_ app: App, ref: String?, pages: Double) throws {
        let e = try ref.map { try known(app, $0) } ?? frontWindow(app)
        guard let e, let f = frame(e) else { throw ComputerError("nothing there to scroll") }
        let pixels = Int32(max(-20000, min(20000, -pages * f.height * 0.8)))
        guard let ev = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: pixels, wheel2: 0, wheel3: 0) else { throw ComputerError("it couldn't be scrolled") }
        ev.location = CGPoint(x: f.midX, y: f.midY)
        ev.postToPid(app.pid)
    }

    /// "File > Export > PDF…", without opening the menu on screen.
    func menu(_ app: App, path: [String]) throws -> String {
        guard let bar = copy(try element(app), kAXMenuBarAttribute) else { throw ComputerError("\(app.name) has no menus") }
        var at = bar as! AXUIElement // swiftlint:disable:this force_cast
        for (i, title) in path.enumerated() {
            let items = menuItems(at)
            guard let next = items.first(where: { Self.sameTitle(string($0, kAXTitleAttribute), title) }) else {
                throw ComputerError("no \"\(title)\" there. There is: \(items.map { string($0, kAXTitleAttribute) }.filter { !$0.isEmpty }.joined(separator: ", "))")
            }
            at = next
            if i == path.count - 1, menuItems(next).isEmpty {
                guard (copy(next, kAXEnabledAttribute) as? Bool) ?? true else { throw ComputerError("\"\(title)\" is switched off right now") }
                try perform(next, kAXPressAction)
                return "Chose \(path.joined(separator: " > "))"
            }
        }
        return menuItems(at).map { i in
            let t = string(i, kAXTitleAttribute)
            return t.isEmpty ? "—" : t + (((copy(i, kAXEnabledAttribute) as? Bool) ?? true) ? "" : " (off)") + (menuItems(i).isEmpty ? "" : " >")
        }.joined(separator: "\n")
    }

    /// An item's own menu sits between it and its items.
    private func menuItems(_ e: AXUIElement) -> [AXUIElement] {
        let children = (copy(e, kAXChildrenAttribute) as? [AXUIElement]) ?? []
        return children.flatMap { string($0, kAXRoleAttribute) == kAXMenuRole ? (copy($0, kAXChildrenAttribute) as? [AXUIElement]) ?? [] : [$0] }
    }

    static func sameTitle(_ a: String, _ b: String) -> Bool {
        func plain(_ s: String) -> String { s.replacingOccurrences(of: "…", with: "").replacingOccurrences(of: "...", with: "").trimmingCharacters(in: .whitespaces).lowercased() }
        return plain(a) == plain(b)
    }

    // MARK: accessibility

    static let needsAccess = "SmoothFlow may not use other apps yet. Ask your user to turn it on in SmoothFlow: Settings, Permissions, Use Mac apps."
    static let needsScreen = "SmoothFlow may not see the screen yet. Ask your user to turn it on in SmoothFlow: Settings, Permissions, See the screen. computer_snapshot works without it."

    private func element(_ app: App) throws -> AXUIElement {
        guard isTrusted() else { throw ComputerError(Self.needsAccess) }
        let e = AXUIElementCreateApplication(app.pid)
        AXUIElementSetMessagingTimeout(e, 3)
        return e
    }

    private func known(_ app: App, _ ref: String) throws -> AXUIElement {
        _ = try element(app)
        guard let n = ComputerOutline.ref(ref), let e = elements[app.pid]?[n] else { throw ComputerError("\(ref) isn't in the latest snapshot of \(app.name): take a new one") }
        guard !string(e, kAXRoleAttribute).isEmpty else { throw ComputerError("\(ref) is gone: take a new snapshot") }
        return e
    }

    private func frontWindow(_ app: App) throws -> AXUIElement? {
        let root = try element(app)
        for a in [kAXFocusedWindowAttribute, kAXMainWindowAttribute] {
            if let w = copy(root, a) { return (w as! AXUIElement) } // swiftlint:disable:this force_cast
        }
        return (copy(root, kAXWindowsAttribute) as? [AXUIElement])?.first
    }

    /// For a person who takes over: they have to see what they use.
    func raise(_ app: App) {
        guard let root = try? element(app) else { return }
        AXUIElementSetAttributeValue(root, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        guard let w = (try? frontWindow(app)) ?? nil else { return }
        AXUIElementSetAttributeValue(w, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
        AXUIElementPerformAction(w, kAXRaiseAction as CFString)
    }

    private func focused(_ app: App) throws -> AXUIElement? {
        try copy(element(app), kAXFocusedUIElementAttribute).map { $0 as! AXUIElement } // swiftlint:disable:this force_cast
    }

    private func perform(_ e: AXUIElement, _ action: String) throws {
        let r = AXUIElementPerformAction(e, action as CFString)
        // A button that opens a dialog answers only once the dialog is gone, and some
        // apps report a failure for what they did.
        guard [.success, .cannotComplete, .failure].contains(r) else { throw ComputerError("the app refused it (\(r.rawValue))") }
    }

    private func copy(_ e: AXUIElement, _ attribute: String) -> CFTypeRef? {
        var v: CFTypeRef?
        return AXUIElementCopyAttributeValue(e, attribute as CFString, &v) == .success ? v : nil
    }

    private func string(_ e: AXUIElement, _ attribute: String) -> String { (copy(e, attribute) as? String) ?? "" }

    private func value(_ e: AXUIElement) -> String? {
        switch copy(e, kAXValueAttribute) {
        case let s as String: s
        case let n as NSNumber: n.stringValue
        default: nil
        }
    }

    private func actions(_ e: AXUIElement) -> [String] {
        var names: CFArray?
        return AXUIElementCopyActionNames(e, &names) == .success ? (names as? [String]) ?? [] : []
    }

    private func isSettable(_ e: AXUIElement, _ attribute: String) -> Bool {
        var can = DarwinBoolean(false)
        return AXUIElementIsAttributeSettable(e, attribute as CFString, &can) == .success && can.boolValue
    }

    private func frame(_ e: AXUIElement) -> CGRect? {
        guard let p = copy(e, kAXPositionAttribute), let s = copy(e, kAXSizeAttribute) else { return nil }
        var origin = CGPoint.zero, size = CGSize.zero
        AXValueGetValue(p as! AXValue, .cgPoint, &origin) // swiftlint:disable:this force_cast
        AXValueGetValue(s as! AXValue, .cgSize, &size) // swiftlint:disable:this force_cast
        return CGRect(origin: origin, size: size)
    }
}

extension String {
    /// Pieces of at most `n` characters, never through one.
    func chunked(_ n: Int) -> [Substring] {
        var out: [Substring] = [], rest = self[...]
        while !rest.isEmpty {
            out.append(rest.prefix(n))
            rest = rest.dropFirst(n)
        }
        return out
    }
}
