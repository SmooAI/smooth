import AppKit
import Carbon.HIToolbox
import GhosttyKit

/// An NSView hosting one libghostty surface in MANUAL I/O mode. Output bytes
/// come from the engine (`feed`), typed bytes leave through `onInput`.
/// Forwards keys / text / IME / mouse / scroll / resize / focus / content scale.
final class TerminalSurfaceView: NSView, NSTextInputClient {
    let sessionId: String
    private(set) var surface: ghostty_surface_t?

    /// Bytes the user typed (already terminal-encoded by ghostty) → `flow.input`.
    var onInput: ((Data) -> Void)?
    /// Grid size changed → `flow.resize`.
    var onResize: ((Int, Int) -> Void)?
    var onTitle: ((String) -> Void)?
    var onFocus: ((Bool) -> Void)?
    /// The pane hosting this surface wants to know it took focus. Set (not
    /// chained) by each host, so moving a surface between panes and tabs
    /// never stacks handlers (SMOODEV-4127).
    var onHostFocus: (() -> Void)?
    /// The directory the program in the terminal announced (OSC 7 →
    /// `GHOSTTY_ACTION_PWD`). A hint only: the engine's tmux read is the
    /// source of truth for where a split opens (SMOODEV-4111).
    private(set) var reportedPwd: String?
    var onPwd: ((String) -> Void)?

    /// App shortcuts win over the terminal (SMOODEV-4111). Menu key
    /// equivalents already run before `keyDown`; this catches a chord that
    /// reaches the surface anyway (a hidden or rebuilt menu) so it is never
    /// fed to Ghostty — whose ⌘⇧↑/↓ is jump_to_prompt — instead of splitting.
    /// Returns true when the app took the key.
    static var appShortcut: ((NSEvent) -> Bool)?

    private var markedText = NSMutableAttributedString()
    private var keyText: [String]?
    private var lastGrid: (cols: Int, rows: Int) = (0, 0)
    private var trackingArea: NSTrackingArea?
    private var cursorShape: NSCursor = .iBeam
    /// Screen-change observers for the current window (th-b9e6df).
    private var screenObservers: [NSObjectProtocol] = []

    /// The session's host answers terminal queries itself (a `pty` session),
    /// so this surface only mirrors: libghostty's own answers to DA, DSR and
    /// the like are suppressed instead of being typed back as `flow.input`.
    let mirrorsReplies: Bool

