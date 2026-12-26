import Foundation

/// Every keyboard-reachable action in SmoothFlow, and the shortcut it ships
/// with. This enum is the single source of truth: the menu bar is built from
/// it, `~/.smooth/smoothflow/keybindings.toml` overrides it by `rawValue`, and
/// Settings ▸ Keyboard lists it row by row. Adding an action here is the whole
/// job — nothing else has to be told about it.
enum FlowAction: String, CaseIterable, Identifiable, Sendable {
    // Session
    case newShell
    case newShellInDirectory
    case newSession
    case fanOut
    case steerFocused
    case steerAll
    case allow
    case deny
    case killResume
    case kill
    case closeOut
    case focusSession1, focusSession2, focusSession3, focusSession4, focusSession5
    case focusSession6, focusSession7, focusSession8, focusSession9

    // Tabs
    case newTab
    case closePane
    case closeTab
    case renameTab
    case previousTab
    case nextTab

    // Splits
    case splitRight
    case splitDown
    case splitLeft
    case splitUp
    /// ⌘D / ⌘⇧D (SMOODEV-4111): the cmux/Ghostty split chords, kept as
    /// second bindings of Split Right / Split Down now that the arrows are
    /// the primary set. Their own rows so either can be rebound or cleared.
    case splitRightAlias
    case splitDownAlias
    case focusPaneLeft
    case focusPaneRight
    case focusPaneUp
    case focusPaneDown
    case zoomPane
    case equalizePanes

    // View
    case overview
    case pearls
    case newProject
    case inbox
    case viewTerminal
    case viewDiff
    case viewPR
    case viewActivity
    case toggleSidebar
    case togglePearlRail
    case settings
    case commandPalette

    // Terminal (SMOODEV-4266)
    case find
    case findNext
    case findPrevious

    // Browser pane (SMOODEV-4270)
    case openBrowser
    case browserLocation
    case browserBack
    case browserForward
    case browserReload

    // Diff viewer (th-26f5b9). Bare keys, live only while the Diff tab has
    // focus — never menu items (see `isViewScoped`). The table is the Client
    // Spec's §14 key list (`spec/vectors/diff.json`).
    case diffNextLine
    case diffPreviousLine
    case diffNextHunk
    case diffPreviousHunk
    case diffNextFile
    case diffPreviousFile
    case diffToggleViewed
    case diffComment
    case diffRevertHunk
    case diffStageHunk
    case diffToggleSplit

    var id: String { rawValue }

    enum Category: String, CaseIterable, Identifiable, Sendable {
        case session = "Session"
        case tabs = "Tabs"
        case splits = "Splits"
        case view = "View"
        case terminal = "Terminal"
        case browser = "Browser"
        case diff = "Diff Viewer"
        var id: String { rawValue }
    }

    /// Bound to a bare key inside one view instead of the menu bar. A bare
    /// key in the menu would swallow terminal input; inside the diff it is
    /// how every review tool works.
    var isViewScoped: Bool { category == .diff }

    /// A second binding of another action: it keeps a (hidden) menu item so
    /// its chord works, but the menu lists the action once.
    var isAlias: Bool { self == .splitRightAlias || self == .splitDownAlias }

    /// Acts on the focused browser pane. Off one, its menu item is disabled and
    /// a terminal does not claim its chord, so the key reaches the terminal.
    var needsFocusedBrowser: Bool {
        switch self {
        case .browserLocation, .browserBack, .browserForward, .browserReload: true
        default: false
        }
    }

    /// Acts on the focused session, so it must not run while a project is on
    /// screen: the session it would reach is out of sight.
    var needsSession: Bool {
        switch self {
        case .steerFocused, .steerAll, .allow, .deny, .killResume, .kill, .closeOut, .viewDiff, .viewPR, .viewActivity, .viewTerminal: true
        default: false
        }
    }

    /// The Client Spec's name for a diff action (`spec/vectors/diff.json`).
    var diffSpecName: String? {
        switch self {
        case .diffNextLine: "next_line"
        case .diffPreviousLine: "previous_line"
        case .diffNextHunk: "next_hunk"
        case .diffPreviousHunk: "previous_hunk"
        case .diffNextFile: "next_file"
        case .diffPreviousFile: "previous_file"
        case .diffToggleViewed: "toggle_viewed"
        case .diffComment: "comment"
        case .diffRevertHunk: "revert_hunk"
        case .diffStageHunk: "stage_hunk"
        case .diffToggleSplit: "toggle_split"
        default: nil
        }
    }

