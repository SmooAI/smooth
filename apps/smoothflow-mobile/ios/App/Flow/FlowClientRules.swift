import Foundation

// The SmoothFlow Client Spec's pure client rules (th-3e6020), as the phones need
// them. The reference implementation is smooth's `crates/smooth-flow-client`
// (title.rs, gate.rs, fleet.rs, directory.rs); the spec is smooth's
// docs/Architecture/SmoothFlow-Client-Spec.md. `AppTests/ConformanceVectorTests`
// replays the JSON vectors in `spec/vectors`
// against these functions, so a divergence fails CI. Twin of Android's
// `flow/FlowClientRules.kt`. Change a rule in Rust first, then here.

/// The center tabs (spec §4). Phones show them as a segmented control; the
/// phone's Chat tab is its Activity view.
public enum FlowCenterTab: String, CaseIterable, Sendable {
    case terminal, diff, pr, activity
}

/// How much the Activity tab has to show.
public enum FlowActivityDepth: String, Sendable {
    /// `hooks` / `native` harnesses: the full event log.
    case full
    /// `scrape` harnesses: supervision events only.
    case thin
    /// A shell reports nothing.
    case none
}

/// Which center tabs a session can use (spec §4, `CenterTabGate`). Diff and PR
/// follow the worktree; only Activity follows the harness. Tabs are disabled,
/// never hidden.
public struct FlowTabGate: Equatable, Sendable {
    public var diff: Bool
    public var pr: Bool
    public var activity: FlowActivityDepth

    public init(diff: Bool, pr: Bool, activity: FlowActivityDepth) {
        self.diff = diff
        self.pr = pr
        self.activity = activity
    }

    /// No session focused: terminal only.
    public static let nothing = FlowTabGate(diff: false, pr: false, activity: .none)

    /// The gate from the session's kind and branch, the harness's
    /// `state_source`, and — once loaded — the handoff packet's `head` and
    /// `branch`. Before the packet arrives a branch on the row counts as "in a
    /// repo", so Diff doesn't start greyed out and flicker on.
    public static func of(kind: String, sessionBranch: String?, harnessStateSource: String?, packet: (head: String?, branch: String?)?) -> FlowTabGate {
        // The packet's branch wins when it has one; a packet without one falls back to the row's.
        let branch = usableBranch(packet?.branch ?? sessionBranch)
        let inRepo: Bool = if let packet { packet.head.map { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty } ?? false } else { branch != nil }
        return FlowTabGate(diff: inRepo, pr: inRepo && branch != nil, activity: activityDepth(kind: kind, harnessStateSource: harnessStateSource))
    }

    /// The gate for a session row, looking its harness up in the engine's list
    /// and taking the handoff packet when this phone has fetched one.
    public static func of(session: FlowSession, harnesses: [FlowHarness], handoff: FlowHandoff?) -> FlowTabGate {
        let source = harnesses.first { $0.name == session.kind }?.stateSource
        let packet = handoff?.handoff.map { (head: $0.head, branch: $0.branch) }
        return of(kind: session.kind, sessionBranch: session.branch, harnessStateSource: source, packet: packet)
    }

    public func allows(_ tab: FlowCenterTab) -> Bool {
        switch tab {
        case .terminal: true
        case .diff: diff
        case .pr: pr
        case .activity: activity != .none
        }
    }

    /// The tab to land on when the current one isn't allowed.
    public func resolve(_ tab: FlowCenterTab) -> FlowCenterTab { allows(tab) ? tab : .terminal }

    /// The hint for a disabled tab, so it never reads as broken.
    public func whyNot(_ tab: FlowCenterTab) -> String? {
        if allows(tab) { return nil }
        switch tab {
        case .terminal: return nil
        case .diff: return "Not in a git repository"
        case .pr: return diff ? "No branch (detached HEAD)" : "Not in a git repository"
        case .activity: return "A shell reports no activity"
        }
    }

    /// `HEAD` (detached) or blank is no branch to hang a PR on.
    public static func usableBranch(_ raw: String?) -> String? {
        guard let b = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !b.isEmpty, b != "HEAD" else { return nil }
        return b
    }

    /// Activity depth from the kind and the harness's `state_source`. An unknown
    /// harness keeps the full view rather than hiding events it may well send.
    public static func activityDepth(kind: String, harnessStateSource: String?) -> FlowActivityDepth {
        if kind == "shell" { return .none }
        return harnessStateSource == "scrape" ? .thin : .full
    }
}

/// One fleet group: a project's sessions, or "shells".
public struct FlowFleetGroup: Equatable, Sendable {
    public var project: String
    public var sessions: [FlowSession]
}

/// The fleet footer counts (spec §4).
public struct FlowFleetCounts: Equatable, Sendable {
    /// `working` or `starting`.
    public var working = 0
    /// `needs_you` or `limited`.
    public var needsYou = 0
    public var done = 0
    public var idle = 0
}

public enum FlowClientRules {
    // MARK: - Titles (spec §5)

    /// The Mac's `$HOME`, as far as a phone knows it. The flow protocol doesn't
    /// carry it yet, so it is "" — only a literal `~` titles as `~`, and a
    /// session rooted at the Mac's home shows that folder's name instead.
    public static let remoteHome = ""