    init(sessionId: String, mirrorsReplies: Bool = false) {
        self.sessionId = sessionId
        self.mirrorsReplies = mirrorsReplies
        super.init(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        wantsLayer = true
        layerContentsRedrawPolicy = .duringViewResize
        registerForDraggedTypes(TerminalPaste.droppable)
        createSurface()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    deinit {
        screenObservers.forEach(NotificationCenter.default.removeObserver)
        if let surface { ghostty_surface_free(surface) }
    }

    override func makeBackingLayer() -> CALayer {
        let layer = CAMetalLayer()
        layer.pixelFormat = .bgra8Unorm
        layer.isOpaque = true
        layer.framebufferOnly = false
        return layer
    }

    private func createSurface() {
        guard let app = GhosttyRuntime.shared.app else { return }
        var cfg = ghostty_surface_config_new()
        cfg.platform_tag = GHOSTTY_PLATFORM_MACOS
        cfg.platform.macos.nsview = Unmanaged.passUnretained(self).toOpaque()
        cfg.userdata = Unmanaged.passUnretained(self).toOpaque()
        cfg.scale_factor = Double(window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2)
        cfg.context = GHOSTTY_SURFACE_CONTEXT_WINDOW
        cfg.io_mode = Self.ioMode(mirrorsReplies: mirrorsReplies)
        cfg.io_write_userdata = Unmanaged.passUnretained(self).toOpaque()
        cfg.io_write_cb = { userdata, bytes, len in
            guard let userdata, let bytes, len > 0 else { return }
            let view = Unmanaged<TerminalSurfaceView>.fromOpaque(userdata).takeUnretainedValue()
            let data = Data(bytes: bytes, count: Int(len))
            // Called on ghostty's I/O thread; hop to main before touching the client.
            DispatchQueue.main.async { view.onInput?(data) }
        }
        surface = ghostty_surface_new(app, &cfg)
    }

    /// MANUAL: this surface is the session's only terminal and answers its
    /// queries. MANUAL_MIRROR: the engine's session host already did.
    static func ioMode(mirrorsReplies: Bool) -> ghostty_surface_io_mode_e {
        mirrorsReplies ? GHOSTTY_SURFACE_IO_MANUAL_MIRROR : GHOSTTY_SURFACE_IO_MANUAL
    }

    // MARK: output in

    /// `flow.output` → the VT parser. Main thread only (manual-IO contract).
    func feed(_ data: Data) {
        guard let surface, !data.isEmpty else { return }
        data.withUnsafeBytes { raw in
            guard let base = raw.bindMemory(to: CChar.self).baseAddress else { return }
            ghostty_surface_process_output(surface, base, UInt(raw.count))
        }
    }

    var gridSize: (cols: Int, rows: Int) {
        guard let surface else { return (80, 24) }
        let s = ghostty_surface_size(surface)
        return (Int(s.columns), Int(s.rows))
    }

    // MARK: geometry / focus

    override var acceptsFirstResponder: Bool { true }

    /// The window the screen observers and display id were set up for.
    private weak var observedWindow: NSWindow?

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // Moving between panes or tabs of the same window passes through
        // here (often twice); the display, scale and size have not changed,
        // so redoing them only costs the tab switch time (SMOODEV-4127).
        guard let window else { return }
        guard window !== observedWindow else {
            // Out of the window (another tab) while its screen changed.
            if window.backingScaleFactor != appliedScale { screenChanged() }
            return
        }
        observedWindow = window
        observeScreen()
        screenChanged()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        // Also sent on every re-parent; only a real scale change matters
        // here (a new screen is `observeScreen`'s job).
        guard let scale = window?.backingScaleFactor, scale != appliedScale else { return }
        screenChanged()
    }

    /// Undocking, plugging in a monitor, or changing a resolution moves the
    /// window to another screen (or changes this one). Ghostty's renderer is
    /// tied to a display through `set_display_id`, which this view never set,
    /// so after an undock the terminal kept its old size and stopped
    /// redrawing (th-b9e6df). Ghostty's own app re-sends the display id on
    /// every screen change; do the same, then re-apply scale and size.
    private func observeScreen() {
        screenObservers.forEach(NotificationCenter.default.removeObserver)
        screenObservers = []
        guard let window else { return }
        let nc = NotificationCenter.default
        let changed: (Notification) -> Void = { [weak self] _ in self?.screenChanged() }
        screenObservers.append(nc.addObserver(forName: NSWindow.didChangeScreenNotification, object: window, queue: .main, using: changed))
        screenObservers.append(nc.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main, using: changed))
    }

    private func screenChanged() {
        // Without a window there is no screen to fit; coming back to one does this.
        guard window != nil else { return }
        updateDisplayID()
        updateScale()
        updateSize(force: true)
    }

    private func updateDisplayID() {
        guard let surface,
              let id = window?.screen?.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { return }
        ghostty_surface_set_display_id(surface, id.uint32Value)
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        updateSize()
    }

    override func layout() {
        super.layout()
        updateSize()
    }

    /// The backing scale last pushed to Ghostty.
    private var appliedScale: CGFloat = 0

    private func updateScale() {
        guard let surface else { return }
        let scale = window?.backingScaleFactor ?? 2
        appliedScale = scale
        // Ghostty puts its own layer in place of ours, so this must not ask for
        // a kind of layer: one left at the old scale shows the text at twice or
        // half its size after undocking.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.contentsScale = scale
        CATransaction.commit()
        ghostty_surface_set_content_scale(surface, scale, scale)
    }

    /// The pixel size last pushed to Ghostty.
    private var appliedSize: (w: UInt32, h: UInt32) = (0, 0)

