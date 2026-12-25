import Foundation
import GhosttyKit
import UIKit

/// One `ghostty_app_t` for the process (th-a33f6a) — the iOS port of the Mac
/// app's `apps/smoothflow/Sources/Terminal/GhosttyRuntime.swift`.
///
/// Surfaces are created in MANUAL I/O mode: libghostty spawns nothing and owns
/// no PTY. The engine's `flow.output` bytes go in through
/// `ghostty_surface_process_output`; what libghostty writes back (terminal
/// replies, bracketed paste) leaves through the io_write callback as
/// `flow.input`. Everything a surface does with libghostty runs on that
/// surface's serial queue — see `TerminalSurfaceView`.
///
/// iOS differs from the Mac in three ways, all learned from cmux's iOS client
/// (the same libghostty fork): the renderer thread does not pump frames on iOS,
/// so the embedder drives `ghostty_surface_render_now` from a display link;
/// `process_output` can block on libghostty's renderer lock, so it must never
/// run on the main thread; and there is no user Ghostty config or resources
/// dir on a phone, so the theme is written inline.
@MainActor
final class GhosttyRuntime {
    static let shared = GhosttyRuntime()

    private(set) var app: ghostty_app_t?
    private(set) var config: ghostty_config_t?
    /// Why `app` is nil, for the fallback's footnote (and the PR's debugging).
    private(set) var failure: String?
    private var isDark: Bool

    private static var currentIsDark: Bool {
        if let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first {
            return scene.traitCollection.userInterfaceStyle == .dark
        }
        return UITraitCollection.current.userInterfaceStyle != .light
    }