    /// A title that is only a path — inference titles a session by its directory.
    public static func looksLikePath(_ s: String) -> Bool { s.hasPrefix("/") || s.hasPrefix("~") }

    /// `/a/b/c` → `c`, `~` or `home` → `~`, `/` → `/`; nil for a blank path.
    /// A trailing slash is ignored.
    public static func folderName(_ path: String, home: String) -> String? {
        let p = path.trimmingCharacters(in: .whitespacesAndNewlines)
        if p.isEmpty { return nil }
        let trimmed = trimTrailingSlashes(p)
        if p == "~" || (!home.isEmpty && trimmed == trimTrailingSlashes(home)) { return "~" }
        if trimmed.isEmpty { return "/" }
        return trimmed.split(separator: "/", omittingEmptySubsequences: false).last.map(String.init) ?? trimmed
    }

    /// The tab title: a name someone gave it, else a title that isn't just a path,
    /// without the reference it starts with. With neither, an agent has its pearl id,
    /// and anything else the folder name (of the path title, or of the worktree, or
    /// the project), else the kind. Never a whole path.
    public static func tabTitle(_ s: FlowSession, home: String) -> String {
        let t = s.title.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.titlePinned, !t.isEmpty { return t }
        if !t.isEmpty, !looksLikePath(t) { return WorkName.of(t) }
        if s.kind != "shell", let p = pearl(s) { return p }
        let worktree = s.worktree ?? ""
        let dir = !t.isEmpty ? t : (!worktree.isEmpty ? worktree : (s.project ?? ""))
        return folderName(dir, home: home) ?? s.kind
    }

    /// The pearl id or issue key to show quietly beside `tabTitle`, unless that is the title.
    public static func reference(_ s: FlowSession, home: String) -> String? {
        let key = pearl(s) ?? (s.titlePinned ? "" : WorkName.split(s.title).key.trimmingCharacters(in: CharacterSet(charactersIn: " :·-")))
        return key.isEmpty || key == tabTitle(s, home: home) ? nil : key
    }

    /// The pearl id, when there is a non-blank one.
    private static func pearl(_ s: FlowSession) -> String? {
        guard let p = s.pearlId?.trimmingCharacters(in: .whitespacesAndNewlines), !p.isEmpty else { return nil }
        return p
    }

    private static func trimTrailingSlashes(_ s: String) -> String {
        var t = Substring(s)
        while t.hasSuffix("/") { t = t.dropLast() }
        return String(t)
    }

    // MARK: - Fleet (spec §4)

    /// The project's folder name (`project`'s last path component).
    public static func projectName(_ s: FlowSession) -> String {
        let project = s.project ?? ""
        return folderName(project, home: "") ?? project
    }

    /// Sessions grouped by project name, in first-seen order, with plain shells
    /// gathered under "shells" **last**, so a shell never splits the project
    /// groups (th-a14327). `ordered` is the fleet's order.
    public static func grouped(_ ordered: [FlowSession]) -> [FlowFleetGroup] {
        var groups: [FlowFleetGroup] = []
        var shells: [FlowSession] = []
        for s in ordered {
            if s.kind == "shell" {
                shells.append(s)
                continue
            }
            let key = projectName(s)
            if let i = groups.firstIndex(where: { $0.project == key }) {
                groups[i].sessions.append(s)
            } else {
                groups.append(FlowFleetGroup(project: key, sessions: [s]))
            }
        }
        if !shells.isEmpty { groups.append(FlowFleetGroup(project: "shells", sessions: shells)) }
        return groups
    }

    /// The footer counts. `dead` counts nowhere.
    public static func counts(_ ordered: [FlowSession]) -> FlowFleetCounts {
        var c = FlowFleetCounts()
        for s in ordered {
            switch s.state {
            case .working, .starting: c.working += 1
            case .needsYou, .limited: c.needsYou += 1
            case .done: c.done += 1
            case .idle: c.idle += 1
            case .dead: break
            }
        }
        return c
    }

    // MARK: - Directory field (spec §6)

    /// `/Users/me/dev/x` → `~/dev/x`; `home` itself → `~`. A path that merely
    /// starts with the same characters (`/Users/meta`) is left alone.
    public static func abbreviate(_ path: String, home: String) -> String {
        if path == home { return "~" }
        guard path.hasPrefix(home) else { return path }
        let rest = path.dropFirst(home.count)
        return rest.hasPrefix("/") ? "~\(rest)" : path
    }

    /// What typing a path means: `~` and `~/x` expand against `home`, an absolute
    /// path is used as-is (trimmed), and anything else is a search, not a path.
    public static func expandedPath(_ typed: String, home: String) -> String? {
        let t = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        if t == "~" { return home }
        if t.hasPrefix("~/") { return "\(home)/\(t.dropFirst(2))" }
        return t.hasPrefix("/") ? t : nil
    }

    /// The highlighted match after an arrow key, clamped to the list.
    public static func moved(_ index: Int, by delta: Int, count: Int) -> Int {
        if count <= 0 { return 0 }
        return min(max(0, index + delta), count - 1)
    }
}