    var category: Category {
        switch self {
        case .newSession, .newShell, .newShellInDirectory, .fanOut, .steerFocused, .steerAll, .allow, .deny, .killResume, .kill, .closeOut,
             .focusSession1, .focusSession2, .focusSession3, .focusSession4, .focusSession5,
             .focusSession6, .focusSession7, .focusSession8, .focusSession9:
            .session
        case .newTab, .closePane, .closeTab, .renameTab, .previousTab, .nextTab:
            .tabs
        case .splitRight, .splitDown, .splitLeft, .splitUp, .splitRightAlias, .splitDownAlias,
             .focusPaneLeft, .focusPaneRight, .focusPaneUp, .focusPaneDown,
             .zoomPane, .equalizePanes:
            .splits
        case .overview, .pearls, .newProject, .inbox, .viewTerminal, .viewDiff, .viewPR, .viewActivity, .toggleSidebar, .togglePearlRail, .settings, .commandPalette:
            .view
        case .find, .findNext, .findPrevious:
            .terminal
        case .openBrowser, .browserLocation, .browserBack, .browserForward, .browserReload:
            .browser
        case .diffNextLine, .diffPreviousLine, .diffNextHunk, .diffPreviousHunk, .diffNextFile, .diffPreviousFile,
             .diffToggleViewed, .diffComment, .diffRevertHunk, .diffStageHunk, .diffToggleSplit:
            .diff
        }
    }

    /// Menu-bar title. Focus-session rows are numbered from one enum case each
    /// so the file can rebind any single one of them.
    var title: String {
        switch self {
        case .newSession: return "New Agent Session…"
        case .newShell: return "New Shell"
        case .newShellInDirectory: return "New Shell in Directory…"
        case .fanOut: return "Fan Out…"
        case .steerFocused: return "Steer Focused…"
        case .steerAll: return "Steer All Working"
        case .allow: return "Approve (Allow)"
        case .deny: return "Deny"
        case .killResume: return "Kill & Resume"
        case .kill: return "Kill"
        case .closeOut: return "Close Out…"
        case .newTab: return "New Tab"
        case .closePane: return "Close Pane"
        case .closeTab: return "Close Tab"
        case .renameTab: return "Rename Tab…"
        case .previousTab: return "Previous Tab"
        case .nextTab: return "Next Tab"
        case .splitRight: return "Split Right"
        case .splitDown: return "Split Down"
        case .splitLeft: return "Split Left"
        case .splitUp: return "Split Up"
        case .splitRightAlias: return "Split Right (Alternate)"
        case .splitDownAlias: return "Split Down (Alternate)"
        case .focusPaneLeft: return "Focus Pane Left"
        case .focusPaneRight: return "Focus Pane Right"
        case .focusPaneUp: return "Focus Pane Up"
        case .focusPaneDown: return "Focus Pane Down"
        case .zoomPane: return "Zoom Pane"
        case .overview: return "Projects Overview"
        case .pearls: return "Pearls"
        case .newProject: return "Start Something New…"
        case .equalizePanes: return "Equalize Panes"
        case .inbox: return "Inbox"
        case .viewTerminal: return "Terminal"
        case .viewDiff: return "Diff"
        case .viewPR: return "PR"
        case .viewActivity: return "Activity"
        case .toggleSidebar: return "Toggle Sidebar"
        case .togglePearlRail: return "Toggle Pearl Rail"
        case .settings: return "Settings…"
        case .commandPalette: return "Search…"
        case .find: return "Find…"
        case .findNext: return "Find Next"
        case .findPrevious: return "Find Previous"
        case .openBrowser: return "New Browser Pane"
        case .browserLocation: return "Open Location…"
        case .browserBack: return "Back"
        case .browserForward: return "Forward"
        case .browserReload: return "Reload Page"
        case .diffNextLine: return "Next Line"
        case .diffPreviousLine: return "Previous Line"
        case .diffNextHunk: return "Next Hunk"
        case .diffPreviousHunk: return "Previous Hunk"
        case .diffNextFile: return "Next File"
        case .diffPreviousFile: return "Previous File"
        case .diffToggleViewed: return "Mark File Viewed"
        case .diffComment: return "Comment on Line"
        case .diffRevertHunk: return "Revert Hunk…"
        case .diffStageHunk: return "Stage Hunk"
        case .diffToggleSplit: return "Unified / Side by Side"
        default:
            if let n = Self.focusSessionIndex(self) { return "Focus Session \(n + 1)" }
            return rawValue
        }
    }

