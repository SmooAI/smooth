import AppKit
import GhosttyKit

/// One `ghostty_app_t` for the process. Surfaces are created in MANUAL I/O
/// mode: ghostty spawns nothing and owns no PTY — the engine's `flow.output`
/// bytes go in through `ghostty_surface_process_output`, and what the user
/// types comes back out of the io_write callback as `flow.input`.
@MainActor
final class GhosttyRuntime {
    static let shared = GhosttyRuntime()

    private(set) var app: ghostty_app_t?
    private(set) var config: ghostty_config_t?
    private var tickScheduled = false

    /// Set by the surface view registry so action callbacks can find their view.
    private init() {
        // Themes (`theme = …` in the user's config) resolve under the
        // resources dir libghostty is told about — Ghostty.app sets it for
        // itself; without it a theme silently never applies (th-bcd819).
        TerminalFont.exportResourcesDir()
        // ghostty_init reads argv for CLI actions; we have none.
        var argv: [UnsafeMutablePointer<CChar>?] = [strdup("smoothflow"), nil]
        defer { free(argv[0]) }
        argv.withUnsafeMutableBufferPointer { buf in
            _ = ghostty_init(UInt(buf.count - 1), buf.baseAddress)
        }

        guard let cfg = Self.buildConfig() else { return }
        config = cfg

        var rt = ghostty_runtime_config_s()
        rt.userdata = Unmanaged.passUnretained(self).toOpaque()
        rt.supports_selection_clipboard = false
        rt.wakeup_cb = { userdata in
            guard let userdata else { return }
            let me = Unmanaged<GhosttyRuntime>.fromOpaque(userdata).takeUnretainedValue()
            DispatchQueue.main.async { me.tick() }
        }
        rt.action_cb = { app, target, action in
            // Ghostty raises actions from its renderer/IO threads too (a full
            // redraw from the real engine does it on the first attach); the
            // mock never tripped this. Off-main, hop for anything that touches
            // a view and acknowledge the rest — `assumeIsolated` there is a trap.
            if Thread.isMainThread {
                return MainActor.assumeIsolated { GhosttyRuntime.handleAction(app: app, target: target, action: action) }
            }
            return GhosttyRuntime.handleActionOffMain(target: target, action: action)
        }
        rt.read_clipboard_cb = { userdata, _, state in
            // Usually the app tick (main), but the same renderer/IO threads that
            // raise actions can reach here — `assumeIsolated` off-main is the
            // SIGTRAP in the 2026-09-08 crash report. Hop instead of asserting.
            GhosttyRuntime.onMain { GhosttyRuntime.completeClipboardRead(surfaceUserdata: userdata, state: state) }
            return true
        }
        rt.confirm_read_clipboard_cb = { userdata, _, state, _ in
            GhosttyRuntime.onMain { GhosttyRuntime.completeClipboardRead(surfaceUserdata: userdata, state: state) }
        }
        rt.write_clipboard_cb = { _, _, contents, count, _ in
            guard let contents, count > 0 else { return }
            for i in 0..<Int(count) {
                let c = contents[i]
                guard let mime = c.mime, let data = c.data, String(cString: mime).hasPrefix("text/plain") else { continue }
                let s = String(cString: data)
                DispatchQueue.main.async {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(s, forType: .string)
                }
                return
            }
        }
        rt.close_surface_cb = { _, _ in }
        app = ghostty_app_new(&rt, cfg)
        if let app { ghostty_app_set_color_scheme(app, Self.isDark ? GHOSTTY_COLOR_SCHEME_DARK : GHOSTTY_COLOR_SCHEME_LIGHT) }
        appearance = NSApp?.observe(\.effectiveAppearance) { [weak self] _, _ in
            DispatchQueue.main.async { self?.appearanceChanged() }
        }
    }

    private var appearance: NSKeyValueObservation?
    private var wasDark = GhosttyRuntime.isDark