    private init() {
        let initialDark = Self.currentIsDark
        isDark = initialDark
        TerminalFont.registerBundled()
        // ghostty_init reads argv for CLI actions; we have none.
        var argv: [UnsafeMutablePointer<CChar>?] = [strdup("smoothflow"), nil]
        defer { free(argv[0]) }
        let initResult = argv.withUnsafeMutableBufferPointer { buf in
            ghostty_init(UInt(buf.count - 1), buf.baseAddress)
        }
        guard initResult == GHOSTTY_SUCCESS else {
            failure = "ghostty_init failed (\(initResult))"
            return
        }
        guard let cfg = Self.buildConfig(dark: initialDark) else {
            failure = "ghostty_config_new failed"
            return
        }
        config = cfg

        var rt = ghostty_runtime_config_s()
        rt.userdata = nil
        rt.supports_selection_clipboard = false
        rt.wakeup_cb = { _ in
            DispatchQueue.main.async { MainActor.assumeIsolated { GhosttyRuntime.shared.tick() } }
        }
        rt.action_cb = { _, target, action in
            GhosttyRuntime.handleAction(target: target, action: action)
        }
        rt.read_clipboard_cb = { userdata, _, state in
            // userdata is the surface's config userdata: the bridge.
            let bridgeBits = userdata.map { Int(bitPattern: $0) } ?? 0
            let stateBits = state.map { Int(bitPattern: $0) } ?? 0
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let bridge = TerminalSurfaceBridge.from(bits: bridgeBits), let view = bridge.view else { return }
                    view.completeClipboardRead(text: UIPasteboard.general.string ?? "", stateBits: stateBits)
                }
            }
            return true
        }
        rt.confirm_read_clipboard_cb = { _, _, _, _ in }
        rt.write_clipboard_cb = { _, _, contents, count, _ in
            guard let contents, count > 0 else { return }
            for i in 0 ..< Int(count) {
                let c = contents[i]
                guard let mime = c.mime, let data = c.data, String(cString: mime).hasPrefix("text/plain") else { continue }
                let s = String(cString: data)
                DispatchQueue.main.async { UIPasteboard.general.string = s }
                return
            }
        }
        rt.close_surface_cb = { _, _ in }
        app = ghostty_app_new(&rt, cfg)
        if let app {
            ghostty_app_set_color_scheme(app, initialDark ? GHOSTTY_COLOR_SCHEME_DARK : GHOSTTY_COLOR_SCHEME_LIGHT)
        } else {
            failure = "ghostty_app_new failed"
        }
    }

    /// Update the terminal palette when the phone switches between light and dark
    /// mode (including while a terminal surface is already open).
    func setColorScheme(dark: Bool) {
        guard dark != isDark, let app else { return }
        isDark = dark
        ghostty_app_set_color_scheme(app, dark ? GHOSTTY_COLOR_SCHEME_DARK : GHOSTTY_COLOR_SCHEME_LIGHT)
        reloadConfig(dark: dark)
    }

    private func reloadConfig(dark: Bool) {
        guard let app, let cfg = Self.buildConfig(dark: dark) else { return }
        ghostty_app_update_config(app, cfg)
        if let old = config { ghostty_config_free(old) }
        config = cfg
    }

    /// Our overrides only — a phone has no `~/.config/ghostty`. Uses the Mac's
    /// warm Presence dark/light terminal palettes inline.
    private static func buildConfig(dark: Bool) -> ghostty_config_t? {
        guard let cfg = ghostty_config_new() else { return nil }
        let text = configText(settings: TerminalSettings.load(), dark: dark)
        text.withCString { ov in "smoothflow".withCString { src in ghostty_config_load_string(cfg, ov, UInt(text.utf8.count), src) } }
        ghostty_config_finalize(cfg)
        return cfg
    }

    /// The whole config SmoothFlow hands libghostty on iOS. Pure, for the tests.
    static func configText(settings: TerminalSettings, dark: Bool = true) -> String {
        baseOverrides + TerminalFont.colorOverrides(dark ? FlowTheme.terminalDark : FlowTheme.terminalLight) + TerminalFont.overrides(settings: settings)
    }

    /// `shell-integration = none`: no PTY of ours to integrate with.
    /// `confirm-close-surface = false`: libghostty does not know these are views
    /// over engine-owned sessions. No blink: the iOS renderer only draws when
    /// the display link asks, so a blink timer would just burn battery.
    static let baseOverrides = """
    shell-integration = none
    confirm-close-surface = false
    window-padding-x = 4
    window-padding-y = 2
    window-padding-balance = false
    cursor-style-blink = false
    scroll-to-bottom = keystroke, no-output

    """

    func tick() {
        guard let app else { return }
        ghostty_app_tick(app)
    }

    func setFocus(_ focused: Bool) {
        guard let app else { return }
        ghostty_app_set_focus(app, focused)
    }

    /// Runs on whatever thread libghostty raised the action from (renderer, IO,
    /// or main). Copy what the action carries and hop to main for the view.
    nonisolated private static func handleAction(target: ghostty_target_s, action: ghostty_action_s) -> Bool {
        guard target.tag == GHOSTTY_TARGET_SURFACE, let surface = target.target.surface else { return false }
        let bridgeBits = ghostty_surface_userdata(surface).map { Int(bitPattern: $0) } ?? 0
        switch action.tag {
        case GHOSTTY_ACTION_RENDER:
            DispatchQueue.main.async {
                MainActor.assumeIsolated { TerminalSurfaceBridge.from(bits: bridgeBits)?.view?.setNeedsTerminalDraw() }
            }
            return true
        case GHOSTTY_ACTION_RING_BELL:
            DispatchQueue.main.async {
                MainActor.assumeIsolated { UIImpactFeedbackGenerator(style: .light).impactOccurred() }
            }
            return true
        case GHOSTTY_ACTION_SET_TITLE, GHOSTTY_ACTION_SET_TAB_TITLE, GHOSTTY_ACTION_CELL_SIZE, GHOSTTY_ACTION_MOUSE_SHAPE,
             GHOSTTY_ACTION_MOUSE_VISIBILITY, GHOSTTY_ACTION_PWD, GHOSTTY_ACTION_MOUSE_OVER_LINK, GHOSTTY_ACTION_COLOR_CHANGE,
             GHOSTTY_ACTION_SCROLLBAR, GHOSTTY_ACTION_RENDERER_HEALTH, GHOSTTY_ACTION_PROGRESS_REPORT, GHOSTTY_ACTION_SELECTION_CHANGED:
            return true
        default:
            return false
        }
    }
}