    /// 0-based fleet index for the nine focus actions, else nil.
    static func focusSessionIndex(_ a: FlowAction) -> Int? {
        guard a.rawValue.hasPrefix("focusSession"), let n = Int(a.rawValue.dropFirst("focusSession".count)) else { return nil }
        return n - 1
    }

    /// The shipped binding. `nil` means the action has no default shortcut and
    /// is menu-only until someone binds it.
    ///
    /// Two deliberate departures from what SmoothFlow shipped before (both
    /// rebindable in Settings ▸ Keyboard):
    ///
    /// - **Steer All Working moves ⌘⇧↩ → ⌘⌥↩.** ⌘⇧↩ is zoom-the-pane in
    ///   Ghostty, iTerm, tmux-with-a-prefix and cmux, and a terminal fleet
    ///   console that disagrees with every terminal is the one that is wrong.
    ///   ⌘⌥ is already the fleet-action family here (⌘⌥Y allow, ⌘⌥N deny,
    ///   ⌘⌥R kill & resume, ⌘⌥K kill), and steering every working session is
    ///   exactly a fleet action.
    /// - **⌘W is Close Pane, not Close Tab.** ⌘W acts on the surface in
    ///   Ghostty, iTerm2 and Terminal.app, and the container collapses when it
    ///   empties: last pane closes the tab, and the last pane of the last tab
    ///   empties rather than taking the window (th-96fcb7). ⌘⇧W
    ///   keeps its place as "close the whole tab, splits and all".
    /// - **⌘N is a plain shell, now** (SMOODEV-4111). SmoothFlow starts like
    ///   a terminal: ⌘N opens a shell in a new tab at once — no sheet — in the
    ///   focused pane's current directory. ⌃⌘N is Start (⌥⌘N is Deny): say what
    ///   you want and an agent is on it. The dialog with every option of an
    ///   agent session is in the menus.
    /// - **⌘⇧ + arrow splits that way**, all four directions, and the new
    ///   pane is a NEW shell in the focused pane's current directory. ⌘D and
    ///   ⌘⇧D stay as Split Right / Split Down aliases (cmux/Ghostty muscle
    ///   memory). These beat Ghostty's own ⌘⇧↑/↓ (jump_to_prompt): menu key
    ///   equivalents are matched before the surface's keyDown ever runs.
    var defaultChord: KeyChord? {
        switch self {
        case .newShell: return KeyChord("n", command: true)
        case .newShellInDirectory: return nil
        case .newSession: return nil
        case .fanOut: return KeyChord("n", command: true, shift: true)
        case .steerFocused: return KeyChord("enter", command: true)
        case .steerAll: return KeyChord("enter", command: true, option: true)
        case .allow: return KeyChord("y", command: true, option: true)
        case .deny: return KeyChord("n", command: true, option: true)
        case .killResume: return KeyChord("r", command: true, option: true)
        case .kill: return KeyChord("k", command: true, option: true)
        case .closeOut: return KeyChord("w", command: true, option: true)

        case .newTab: return KeyChord("t", command: true)
        case .closePane: return KeyChord("w", command: true)
        case .closeTab: return KeyChord("w", command: true, shift: true)
        case .renameTab: return KeyChord("r", command: true, shift: true)
        case .previousTab: return KeyChord("[", command: true, shift: true)
        case .nextTab: return KeyChord("]", command: true, shift: true)

        case .splitRight: return KeyChord("right", command: true, shift: true)
        case .splitDown: return KeyChord("down", command: true, shift: true)
        case .splitLeft: return KeyChord("left", command: true, shift: true)
        case .splitUp: return KeyChord("up", command: true, shift: true)
        case .splitRightAlias: return KeyChord("d", command: true)
        case .splitDownAlias: return KeyChord("d", command: true, shift: true)
        case .focusPaneLeft: return KeyChord("left", command: true, option: true)
        case .focusPaneRight: return KeyChord("right", command: true, option: true)
        case .focusPaneUp: return KeyChord("up", command: true, option: true)
        case .focusPaneDown: return KeyChord("down", command: true, option: true)
        case .zoomPane: return KeyChord("enter", command: true, shift: true)
        case .equalizePanes: return KeyChord("=", command: true, option: true)

        case .overview: return KeyChord("0", command: true)
        case .pearls: return KeyChord("0", command: true, option: true)
        case .newProject: return KeyChord("n", command: true, control: true)
        case .inbox: return KeyChord("i", command: true)
        case .viewTerminal: return KeyChord("1", command: true, option: true)
        case .viewDiff: return KeyChord("2", command: true, option: true)
        case .viewPR: return KeyChord("3", command: true, option: true)
        case .viewActivity: return KeyChord("4", command: true, option: true)
        case .toggleSidebar: return KeyChord("s", command: true, control: true)
        case .togglePearlRail: return KeyChord("p", command: true, control: true)
        case .settings: return KeyChord(",", command: true)
        case .commandPalette: return KeyChord("p", command: true, shift: true)

        case .find: return KeyChord("f", command: true)
        case .findNext: return KeyChord("g", command: true)
        case .findPrevious: return KeyChord("g", command: true, shift: true)

        case .openBrowser: return KeyChord("l", command: true, shift: true)
        case .browserLocation: return KeyChord("l", command: true)
        case .browserBack: return KeyChord("[", command: true)
        case .browserForward: return KeyChord("]", command: true)
        case .browserReload: return KeyChord("r", command: true)

        case .diffNextLine: return KeyChord("j")
        case .diffPreviousLine: return KeyChord("k")
        case .diffNextHunk: return KeyChord("n")
        case .diffPreviousHunk: return KeyChord("p")
        case .diffNextFile: return KeyChord("]")
        case .diffPreviousFile: return KeyChord("[")
        case .diffToggleViewed: return KeyChord("v")
        case .diffComment: return KeyChord("c")
        case .diffRevertHunk: return KeyChord("r")
        case .diffStageHunk: return KeyChord("s")
        case .diffToggleSplit: return KeyChord("u")

        default:
            if let n = Self.focusSessionIndex(self) { return KeyChord(String(n + 1), command: true) }
            return nil
        }
    }

