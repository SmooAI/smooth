import GhosttyKit
import QuartzCore
import UIKit

/// A libghostty surface pointer that can cross to the surface queue. Only ever
/// dereferenced on that queue (or on main before the first enqueue).
struct GhosttySurfaceRef: @unchecked Sendable, Equatable {
    let raw: ghostty_surface_t
}

/// What libghostty holds as the surface's userdata: a retained box with a weak
/// pointer to the view, so a callback that races teardown finds nil instead of
/// a freed view. Released only after `ghostty_surface_free` has returned.
final class TerminalSurfaceBridge: @unchecked Sendable {
    /// Main-thread reads only.
    weak var view: TerminalSurfaceView?

    static func from(bits: Int) -> TerminalSurfaceBridge? {
        guard bits != 0, let ptr = UnsafeMutableRawPointer(bitPattern: bits) else { return nil }
        return Unmanaged<TerminalSurfaceBridge>.fromOpaque(ptr).takeUnretainedValue()
    }
}

/// A UIView hosting one libghostty surface in MANUAL I/O mode (th-a33f6a) — the
/// iOS port of the Mac's `TerminalSurfaceView`. Output bytes come from the
/// engine (`feed`); typed bytes leave through `onInput` as `flow.input`.
///
/// Threading, which is where iOS differs from the Mac:
/// - Every libghostty call that touches the surface — `process_output`,
///   `set_size`, `render_now`, `read_text`, `text`, scroll, free — runs on one
///   serial queue. `process_output` can block on libghostty's renderer lock
///   (a main-thread call is how cmux's iOS client met the 0x8BADF00D watchdog),
///   and the header requires manual-IO embedders to serialize with it anyway.
/// - The renderer thread does not pump frames on iOS, so a display link calls
///   `ghostty_surface_render_now` (on the queue) whenever something changed.
@MainActor
final class TerminalSurfaceView: UIView, UIKeyInput {
    let sessionId: String
    private(set) var surface: GhosttySurfaceRef?
    private let queue: DispatchQueue
    private let bridge = TerminalSurfaceBridge()
    private var bridgeRetain: Unmanaged<TerminalSurfaceBridge>?

    /// Bytes the terminal should receive (keys, pastes, terminal replies) → `flow.input`.
    var onInput: ((Data) -> Void)?
    /// The grid changed (first measure → `flow.attach`, later → `flow.resize`).
    var onGrid: ((Int, Int) -> Void)?
    /// The first `flow.output` reached the VT parser: the snapshot fallback can go.
    var onLive: (() -> Void)?
    /// Where a tap starts typing, when that isn't the terminal itself.
    weak var writer: UIView?
    /// The Ctrl latch changed (the accessory bar shows it).
    var onCtrlLatch: ((Bool) -> Void)?

    private(set) var grid: (cols: Int, rows: Int)?
    private(set) var isLive = false
    /// The `flow.screen` text shown (and read to VoiceOver) until the first output.
    var snapshotText = "" {
        didSet { if !isLive { accessibilityLabel = snapshotText } }
    }

    var ctrlLatched = false {
        didSet { if ctrlLatched != oldValue { onCtrlLatch?(ctrlLatched) } }
    }

    private var displayLink: CADisplayLink?
    private var needsDraw = true
    private var renderInFlight = false
    private var lastSizePx: (w: UInt32, h: UInt32) = (0, 0)
    private var textRefreshPending = false
    private var dismantled = false
    private var pinchBase: Double = TerminalFont.defaultSize
    private var fontSize: Double

    // UITextInputTraits: a terminal wants every keystroke verbatim.
    var autocorrectionType: UITextAutocorrectionType = .no
    var autocapitalizationType: UITextAutocapitalizationType = .none
    var spellCheckingType: UITextSpellCheckingType = .no
    var smartQuotesType: UITextSmartQuotesType = .no
    var smartDashesType: UITextSmartDashesType = .no
    var smartInsertDeleteType: UITextSmartInsertDeleteType = .no
    var keyboardAppearance: UIKeyboardAppearance = .dark
    var returnKeyType: UIReturnKeyType = .default
    var textContentType: UITextContentType? = nil