    private func updateSize(force: Bool = false) {
        guard let surface, bounds.width > 0, bounds.height > 0 else { return }
        let scale = window?.backingScaleFactor ?? 2
        let size = (w: UInt32(bounds.width * scale), h: UInt32(bounds.height * scale))
        // `layout()` runs on every pass of the window, a tab switch included;
        // an unchanged size needs no resize and no follow-up checks.
        guard force || size != appliedSize else { return }
        appliedSize = size
        ghostty_surface_set_size(surface, size.w, size.h)
        // Ghostty applies the size on its own thread, so the grid read right
        // here is still the OLD one (a window resize never reached the engine
        // as `flow.resize` — measured: cols stuck at the first attach). Check
        // now and again shortly after; only a real change is reported.
        reportGridIfChanged()
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(80)) { [weak self] in self?.reportGridIfChanged() }
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(300)) { [weak self] in self?.reportGridIfChanged() }
        // A display change can take longer than 300 ms to settle (the window
        // is re-laid out for the new screen); one late check catches it.
        DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(1)) { [weak self] in self?.reportGridIfChanged() }
    }

    /// Ghostty reports the terminal's working directory (OSC 7).
    func pwdChanged(_ pwd: String) {
        guard !pwd.isEmpty, pwd != reportedPwd else { return }
        reportedPwd = pwd
        onPwd?(pwd)
    }

    /// Ghostty reports a new cell size (font metrics after a scale change):
    /// the grid in cells may have changed even though the view's size did not.
    func cellSizeChanged() {
        reportGridIfChanged()
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(80)) { [weak self] in self?.reportGridIfChanged() }
    }

    private func reportGridIfChanged() {
        let g = gridSize
        if g != lastGrid, g.cols > 0, g.rows > 0 {
            lastGrid = g
            onResize?(g.cols, g.rows)
        }
    }

    override func becomeFirstResponder() -> Bool {
        let ok = super.becomeFirstResponder()
        if ok, let surface { ghostty_surface_set_focus(surface, true); onFocus?(true); onHostFocus?() }
        return ok
    }

    override func resignFirstResponder() -> Bool {
        let ok = super.resignFirstResponder()
        if ok, let surface { ghostty_surface_set_focus(surface, false); onFocus?(false) }
        return ok
    }

    override func updateTrackingAreas() {
        if let trackingArea { removeTrackingArea(trackingArea) }
        let ta = NSTrackingArea(rect: bounds, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(ta)
        trackingArea = ta
        super.updateTrackingAreas()
    }

    override func resetCursorRects() { addCursorRect(bounds, cursor: cursorShape) }

    func setMouseShape(_ shape: ghostty_action_mouse_shape_e) {
        switch shape {
        case GHOSTTY_MOUSE_SHAPE_TEXT: cursorShape = .iBeam
        case GHOSTTY_MOUSE_SHAPE_POINTER: cursorShape = .pointingHand
        case GHOSTTY_MOUSE_SHAPE_CROSSHAIR: cursorShape = .crosshair
        default: cursorShape = .arrow
        }
        window?.invalidateCursorRects(for: self)
    }

    // MARK: find (SMOODEV-4266)

    /// Nil while the find bar is closed.
    private(set) var findState: TerminalFindState?
    private var findBar: TerminalFindBar?
    private var pendingSearch: DispatchWorkItem?

    /// Open the find bar and take the keyboard. A needle (Ghostty's
    /// `search_selection`) replaces what the bar held and searches at once.
    func startFind(needle: String? = nil) {
        var state = findState ?? TerminalFindState()
        if let needle, !needle.isEmpty { state.needle = needle }
        let bar = findBar ?? makeFindBar()
        bar.isHidden = false
        setFindState(state)
        bar.show(state)
        bar.focusField()
        if needle?.isEmpty == false { runSearch(state.needle) }
    }

    /// Close the bar and end the search. The keyboard comes back here only if
    /// the bar had it, so a search ended from elsewhere moves no focus.
    func endFind() {
        guard findState != nil else { return }
        let barHadKeyboard = findBar.map { (window?.firstResponder as? NSView)?.isDescendant(of: $0) == true } ?? false
        pendingSearch?.cancel()
        pendingSearch = nil
        setFindState(nil)
        findBar?.isHidden = true
        bindingAction(TerminalFindState.searchAction(""))
        if barHadKeyboard { window?.makeFirstResponder(self) }
    }

    /// ⌘G / ⌘⇧G. With the bar closed they open it.
    func navigateFind(forward: Bool) {
        guard let state = findState else { return startFind() }
        // A needle still waiting out its debounce has to run first.
        if pendingSearch != nil { runSearch(state.needle) }
        bindingAction(TerminalFindState.navigateAction(forward: forward))
    }

    func findTotalChanged(_ raw: Int) {
        guard var s = findState else { return }
        s.total = TerminalFindState.reported(raw)
        setFindState(s)
    }

    func findSelectedChanged(_ raw: Int) {
        guard var s = findState else { return }
        s.selected = TerminalFindState.reported(raw)
        setFindState(s)
    }

    private func setFindState(_ state: TerminalFindState?) {
        findState = state
        if let state { findBar?.count.stringValue = state.countLabel }
    }

    private func makeFindBar() -> TerminalFindBar {
        let bar = TerminalFindBar()
        bar.onNeedle = { [weak self] in self?.needleEdited($0) }
        bar.onNavigate = { [weak self] in self?.navigateFind(forward: $0) }
        bar.onClose = { [weak self] in self?.endFind() }
        bar.onFocus = { [weak self] in self?.onHostFocus?() }
        bar.translatesAutoresizingMaskIntoConstraints = false
        addSubview(bar)
        NSLayoutConstraint.activate([
            bar.topAnchor.constraint(equalTo: topAnchor, constant: 8),
            bar.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
        ])
        findBar = bar
        return bar
    }

    func needleEdited(_ needle: String) {
        guard var s = findState else { return }
        s.needle = needle
        if needle.isEmpty {
            s.total = nil
            s.selected = nil
        }
        setFindState(s)
        pendingSearch?.cancel()
        pendingSearch = nil
        let delay = TerminalFindState.debounce(forNeedle: needle)
        guard delay > 0 else { return runSearch(needle) }
        let work = DispatchWorkItem { [weak self] in self?.runSearch(needle) }
        pendingSearch = work
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
    }

    private func runSearch(_ needle: String) {
        pendingSearch?.cancel()
        pendingSearch = nil
        bindingAction(TerminalFindState.searchAction(needle))
    }

    /// Run a libghostty keybind action by name.
    @discardableResult
    private func bindingAction(_ action: String) -> Bool {
        guard let surface else { return false }
        return action.withCString { ghostty_surface_binding_action(surface, $0, UInt(action.utf8.count)) }
    }

    // MARK: paste

    /// False for a session on another computer, which can't open a file here.
    var opensFilesHere: () -> Bool = { true }

    /// Edit ▸ Paste and ⌘V.
    @objc func paste(_ sender: Any?) { paste(from: .general) }

    func paste(from board: NSPasteboard, folder: URL = TerminalPaste.folder) {
        guard let surface else { return }
        guard let paths = TerminalPaste.paths(on: board, folder: folder) else {
            bindingAction("paste_from_clipboard")
            return
        }
        guard opensFilesHere() else { NSSound.beep(); return }
        type(paths)
    }

    /// As one paste, so a program can tell it from typing.
    private func type(_ text: String) {
        guard let surface else { return }
        text.withCString { ghostty_surface_text(surface, $0, UInt(text.utf8.count)) }
    }

    // MARK: files dropped here

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        opensFilesHere() && TerminalPaste.canDrop(sender.draggingPasteboard) && sender.draggingSourceOperationMask.contains(.copy) ? .copy : []
    }

    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool { drop(from: sender.draggingPasteboard) }

    func drop(from board: NSPasteboard, folder: URL = TerminalPaste.folder) -> Bool {
        guard surface != nil, opensFilesHere() else { return false }
        if let paths = TerminalPaste.paths(on: board, folder: folder) {
            type(paths)
        } else if !TerminalPaste.receive(from: board, in: folder, done: { [weak self] in self?.type($0) }) {
            return false
        }
        // What is typed next belongs behind it.
        window?.makeFirstResponder(self)
        NSApp.activate(ignoringOtherApps: true)
        return true
    }

    // MARK: links (SMOODEV-4266)

    /// Where a relative path resolves when the program never announced a
    /// directory (OSC 7): the session's worktree.
    var fallbackDirectory: (() -> String?)?
    private var linkLabel: NSTextField?

    /// What a resolved link does. Tests replace it so nothing really opens, and
    /// the app points it at `AppController.performLink` so a web link can go to
    /// a browser pane (SMOODEV-4270).
    var performLink: (TerminalLink.Target) -> Void = { TerminalLink.perform($0) }

    func openLink(_ raw: String) {
        performLink(TerminalLink.resolve(raw, cwd: reportedPwd ?? fallbackDirectory?()))
    }

    /// The link the pointer is over, while one is shown.
    var hoveredLink: String? { linkLabel?.isHidden == false ? linkLabel?.stringValue : nil }

    /// Show where a ⌘-click would go, at the surface's bottom left.
    func showHoveredLink(_ url: String?) {
        guard let url, !url.isEmpty else {
            linkLabel?.isHidden = true
            return
        }
        let label = linkLabel ?? makeLinkLabel()
        label.stringValue = url
        label.isHidden = false
    }

    private func makeLinkLabel() -> NSTextField {
        let label = NSTextField(labelWithString: "")
        label.font = Theme.monoNSFont(size: 11)
        label.textColor = Theme.muted
        label.drawsBackground = true
        label.backgroundColor = .windowBackgroundColor
        label.lineBreakMode = .byTruncatingMiddle
        label.setAccessibilityIdentifier("terminal.link")
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        label.translatesAutoresizingMaskIntoConstraints = false
        addSubview(label)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: leadingAnchor),
            label.bottomAnchor.constraint(equalTo: bottomAnchor),
            label.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor),
        ])
        linkLabel = label
        return label
    }

    // MARK: keyboard

    override func keyDown(with event: NSEvent) {
        guard let surface else { return }
        if event.modifierFlags.contains(.command), Self.appShortcut?(event) == true { return }
        keyText = []
        // Runs the input method: insertText / setMarkedText land below.
        interpretKeyEvents([event])
        let text = keyText?.joined() ?? ""
        keyText = nil

        var key = ghostty_input_key_s()
        key.action = event.isARepeat ? GHOSTTY_ACTION_REPEAT : GHOSTTY_ACTION_PRESS
        key.mods = Self.mods(event.modifierFlags)
        key.keycode = UInt32(event.keyCode)
        key.unshifted_codepoint = event.charactersIgnoringModifiers?.unicodeScalars.first?.value ?? 0
        key.composing = markedText.length > 0
        if !text.isEmpty {
            // The input method consumed shift/alt to produce `text`; ctrl/cmd stay.
            key.consumed_mods = ghostty_input_mods_e(key.mods.rawValue & (GHOSTTY_MODS_SHIFT.rawValue | GHOSTTY_MODS_ALT.rawValue))
            text.withCString { ptr in
                key.text = ptr
                _ = ghostty_surface_key(surface, key)
            }
        } else {
            _ = ghostty_surface_key(surface, key)
        }
    }

    override func keyUp(with event: NSEvent) {
        guard let surface else { return }
        var key = ghostty_input_key_s()
        key.action = GHOSTTY_ACTION_RELEASE
        key.mods = Self.mods(event.modifierFlags)
        key.keycode = UInt32(event.keyCode)
        key.unshifted_codepoint = event.charactersIgnoringModifiers?.unicodeScalars.first?.value ?? 0
        _ = ghostty_surface_key(surface, key)
    }

    override func flagsChanged(with event: NSEvent) {
        guard let surface else { return }
        let mods = Self.mods(event.modifierFlags)
        let pressed: Bool
        switch Int(event.keyCode) {
        case kVK_Shift, kVK_RightShift: pressed = event.modifierFlags.contains(.shift)
        case kVK_Control, kVK_RightControl: pressed = event.modifierFlags.contains(.control)
        case kVK_Option, kVK_RightOption: pressed = event.modifierFlags.contains(.option)
        case kVK_Command, kVK_RightCommand: pressed = event.modifierFlags.contains(.command)
        case kVK_CapsLock: pressed = event.modifierFlags.contains(.capsLock)
        default: return
        }
        var key = ghostty_input_key_s()
        key.action = pressed ? GHOSTTY_ACTION_PRESS : GHOSTTY_ACTION_RELEASE
        key.mods = mods
        key.keycode = UInt32(event.keyCode)
        _ = ghostty_surface_key(surface, key)
    }

    static func mods(_ flags: NSEvent.ModifierFlags) -> ghostty_input_mods_e {
        var m: UInt32 = 0
        if flags.contains(.shift) { m |= GHOSTTY_MODS_SHIFT.rawValue }
        if flags.contains(.control) { m |= GHOSTTY_MODS_CTRL.rawValue }
        if flags.contains(.option) { m |= GHOSTTY_MODS_ALT.rawValue }
        if flags.contains(.command) { m |= GHOSTTY_MODS_SUPER.rawValue }
        if flags.contains(.capsLock) { m |= GHOSTTY_MODS_CAPS.rawValue }
        return ghostty_input_mods_e(m)
    }

    // MARK: NSTextInputClient (IME + plain text)

    func insertText(_ string: Any, replacementRange: NSRange) {
        let s = (string as? NSAttributedString)?.string ?? (string as? String) ?? ""
        if markedText.length > 0 { markedText = NSMutableAttributedString(); surface.map { ghostty_surface_preedit($0, nil, 0) } }
        if keyText != nil {
            keyText?.append(s)
        } else if let surface, !s.isEmpty {
            // Text arriving outside keyDown (dictation, emoji picker).
            s.withCString { ghostty_surface_text(surface, $0, UInt(s.utf8.count)) }
        }
    }

    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        let s = (string as? NSAttributedString)?.string ?? (string as? String) ?? ""
        markedText = NSMutableAttributedString(string: s)
        guard let surface else { return }
        s.withCString { ghostty_surface_preedit(surface, $0, UInt(s.utf8.count)) }
    }

    func unmarkText() {
        markedText = NSMutableAttributedString()
        surface.map { ghostty_surface_preedit($0, nil, 0) }
    }

    func selectedRange() -> NSRange { NSRange(location: NSNotFound, length: 0) }
    func markedRange() -> NSRange { markedText.length > 0 ? NSRange(location: 0, length: markedText.length) : NSRange(location: NSNotFound, length: 0) }
    func hasMarkedText() -> Bool { markedText.length > 0 }
    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? { nil }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
    func characterIndex(for point: NSPoint) -> Int { 0 }

    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        guard let surface, let window else { return .zero }
        var x = 0.0, y = 0.0, w = 0.0, h = 0.0
        ghostty_surface_ime_point(surface, &x, &y, &w, &h)
        let local = NSRect(x: x, y: bounds.height - y - h, width: w, height: h)
        return window.convertToScreen(convert(local, to: nil))
    }

    override func doCommand(by selector: Selector) {
        // Arrow keys, delete, etc. reach ghostty via keyDown's keycode; nothing to do.
    }

    // MARK: mouse

    private func surfacePoint(_ event: NSEvent) -> NSPoint {
        let p = convert(event.locationInWindow, from: nil)
        return NSPoint(x: p.x, y: bounds.height - p.y)
    }

    private func button(_ event: NSEvent, _ state: ghostty_input_mouse_state_e) {
        guard let surface else { return }
        let b: ghostty_input_mouse_button_e = switch event.buttonNumber {
        case 0: GHOSTTY_MOUSE_LEFT
        case 1: GHOSTTY_MOUSE_RIGHT
        case 2: GHOSTTY_MOUSE_MIDDLE
        default: GHOSTTY_MOUSE_UNKNOWN
        }
        let p = surfacePoint(event)
        ghostty_surface_mouse_pos(surface, p.x, p.y, Self.mods(event.modifierFlags))
        _ = ghostty_surface_mouse_button(surface, state, b, Self.mods(event.modifierFlags))
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        button(event, GHOSTTY_MOUSE_PRESS)
    }
    override func mouseUp(with event: NSEvent) { button(event, GHOSTTY_MOUSE_RELEASE) }
    override func rightMouseDown(with event: NSEvent) { button(event, GHOSTTY_MOUSE_PRESS) }
    override func rightMouseUp(with event: NSEvent) { button(event, GHOSTTY_MOUSE_RELEASE) }
    override func otherMouseDown(with event: NSEvent) { button(event, GHOSTTY_MOUSE_PRESS) }
    override func otherMouseUp(with event: NSEvent) { button(event, GHOSTTY_MOUSE_RELEASE) }

    private func moved(_ event: NSEvent) {
        guard let surface else { return }
        let p = surfacePoint(event)
        ghostty_surface_mouse_pos(surface, p.x, p.y, Self.mods(event.modifierFlags))
    }

    override func mouseMoved(with event: NSEvent) { moved(event) }
    override func mouseDragged(with event: NSEvent) { moved(event) }
    override func rightMouseDragged(with event: NSEvent) { moved(event) }
    override func mouseExited(with event: NSEvent) {
        guard let surface else { return }
        ghostty_surface_mouse_pos(surface, -1, -1, Self.mods(event.modifierFlags))
    }

    override func scrollWheel(with event: NSEvent) {
        guard let surface else { return }
        var x = event.scrollingDeltaX
        var y = event.scrollingDeltaY
        var mods: Int32 = 0
        if event.hasPreciseScrollingDeltas {
            mods |= 1
        } else {
            // Legacy wheels report lines; ghostty wants pixels.
            x *= 10; y *= 10
        }
        let momentum: Int32 = switch event.momentumPhase {
        case .began: 1
        case .stationary: 2
        case .changed: 3
        case .ended: 4
        case .cancelled: 5
        case .mayBegin: 6
        default: 0
        }
        mods |= momentum << 1
        ghostty_surface_mouse_scroll(surface, x, y, ghostty_input_scroll_mods_t(mods))
    }

    // MARK: drawing

    override func updateLayer() {
        guard let surface else { return }
        ghostty_surface_draw(surface)
    }

    override var isOpaque: Bool { true }
}