    private static var isDark: Bool { NSApp?.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) != .aqua }

    /// Light or dark: our own colours change with the config, a user's
    /// `theme = light:…,dark:…` with the colour scheme.
    private func appearanceChanged() {
        guard let app, wasDark != Self.isDark else { return }
        wasDark = Self.isDark
        ghostty_app_set_color_scheme(app, wasDark ? GHOSTTY_COLOR_SCHEME_DARK : GHOSTTY_COLOR_SCHEME_LIGHT)
        reloadConfig()
    }

    /// The user's own ~/.config/ghostty config applies (their colours and font
    /// if they set any, else the app's), then our overrides: no shell integration (no PTY of
    /// ours to integrate with), padding, and the terminal font (th-bcd819 —
    /// see `TerminalFont` for the precedence).
    private static func buildConfig() -> ghostty_config_t? {
        guard let cfg = ghostty_config_new() else { return nil }
        ghostty_config_load_default_files(cfg)
        let colors = TerminalFont.userPicksColors() ? "" : TerminalFont.colorOverrides(isDark ? Theme.terminalDark : Theme.terminalLight)
        let overrides = baseOverrides + colors + TerminalFont.overrides(settings: TerminalSettings.load(), userKeys: TerminalFont.readUserConfigKeys())
        overrides.withCString { ov in "smoothflow".withCString { src in ghostty_config_load_string(cfg, ov, UInt(overrides.utf8.count), src) } }
        ghostty_config_finalize(cfg)
        return cfg
    }

    /// `confirm-close-surface = false` stays OFF deliberately: libghostty does
    /// not know these panes are views over engine-owned sessions, so its
    /// generic "close this surface?" would be both wrong and unskippable.
    /// SmoothFlow asks its own question — see `PaneClose.decide` and
    /// `CenterViewController.closeFocusedPane` (th-27baa4).
    static let baseOverrides = "shell-integration = none\nconfirm-close-surface = false\nwindow-padding-x = 6\nwindow-padding-y = 4\n"

    /// Settings ▸ Terminal changed: rebuild the config and push it to every
    /// open surface (ghostty re-shapes with the new font in place).
    func reloadConfig() {
        guard let app, let cfg = Self.buildConfig() else { return }
        ghostty_app_update_config(app, cfg)
        if let old = config { ghostty_config_free(old) }
        config = cfg
    }

    func tick() {
        guard let app else { return }
        ghostty_app_tick(app)
    }

    func setFocus(_ focused: Bool) {
        guard let app else { return }
        ghostty_app_set_focus(app, focused)
    }

    private static func completeClipboardRead(surfaceUserdata: UnsafeMutableRawPointer?, state: UnsafeMutableRawPointer?) {
        guard let surfaceUserdata else { return }
        let view = Unmanaged<TerminalSurfaceView>.fromOpaque(surfaceUserdata).takeUnretainedValue()
        guard let surface = view.surface else { return }
        let text = NSPasteboard.general.string(forType: .string) ?? ""
        text.withCString { ghostty_surface_complete_clipboard_request(surface, $0, state, false) }
    }

    /// The subset of `handleAction` that is safe from a ghostty background
    /// thread: copy what the action carries, then dispatch to the main actor.
    /// Run `body` on the main actor: inline when already there, else async.
    nonisolated static func onMain(_ body: @escaping @MainActor () -> Void) {
        if Thread.isMainThread {
            MainActor.assumeIsolated(body)
        } else {
            DispatchQueue.main.async { body() }
        }
    }

    /// Find and links (SMOODEV-4266). The search runs on its own thread, so
    /// these arrive on either side: copy what the action carries, then hop.
    /// Nil means the action is not one of these.
    nonisolated private static func handleFindOrLink(view: TerminalSurfaceView, action: ghostty_action_s) -> Bool? {
        switch action.tag {
        case GHOSTTY_ACTION_START_SEARCH:
            let needle = action.action.start_search.needle.map { String(cString: $0) }
            onMain { view.startFind(needle: needle) }
            return true
        case GHOSTTY_ACTION_END_SEARCH:
            onMain { view.endFind() }
            return true
        case GHOSTTY_ACTION_SEARCH_TOTAL:
            let total = Int(action.action.search_total.total)
            onMain { view.findTotalChanged(total) }
            return true
        case GHOSTTY_ACTION_SEARCH_SELECTED:
            let selected = Int(action.action.search_selected.selected)
            onMain { view.findSelectedChanged(selected) }
            return true
        case GHOSTTY_ACTION_OPEN_URL:
            // True even for a refused link: false makes libghostty open it itself.
            let link = action.action.open_url
            guard let url = link.url else { return true }
            let text = String(decoding: UnsafeBufferPointer(start: UnsafeRawPointer(url).assumingMemoryBound(to: UInt8.self), count: Int(link.len)), as: UTF8.self)
            onMain { view.openLink(text) }
            return true
        case GHOSTTY_ACTION_MOUSE_OVER_LINK:
            let link = action.action.mouse_over_link
            let text = link.url.flatMap { url in
                link.len > 0 ? String(decoding: UnsafeBufferPointer(start: UnsafeRawPointer(url).assumingMemoryBound(to: UInt8.self), count: Int(link.len)), as: UTF8.self) : nil
            }
            onMain { view.showHoveredLink(text) }
            return true
        default:
            return nil
        }
    }

    nonisolated private static func handleActionOffMain(target: ghostty_target_s, action: ghostty_action_s) -> Bool {
        guard target.tag == GHOSTTY_TARGET_SURFACE, let surface = target.target.surface,
              let ud = ghostty_surface_userdata(surface) else { return false }
        let view = Unmanaged<TerminalSurfaceView>.fromOpaque(ud).takeUnretainedValue()
        if let handled = handleFindOrLink(view: view, action: action) { return handled }
        switch action.tag {
        case GHOSTTY_ACTION_SET_TITLE, GHOSTTY_ACTION_SET_TAB_TITLE:
            guard let t = action.action.set_title.title else { return true }
            let title = String(cString: t)
            DispatchQueue.main.async { view.onTitle?(title) }
            return true
        case GHOSTTY_ACTION_MOUSE_SHAPE:
            let shape = action.action.mouse_shape
            DispatchQueue.main.async { view.setMouseShape(shape) }
            return true
        case GHOSTTY_ACTION_RING_BELL:
            DispatchQueue.main.async { NSSound.beep() }
            return true
        case GHOSTTY_ACTION_CELL_SIZE:
            DispatchQueue.main.async { view.cellSizeChanged() }
            return true
        case GHOSTTY_ACTION_PWD:
            guard let p = action.action.pwd.pwd else { return true }
            let pwd = String(cString: p)
            DispatchQueue.main.async { view.pwdChanged(pwd) }
            return true
        case GHOSTTY_ACTION_RENDER, GHOSTTY_ACTION_MOUSE_VISIBILITY,
             GHOSTTY_ACTION_COLOR_CHANGE, GHOSTTY_ACTION_SCROLLBAR, GHOSTTY_ACTION_RENDERER_HEALTH,
             GHOSTTY_ACTION_PROGRESS_REPORT, GHOSTTY_ACTION_SELECTION_CHANGED:
            return true
        default:
            return false
        }
    }

    private static func handleAction(app: ghostty_app_t?, target: ghostty_target_s, action: ghostty_action_s) -> Bool {
        guard target.tag == GHOSTTY_TARGET_SURFACE, let surface = target.target.surface,
              let ud = ghostty_surface_userdata(surface) else { return false }
        let view = Unmanaged<TerminalSurfaceView>.fromOpaque(ud).takeUnretainedValue()
        if let handled = handleFindOrLink(view: view, action: action) { return handled }
        switch action.tag {
        case GHOSTTY_ACTION_SET_TITLE, GHOSTTY_ACTION_SET_TAB_TITLE:
            if let t = action.action.set_title.title { view.onTitle?(String(cString: t)) }
            return true
        case GHOSTTY_ACTION_MOUSE_SHAPE:
            view.setMouseShape(action.action.mouse_shape)
            return true
        case GHOSTTY_ACTION_RING_BELL:
            NSSound.beep()
            return true
        case GHOSTTY_ACTION_CELL_SIZE:
            view.cellSizeChanged()
            return true
        case GHOSTTY_ACTION_PWD:
            if let p = action.action.pwd.pwd { view.pwdChanged(String(cString: p)) }
            return true
        case GHOSTTY_ACTION_RENDER, GHOSTTY_ACTION_MOUSE_VISIBILITY,
             GHOSTTY_ACTION_COLOR_CHANGE, GHOSTTY_ACTION_SCROLLBAR, GHOSTTY_ACTION_RENDERER_HEALTH,
             GHOSTTY_ACTION_PROGRESS_REPORT, GHOSTTY_ACTION_SELECTION_CHANGED:
            return true
        default:
            return false
        }
    }
}