    override class var layerClass: AnyClass { CAMetalLayer.self }

    init(sessionId: String) {
        self.sessionId = sessionId
        queue = DispatchQueue(label: "ai.smoo.smoothflow.terminal.\(sessionId)", qos: .userInteractive)
        fontSize = TerminalSettings.load().size ?? TerminalFont.defaultSize
        super.init(frame: CGRect(x: 0, y: 0, width: 320, height: 240))
        backgroundColor = UIColor { traits in
            if traits.userInterfaceStyle == .dark {
                UIColor(red: 0x17 / 255, green: 0x15 / 255, blue: 0x13 / 255, alpha: 1)
            } else {
                UIColor(red: 0xF5 / 255, green: 0xF2 / 255, blue: 0xEC / 255, alpha: 1)
            }
        }
        isOpaque = true
        if let metal = layer as? CAMetalLayer {
            metal.pixelFormat = .bgra8Unorm
            metal.isOpaque = true
            metal.framebufferOnly = false
        }
        isAccessibilityElement = true
        accessibilityTraits = [.staticText, .allowsDirectInteraction]
        accessibilityIdentifier = "session.terminal.screen"
        accessibilityValue = "snapshot"
        bridge.view = self
        syncColorScheme()
        createSurface()
        installGestures()
        registerForTraitChanges([UITraitDisplayScale.self]) { (view: TerminalSurfaceView, _: UITraitCollection) in
            view.syncSize(force: true)
        }
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: TerminalSurfaceView, _: UITraitCollection) in
            view.syncColorScheme()
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    private func createSurface() {
        guard let app = GhosttyRuntime.shared.app else { return }
        let retained = Unmanaged.passRetained(bridge)
        var cfg = ghostty_surface_config_new()
        cfg.platform_tag = GHOSTTY_PLATFORM_IOS
        cfg.platform = ghostty_platform_u(ios: ghostty_platform_ios_s(uiview: Unmanaged.passUnretained(self).toOpaque()))
        cfg.userdata = retained.toOpaque()
        cfg.scale_factor = Double(traitCollection.displayScale > 0 ? traitCollection.displayScale : 3)
        cfg.font_size = Float(fontSize)
        cfg.context = GHOSTTY_SURFACE_CONTEXT_WINDOW
        cfg.io_mode = GHOSTTY_SURFACE_IO_MANUAL
        cfg.io_write_userdata = retained.toOpaque()
        cfg.io_write_cb = { userdata, bytes, len in
            // libghostty's reply to the byte stream (DA/DSR answers, focus
            // reports) or an encoded paste — on the surface queue. The session's
            // real terminal is this surface, so the engine must get these.
            guard let userdata, let bytes, len > 0 else { return }
            let bits = Int(bitPattern: userdata)
            let data = Data(bytes: bytes, count: Int(len))
            DispatchQueue.main.async {
                MainActor.assumeIsolated { TerminalSurfaceBridge.from(bits: bits)?.view?.onInput?(data) }
            }
        }
        guard let raw = ghostty_surface_new(app, &cfg) else {
            retained.release()
            return
        }
        surface = GhosttySurfaceRef(raw: raw)
        bridgeRetain = retained
    }

