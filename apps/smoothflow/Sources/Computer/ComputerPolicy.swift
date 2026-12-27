import Foundation

/// Which apps an agent may use, and how. Pure, so every rule is testable.
///
/// The person decides per app. A few apps are never open to agents: one that could
/// answer this very question, one that holds passwords, and the system's own prompts.
/// Terminals and browsers can be looked at, not used: typing in a terminal would run
/// commands past the agent's own permission rules, and `browse_*` is for web pages.
struct ComputerPolicy: Equatable {
    enum Access: Equatable {
        case allowed
        case ask(isSensitive: Bool)
        case refused(String)
    }

    enum Answer: String {
        case once, always, no
    }

    /// How long "Allow" lasts. "Always allow" has no end.
    static let onceLasts: TimeInterval = 60 * 60

    var always: Set<String> = []
    /// agent + app → until when
    var once: [String: Date] = [:]
    /// Said no: not asked again for a while, or an agent could wear the person down.
    var refused: [String: Date] = [:]

    static let never: [String: String] = [
        "com.apple.keychainaccess": "it holds passwords",
        "com.apple.Passwords": "it holds passwords",
        "com.1password.1password": "it holds passwords",
        "com.agilebits.onepassword7": "it holds passwords",
        "com.bitwarden.desktop": "it holds passwords",
        "com.dashlane.dashlanephonefinal": "it holds passwords",
        "com.lastpass.LastPass": "it holds passwords",
        "com.apple.SecurityAgent": "only a person answers the system's prompts",
        "com.apple.UserNotificationCenter": "only a person answers the system's prompts",
        "com.apple.coreservices.uiagent": "only a person answers the system's prompts",
        "com.apple.LocalAuthentication.UIAgent": "only a person answers the system's prompts",
        "com.apple.loginwindow": "only a person signs in",
    ]
    static let lookOnly: [String: String] = [
        "com.apple.Terminal": terminal, "com.googlecode.iterm2": terminal, "com.mitchellh.ghostty": terminal,
        "com.cmuxterm.app": terminal, "dev.warp.Warp-Stable": terminal, "net.kovidgoyal.kitty": terminal,
        "org.alacritty": terminal, "com.github.wez.wezterm": terminal,
        "com.google.Chrome": browser, "com.apple.Safari": browser, "org.mozilla.firefox": browser,
        "com.microsoft.edgemac": browser, "com.brave.Browser": browser, "company.thebrowser.Browser": browser,
    ]
    private static let terminal = "it is a terminal: run commands with your own shell tool"
    private static let browser = "it is a browser: use the browse_* tools for web pages"
    /// Asked about every hour, whatever was answered before.
    static let sensitive: Set<String> = [
        "com.apple.mail", "com.apple.MobileSMS", "com.apple.systempreferences", "com.apple.FaceTime", "com.apple.AppStore", "com.apple.Wallet",
        "com.tinyspeck.slackmacgap", "com.microsoft.Outlook", "com.microsoft.teams2", "net.whatsapp.WhatsApp", "ru.keepcoder.Telegram",
        "org.whispersystems.signal-desktop", "com.hnc.Discord", "com.readdle.smartemail-Mac", "com.intuit.QuickBooks", "com.quicken.Quicken",
    ]

    func access(agent: String, bundleId: String, isActing: Bool, own: String?, now: Date) -> Access {
        // Also SmoothFlow's own test and scratch builds.
        if bundleId == own || bundleId.hasPrefix("ai.smoo.smoothflow") {
            return .refused("SmoothFlow is where your user answers for you")
        }
        if let why = Self.never[bundleId] { return .refused(why) }
        if isActing, let why = Self.lookOnly[bundleId] { return .refused(why) }
        let isSensitive = Self.sensitive.contains(bundleId)
        if !isSensitive, always.contains(bundleId) { return .allowed }
        let key = Self.key(agent, bundleId)
        if let until = once[key], until > now { return .allowed }
        if let until = refused[key], until > now { return .refused("your user said no") }
        return .ask(isSensitive: isSensitive)
    }

    mutating func answer(_ answer: Answer, agent: String, bundleId: String, now: Date) {
        let key = Self.key(agent, bundleId)
        refused[key] = nil
        switch answer {
        case .always where !Self.sensitive.contains(bundleId): always.insert(bundleId)
        case .always, .once: once[key] = now + Self.onceLasts
        case .no:
            once[key] = nil
            refused[key] = now + Self.onceLasts
        }
    }

    /// Stop: whoever is at work has to ask again.
    mutating func stop(agent: String) {
        let mine = agent + "\n"
        for key in once.keys where key.hasPrefix(mine) { once[key] = nil }
    }

    private static func key(_ agent: String, _ bundleId: String) -> String { agent + "\n" + bundleId }
}