    /// A one-line "what this does", shown under the row in Settings ▸ Keyboard
    /// where the title alone is not enough.
    var note: String? {
        switch self {
        case .newShell: return "A shell in a new tab, opened at once: in the focused pane's current directory, else the last directory you opened, else your home."
        case .newShellInDirectory: return "A shell in a new tab, in a directory you pick. The pick is remembered for the next ⌘N."
        case .newSession: return "The agent dialog: pick a harness, a directory and a prompt."
        case .splitRight, .splitLeft, .splitUp, .splitDown: return "A new shell beside the focused pane, in that pane's current directory."
        case .splitRightAlias, .splitDownAlias: return "A second chord for the same split."
        case .newTab: return "Another surface layout over the same fleet — tabs hold panes, not sessions."
        case .closePane: return "Closes the focused pane; the tab collapses when it empties, and the last pane just empties — the window stays. Asks first when a live session is on screen."
        case .closeTab: return "Closes the whole tab, splits and all."
        case .renameTab: return "Names the focused pane's session (cmux's ⌘⇧R). Esc cancels; an empty name goes back to the automatic one — a shell's running program or folder."
        case .closeOut: return "Ends the session for good: closes its pearl, removes the merged worktree and branch, drops the row. A running session is killed first."
        case .steerAll: return "Sends the steer bar's text to every working session."
        case .overview: return "Every project, and what waits for you."
        case .pearls: return "Every pearl of every project, to fly through."
        case .zoomPane: return "The focused pane fills the tab; again restores the layout. In a project, that is one agent or the whole team."
        case .equalizePanes: return "Resets every divider in the focused tab to an even split."
        case .openBrowser: return "A web page beside the focused pane, or in it if that pane is empty."
        case .browserLocation, .browserBack, .browserForward, .browserReload: return "Browser pane only. Elsewhere the chord goes to the terminal."
        case .diffComment: return "Diff tab only. Comments on the selected line or range; Send Review delivers them all to the agent as one message."
        case .diffRevertHunk: return "Diff tab only. Asks first, then undoes the selected hunk in the worktree."
        case .diffStageHunk: return "Diff tab only, Uncommitted view. Stages (or unstages) the selected hunk."
        default: return isViewScoped ? "Diff tab only — a bare key, live while the diff has focus." : nil
        }
    }
}