    /// Stop rendering and free the surface on its queue, after every queued
    /// call that captured it (delayed ones go through `later`). The view is kept alive until the free returns
    /// (libghostty presents into its layer) and then released on main.
    func dismantle() {
        guard !dismantled else { return }
        dismantled = true
        stopDisplayLink()
        guard let surface else { return }
        self.surface = nil
        let retain = bridgeRetain
        bridgeRetain = nil
        // Held here (not captured by the queue block) so the view's last release
        // always happens on main, never on the surface queue.
        let token = ObjectIdentifier(self)
        Self.retiring[token] = self
        queue.async {
            ghostty_surface_free(surface.raw)
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    retain?.release()
                    Self.retiring[token] = nil
                }
            }
        }
    }

    /// Views whose surface free is still queued.
    private static var retiring: [ObjectIdentifier: TerminalSurfaceView] = [:]

    // MARK: output in

    /// `flow.output` → the VT parser, in arrival order (the socket preserves it).
    func feed(_ data: Data) {
        guard let surface, !data.isEmpty, !dismantled else { return }
        queue.async { [weak self] in
            data.withUnsafeBytes { raw in
                guard let base = raw.bindMemory(to: CChar.self).baseAddress else { return }
                ghostty_surface_process_output(surface.raw, base, UInt(raw.count))
            }
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.outputApplied() } }
        }
    }

    private func outputApplied() {
        needsDraw = true
        if !isLive {
            isLive = true
            accessibilityValue = "live"
            onLive?()
        }
        scheduleTextRefresh()
    }

    /// The visible screen as text, for VoiceOver (and the UI tests). Throttled,
    /// and read on the queue — `read_text` takes the same lock as `process_output`.
    private func scheduleTextRefresh() {
        guard !textRefreshPending, surface != nil else { return }
        textRefreshPending = true
        later(.milliseconds(300)) { [weak self] surface in
            let text = Self.viewportText(surface)
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.textRefreshPending = false
                    if let text, !self.dismantled { self.accessibilityLabel = text }
                }
            }
        }
    }

    /// Work on the surface after a wait. It waits on main and only then joins the queue, if
    /// there still is a surface: a wait on the queue itself comes out behind the free.
    private func later(_ wait: DispatchTimeInterval, _ work: @escaping @Sendable (GhosttySurfaceRef) -> Void) {
        DispatchQueue.main.asyncAfter(deadline: .now() + wait) { [weak self] in
            MainActor.assumeIsolated {
                guard let self, let surface = self.surface else { return }
                self.queue.async { work(surface) }
            }
        }
    }

    /// Queue-only. The viewport's text, or nil if libghostty could not read it.
    nonisolated static func viewportText(_ surface: GhosttySurfaceRef) -> String? {
        let topLeft = ghostty_point_s(tag: GHOSTTY_POINT_VIEWPORT, coord: GHOSTTY_POINT_COORD_TOP_LEFT, x: 0, y: 0)
        let bottomRight = ghostty_point_s(tag: GHOSTTY_POINT_VIEWPORT, coord: GHOSTTY_POINT_COORD_BOTTOM_RIGHT, x: 0, y: 0)
        let selection = ghostty_selection_s(top_left: topLeft, bottom_right: bottomRight, rectangle: false)
        var text = ghostty_text_s()
        guard ghostty_surface_read_text(surface.raw, selection, &text) else { return nil }
        defer { ghostty_surface_free_text(surface.raw, &text) }
        guard let ptr = text.text, text.text_len > 0 else { return "" }
        return String(decoding: Data(bytes: ptr, count: Int(text.text_len)), as: UTF8.self)
    }

    // MARK: rendering

    func setNeedsTerminalDraw() { needsDraw = true }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil, !dismantled {
            syncColorScheme()
            startDisplayLink()
            syncSize(force: true)
        } else {
            stopDisplayLink()
        }
    }

    private func syncColorScheme() {
        guard !dismantled else { return }
        // View traits carry SwiftUI `.preferredColorScheme` overrides as well as system changes.
        let style = traitCollection.userInterfaceStyle != .unspecified
            ? traitCollection.userInterfaceStyle
            : (window?.traitCollection.userInterfaceStyle ?? .unspecified)
        guard style != .unspecified else { return }
        let dark = style == .dark
        keyboardAppearance = dark ? .dark : .light
        GhosttyRuntime.shared.setColorScheme(dark: dark)
        needsDraw = true
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        fitDrawing()
        syncSize()
    }

    /// libghostty draws into a layer it adds to ours, and leaves its size to us:
    /// without one the terminal runs and nothing of it is seen.
    private func fitDrawing() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for drawing in layer.sublayers ?? [] where drawing.frame != layer.bounds || drawing.contentsScale != screenScale {
            drawing.frame = layer.bounds
            drawing.contentsScale = screenScale
        }
        CATransaction.commit()
    }


    private func startDisplayLink() {
        guard displayLink == nil else { return }
        let link = CADisplayLink(target: DisplayLinkTarget(self), selector: #selector(DisplayLinkTarget.tick))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 30, maximum: 120, preferred: 120)
        link.add(to: .main, forMode: .common)
        displayLink = link
        needsDraw = true
    }

    private func stopDisplayLink() {
        displayLink?.invalidate()
        displayLink = nil
    }

    /// One frame at most in flight: a render queued behind output keeps the
    /// terminal at the display's rate without flooding the queue.
    fileprivate func displayTick() {
        guard needsDraw, !renderInFlight, let surface, !dismantled, window != nil else { return }
        // A backgrounded render_now can stall acquiring a frame from the GPU and
        // wedge the queue behind it (cmux); the next foreground tick catches up.
        guard UIApplication.shared.applicationState != .background else { return }
        needsDraw = false
        renderInFlight = true
        queue.async { [weak self] in
            ghostty_surface_render_now(surface.raw)
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.renderInFlight = false } }
        }
    }

    private var screenScale: CGFloat {
        let s = window?.windowScene?.screen.scale ?? traitCollection.displayScale
        return s > 0 ? s : 2
    }

    private func syncSize(force: Bool = false) {
        guard let surface, !dismantled, bounds.width > 1, bounds.height > 1 else { return }
        let scale = screenScale
        let w = UInt32((bounds.width * scale).rounded(.down))
        let h = UInt32((bounds.height * scale).rounded(.down))
        guard force || w != lastSizePx.w || h != lastSizePx.h else { return }
        lastSizePx = (w, h)
        layer.contentsScale = scale
        fitDrawing()
        queue.async { [weak self] in
            ghostty_surface_set_content_scale(surface.raw, Double(scale), Double(scale))
            ghostty_surface_set_size(surface.raw, w, h)
            let s = ghostty_surface_size(surface.raw)
            let cols = Int(s.columns), rows = Int(s.rows)
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.gridMeasured(cols: cols, rows: rows) } }
        }
        // libghostty may settle the grid a beat later (the Mac saw stale reads);
        // re-read once so a real change always reaches the engine.
        later(.milliseconds(150)) { [weak self] surface in
            let s = ghostty_surface_size(surface.raw)
            let cols = Int(s.columns), rows = Int(s.rows)
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.gridMeasured(cols: cols, rows: rows) } }
        }
    }

    private func gridMeasured(cols: Int, rows: Int) {
        needsDraw = true
        guard !dismantled, cols > 0, rows > 0 else { return }
        if let grid, grid.cols == cols, grid.rows == rows { return }
        grid = (cols, rows)
        onGrid?(cols, rows)
    }

    // MARK: keyboard (UIKeyInput)

    override var canBecomeFirstResponder: Bool { true }

    override func becomeFirstResponder() -> Bool {
        let ok = super.becomeFirstResponder()
        if ok { setFocus(true) }
        return ok
    }

    override func resignFirstResponder() -> Bool {
        let ok = super.resignFirstResponder()
        if ok { setFocus(false) }
        return ok
    }

    private func setFocus(_ focused: Bool) {
        GhosttyRuntime.shared.setFocus(focused)
        guard let surface else { return }
        queue.async { ghostty_surface_set_focus(surface.raw, focused) }
    }

    var hasText: Bool { true }

    func insertText(_ text: String) {
        var mods: TerminalKeyEncoder.Mods = []
        if ctrlLatched {
            mods.insert(.ctrl)
            ctrlLatched = false
        }
        send(TerminalKeyEncoder.encode(text: text, mods: mods))
    }

    func deleteBackward() {
        ctrlLatched = false
        send(TerminalKeyEncoder.encode(.backspace))
    }

    /// An accessory-bar key.
    func press(_ key: TerminalAccessoryKey) {
        if key == .ctrl {
            ctrlLatched.toggle()
            return
        }
        ctrlLatched = false
        if let bytes = key.bytes { send(bytes) }
    }

    private func send(_ data: Data) {
        guard !data.isEmpty else { return }
        onInput?(data)
        // A keystroke snaps the viewport back to the live bottom (scroll-to-bottom = keystroke).
        needsDraw = true
    }

    /// Paste goes through libghostty so bracketed paste follows the terminal's
    /// mode; the encoded bytes come back out of io_write.
    func pasteText(_ text: String) {
        guard let surface, !text.isEmpty else { return }
        queue.async { text.withCString { ghostty_surface_text(surface.raw, $0, UInt(text.utf8.count)) } }
    }

    /// Text written elsewhere, then Return. Nothing written is just Return.
    func write(_ text: String) {
        ctrlLatched = false
        guard let surface, !text.isEmpty else { return send(TerminalKeyEncoder.encode(.enter)) }
        queue.async {
            text.withCString { ghostty_surface_text(surface.raw, $0, UInt(text.utf8.count)) }
            // The text leaves through io_write. Programs take a Return that comes
            // together with it for a line break in what was pasted.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in
                self?.send(TerminalKeyEncoder.encode(.enter))
            }
        }
    }

    override func paste(_ sender: Any?) {
        if let text = UIPasteboard.general.string { pasteText(text) }
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(paste(_:)) { return UIPasteboard.general.hasStrings }
        return super.canPerformAction(action, withSender: sender)
    }

    func completeClipboardRead(text: String, stateBits: Int) {
        guard let surface else { return }
        queue.async {
            let state = UnsafeMutableRawPointer(bitPattern: stateBits)
            text.withCString { ghostty_surface_complete_clipboard_request(surface.raw, $0, state, false) }
        }
    }

    // MARK: hardware keyboard

    /// Keys a hardware keyboard sends that never reach `insertText`: arrows,
    /// Esc, navigation, F-keys, and Ctrl/Alt chords. Priority over the system
    /// so Tab and the arrows don't move UIKit focus instead.
    override var keyCommands: [UIKeyCommand]? {
        var commands: [UIKeyCommand] = []
        for (input, _) in Self.specialInputs {
            for mods in [UIKeyModifierFlags(), .shift, .alternate, .control, [.shift, .control], [.shift, .alternate]] {
                commands.append(UIKeyCommand(input: input, modifierFlags: mods, action: #selector(hardwareKey(_:))))
            }
        }
        for ch in "abcdefghijklmnopqrstuvwxyz[]\\ 234567-/" {
            commands.append(UIKeyCommand(input: String(ch), modifierFlags: .control, action: #selector(hardwareKey(_:))))
            commands.append(UIKeyCommand(input: String(ch), modifierFlags: .alternate, action: #selector(hardwareKey(_:))))
        }
        commands.append(UIKeyCommand(input: "v", modifierFlags: .command, action: #selector(paste(_:))))
        for c in commands { c.wantsPriorityOverSystemBehavior = true }
        return commands
    }

    static let specialInputs: [(String, TerminalKeyEncoder.Special)] = [
        (UIKeyCommand.inputUpArrow, .up), (UIKeyCommand.inputDownArrow, .down),
        (UIKeyCommand.inputLeftArrow, .left), (UIKeyCommand.inputRightArrow, .right),
        (UIKeyCommand.inputHome, .home), (UIKeyCommand.inputEnd, .end),
        (UIKeyCommand.inputPageUp, .pageUp), (UIKeyCommand.inputPageDown, .pageDown),
        (UIKeyCommand.inputDelete, .delete), (UIKeyCommand.inputEscape, .escape), ("\t", .tab),
        (UIKeyCommand.f1, .f1), (UIKeyCommand.f2, .f2), (UIKeyCommand.f3, .f3), (UIKeyCommand.f4, .f4),
        (UIKeyCommand.f5, .f5), (UIKeyCommand.f6, .f6), (UIKeyCommand.f7, .f7), (UIKeyCommand.f8, .f8),
        (UIKeyCommand.f9, .f9), (UIKeyCommand.f10, .f10), (UIKeyCommand.f11, .f11), (UIKeyCommand.f12, .f12),
    ]

    @objc private func hardwareKey(_ command: UIKeyCommand) {
        guard let input = command.input else { return }
        let mods = Self.mods(command.modifierFlags)
        if let special = Self.specialInputs.first(where: { $0.0 == input })?.1 {
            send(TerminalKeyEncoder.encode(special, mods: mods))
        } else {
            send(TerminalKeyEncoder.encode(text: input, mods: mods))
        }
    }

    static func mods(_ flags: UIKeyModifierFlags) -> TerminalKeyEncoder.Mods {
        var m: TerminalKeyEncoder.Mods = []
        if flags.contains(.shift) { m.insert(.shift) }
        if flags.contains(.alternate) { m.insert(.alt) }
        if flags.contains(.control) { m.insert(.ctrl) }
        return m
    }

    // MARK: gestures: tap = keyboard, drag = scroll, pinch = font size

    private func installGestures() {
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped(_:))))
        let pan = UIPanGestureRecognizer(target: self, action: #selector(panned(_:)))
        pan.maximumNumberOfTouches = 1
        addGestureRecognizer(pan)
        addGestureRecognizer(UIPinchGestureRecognizer(target: self, action: #selector(pinched(_:))))
    }

    /// A program with buttons gets a click, and the keyboard only ever comes up:
    /// the key bar puts it away.
    @objc private func tapped(_ g: UITapGestureRecognizer) {
        if let surface, ghostty_surface_mouse_captured(surface.raw) {
            let p = g.location(in: self)
            let x = Double(p.x), y = Double(p.y)
            queue.async {
                ghostty_surface_mouse_pos(surface.raw, x, y, GHOSTTY_MODS_NONE)
                _ = ghostty_surface_mouse_button(surface.raw, GHOSTTY_MOUSE_PRESS, GHOSTTY_MOUSE_LEFT, GHOSTTY_MODS_NONE)
                _ = ghostty_surface_mouse_button(surface.raw, GHOSTTY_MOUSE_RELEASE, GHOSTTY_MOUSE_LEFT, GHOSTTY_MODS_NONE)
            }
            let typing = writer ?? self
            if !typing.isFirstResponder { _ = typing.becomeFirstResponder() }
            return
        }
        let typing = writer ?? self
        if typing.isFirstResponder { _ = typing.resignFirstResponder() } else { _ = typing.becomeFirstResponder() }
    }

    /// A drag scrolls like a trackpad: libghostty scrolls its scrollback, or —
    /// when the program asked for mouse reporting (tmux `mouse on`) — encodes
    /// wheel events that come back out as `flow.input`.
    @objc private func panned(_ g: UIPanGestureRecognizer) {
        guard let surface else { return }
        let dy = g.translation(in: self).y
        g.setTranslation(.zero, in: self)
        let p = g.location(in: self)
        let x = Double(p.x), y = Double(p.y), delta = Double(dy)
        queue.async {
            ghostty_surface_mouse_pos(surface.raw, x, y, GHOSTTY_MODS_NONE)
            // Bit 0 = precise (pixel) deltas, as a trackpad reports them.
            ghostty_surface_mouse_scroll(surface.raw, 0, delta, 1)
        }
        needsDraw = true
    }

    @objc private func pinched(_ g: UIPinchGestureRecognizer) {
        switch g.state {
        case .began:
            pinchBase = fontSize
        case .changed, .ended:
            let next = TerminalFont.clamp((pinchBase * Double(g.scale) * 2).rounded() / 2)
            if next != fontSize { setFontSize(next) }
            if g.state == .ended { TerminalSettings(size: fontSize).save() }
        default:
            break
        }
    }

    func setFontSize(_ size: Double) {
        guard let surface else { return }
        fontSize = size
        let action = "set_font_size:\(size)"
        queue.async { action.withCString { _ = ghostty_surface_binding_action(surface.raw, $0, UInt(action.utf8.count)) } }
        syncSize(force: true)
    }
}

/// CADisplayLink retains its target; this breaks the cycle with the view.
private final class DisplayLinkTarget: NSObject {
    weak var view: TerminalSurfaceView?
    init(_ view: TerminalSurfaceView) { self.view = view }

    @MainActor @objc func tick() { view?.displayTick() }
}
