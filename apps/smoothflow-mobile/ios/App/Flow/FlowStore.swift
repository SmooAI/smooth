import Foundation
import Observation

/// The phone's view of the engine — a pure reducer over `FlowInbound` frames. The
/// engine is the only state holder; this is a cache of what it last told us, plus
/// the handful of local facts (the cards this phone added, which session is open).
/// Main-actor because SwiftUI reads it; all mutation goes through `apply`.
@MainActor
@Observable
public final class FlowStore {
    public enum Connection: Equatable, Sendable {
        case connecting
        case connected
        case offline(String)
    }

    public private(set) var sessions: [String: FlowSession] = [:]
    public private(set) var screens: [String: FlowScreen] = [:]
    public private(set) var events: [String: [FlowEvent]] = [:]
    public private(set) var handoffs: [String: FlowHandoff] = [:]
    public private(set) var daemon: FlowDaemonInfo?
    /// The harnesses the composer offers (th-90c53c): the engine's order, hidden
    /// ones dropped. From `flow.hello`, replaced by `flow.harnesses`.
    public private(set) var harnesses: [FlowHarness] = []
    public var connection: Connection = .connecting
    public private(set) var lastError: String?
    /// Which bucket the sessions list is narrowed to; nil shows all.
    public var filter: FlowBucket?

    // MARK: Diff (th-26f5b9, Client Spec §14)

    /// Session id → base → the last `flow.diff` listing, with any one-file pages folded in.
    public private(set) var diffs: [String: [DiffBase: DiffPayload]] = [:]
    /// The base the user picked per session (the spec: remembered per session).
    public private(set) var diffBases: [String: DiffBase] = [:]
    /// `session|base|path` of one-file pages asked for and not yet answered.
    public private(set) var diffPagesLoading: Set<String> = []
    /// Pending review comments per session, for the base they were made on.
    public private(set) var diffComments: [String: [DiffComment]] = [:]
    /// Viewed marks per session, by `DiffRules.viewedKey` — in memory, as the spec allows.
    public private(set) var diffViewed: [String: Set<String>] = [:]
    /// The last action's outcome per session (a `stale` / `blocked` message verbatim).
    public private(set) var diffNotices: [String: DiffNotice] = [:]

    public init() {}

    /// Sessions in list order: what needs a human first, then by freshness.
    public var ordered: [FlowSession] {
        sessions.values.sorted { a, b in
            if a.state.rank != b.state.rank { return a.state.rank < b.state.rank }
            return (a.updatedAt ?? .distantPast) > (b.updatedAt ?? .distantPast)
        }
    }

    public var visible: [FlowSession] {
        guard let filter else { return ordered }
        return ordered.filter { $0.bucket == filter }
    }

    /// The list as the phone draws it (Client Spec §4, th-741245): a pinned
    /// "Needs you" section, then the rest grouped by project, shells last.
    /// Built from `visible`, so a filter narrows rows and empty groups vanish.
    /// Without a filter, sessions that ended over a day ago get a section of their own.
    public var sections: [FlowListSection] {
        FlowListSection.build(visible, endedBefore: filter == nil ? Date(timeIntervalSinceNow: -86_400) : nil)
    }

    public func count(_ bucket: FlowBucket) -> Int { sessions.values.filter { $0.bucket == bucket }.count }

    /// The app badge: sessions blocked on a human (permission, question, usage limit).
    public var needsYouCount: Int { count(.needsYou) }

    /// The home titles abbreviate against: the daemon's, when it said
    /// (th-89eb13); else none, so a home session shows its folder name. An empty
    /// `home` is "didn't say", as on Android.
    public var home: String { daemon?.home.flatMap { $0.isEmpty ? nil : $0 } ?? FlowClientRules.remoteHome }

    /// What a fresh composer starts: the first installed harness.
    public var defaultKind: String { FlowHarness.defaultKind(harnesses) }

    public func session(_ id: String) -> FlowSession? { sessions[id] }
    public func events(for id: String) -> [FlowEvent] { events[id] ?? [] }

    // MARK: - Reduce

    public func apply(_ inbound: FlowInbound) {
        switch inbound {
        case let .hello(daemon, list, harnessList):
            self.daemon = daemon
            // hello is the full truth — a session the engine no longer lists is gone.
            // Last one wins on a duplicate id, as on Android; `uniqueKeysWithValues` trapped.
            sessions = Dictionary(list.map { ($0.id, $0) }, uniquingKeysWith: { _, last in last })
            harnesses = FlowHarness.visible(harnessList)
            connection = .connected
            lastError = nil
        case let .harnesses(list):
            harnesses = FlowHarness.visible(list)
        case let .session(s):
            sessions[s.id] = s
        case let .sessionRemoved(id):
            sessions[id] = nil
            screens[id] = nil
            events[id] = nil
            handoffs[id] = nil
            diffs[id] = nil
            diffComments[id] = nil
            diffNotices[id] = nil
        case let .attention(id, attention):
            sessions[id]?.attention = attention
        case let .screen(screen):
            screens[screen.id] = screen
        case .output:
            // Not state: `FlowClient` routes live bytes straight to the attached
            // terminal surface (th-a33f6a). `flow.screen` stays here for the
            // fallback pane and thumbnails.
            break
        case let .event(event):
            // Deduped by id: the engine (and the mock) replays a session's events on
            // every socket (re)connect, and the Chat tab identifies cards by event id.
            guard !(events[event.sessionId] ?? []).contains(where: { $0.id == event.id }) else { break }
            events[event.sessionId, default: []].append(event)
        case let .handoff(id, packet):
            handoffs[id] = packet
        case let .diff(id, base, path, payload):
            // A reply for a base the user has moved off is dropped (replies carry no seq;
            // they are matched by id, base and path).
            guard base == diffBase(id) else {
                if let path { diffPagesLoading.remove(Self.pageKey(id, base, path)) }
                break
            }
            if let path {
                diffPagesLoading.remove(Self.pageKey(id, base, path))
                // A page with nothing to fold into (the listing was replaced meanwhile) is dropped;
                // the screen asks again for whatever is still stubbed.
                if let listing = diffs[id]?[base] { diffs[id, default: [:]][base] = listing.merging(page: payload) }
            } else {
                diffs[id, default: [:]][base] = payload
                diffPagesLoading = diffPagesLoading.filter { !$0.hasPrefix("\(id)|\(base.rawValue)|") }
            }
        case let .diffResult(r):
            switch r.action {
            case "review":
                diffComments[r.id] = nil
                diffNotices[r.id] = DiffNotice(text: "Review sent to the agent.", isError: false)
            case "revert": diffNotices[r.id] = DiffNotice(text: "Reverted a hunk in \(r.file ?? "the file").", isError: false)
            case "stage": diffNotices[r.id] = DiffNotice(text: "Staged a hunk in \(r.file ?? "the file").", isError: false)
            case "unstage": diffNotices[r.id] = DiffNotice(text: "Unstaged a hunk in \(r.file ?? "the file").", isError: false)
            default: break
            }
        case .board:
            break // FlowClient hands it to whoever asked.
        case .diffChanged:
            // Not state: `FlowClient` re-requests the diff of a session whose Diff tab is open.
            break
        case let .error(error):
            lastError = "\(error.code): \(error.message)"
        }
    }

    public func dismissError() { lastError = nil }

    /// A steer this phone sent — shown immediately as a user card, before (and
    /// regardless of whether) the engine echoes it.
    public func appendLocalSteer(sessionId: String, text: String) {
        events[sessionId, default: []].append(FlowEvent(sessionId: sessionId, at: Date(), kind: "user", text: text))
    }

    /// Optimistic: an answered approval leaves the card at once; the engine's
    /// `flow.session` confirms (or restores it, if the answer was rejected).
    public func clearAttention(sessionId: String) {
        sessions[sessionId]?.attention = nil
        if sessions[sessionId]?.state == .needsYou { sessions[sessionId]?.state = .working }
    }

    // MARK: - Diff

    static func pageKey(_ id: String, _ base: DiffBase, _ path: String) -> String { "\(id)|\(base.rawValue)|\(path)" }

    public func diff(_ id: String, base: DiffBase) -> DiffPayload? { diffs[id]?[base] }

    /// The base the Diff tab shows: the user's pick, else the spec's default for the session's kind.
    public func diffBase(_ id: String) -> DiffBase {
        diffBases[id] ?? DiffRules.defaultBase(kind: sessions[id]?.kind ?? "claude")
    }

    public func setDiffBase(_ id: String, _ base: DiffBase) { diffBases[id] = base }

    public func isPageLoading(_ id: String, base: DiffBase, path: String) -> Bool { diffPagesLoading.contains(Self.pageKey(id, base, path)) }

    /// True when a page was not already in flight (so the caller sends one request, not one per render).
    @discardableResult
    public func beginPage(_ id: String, base: DiffBase, path: String) -> Bool { diffPagesLoading.insert(Self.pageKey(id, base, path)).inserted }

    public func endPage(_ id: String, base: DiffBase, path: String) { diffPagesLoading.remove(Self.pageKey(id, base, path)) }

    /// The socket dropped: no page reply is coming, so none may stay "loading".
    public func endAllPages() { diffPagesLoading = [] }

    /// Forget every base but `keep` (they are stale after `flow.diff.changed`); nil forgets them all.
    public func dropDiffs(_ id: String, except keep: DiffBase?) {
        diffs[id] = diffs[id]?.filter { $0.key == keep }
    }

    public func comments(_ id: String) -> [DiffComment] { diffComments[id] ?? [] }
    public func addComment(_ id: String, _ c: DiffComment) { diffComments[id, default: []].append(c) }
    public func removeComment(_ id: String, _ commentId: UUID) { diffComments[id]?.removeAll { $0.id == commentId } }

    public func isViewed(_ id: String, _ f: DiffFile) -> Bool { diffViewed[id]?.contains(DiffRules.viewedKey(f)) ?? false }
    public func toggleViewed(_ id: String, _ f: DiffFile) {
        let key = DiffRules.viewedKey(f)
        if diffViewed[id]?.contains(key) == true { diffViewed[id]?.remove(key) } else { diffViewed[id, default: []].insert(key) }
    }

    public func setDiffNotice(_ id: String, _ notice: DiffNotice?) { diffNotices[id] = notice }

    public func reset() {
        sessions = [:]
        screens = [:]
        events = [:]
        handoffs = [:]
        daemon = nil
        harnesses = []
        // The engine's diffs go with the connection; the user's own work (comments,
        // picks, viewed marks) stays, so a reconnect doesn't throw a review away.
        diffs = [:]
        diffPagesLoading = []
        diffNotices = [:]
    }
}

/// One section of the phone's sessions list (Client Spec §4, th-741245).
///
/// The spec groups the fleet by project in first-seen order with plain shells
/// last under "shells". On a phone the fleet order is `FlowStore.ordered`
/// (needs-you first, then freshest), so the groups come out in order of their
/// most urgent, freshest session, and rows inside a group keep that order.
///
/// Every needs-you session (a permission, a question, a usage limit) is pulled
/// into one pinned section at the top, across projects, so nothing waiting on
/// you sits below the fold of another project's rows. It appears there and NOT
/// again in its project: one row per session keeps the row identifiers and the
/// lazy list's ids unique. A project's header still counts, in amber, how many
/// of its sessions are waiting up in that pinned section.
public struct FlowListSection: Equatable, Sendable, Identifiable {
    public enum Kind: String, Equatable, Sendable {
        case needsYou, project, shells, ended
    }

    public var kind: Kind
    /// The header's name and the `sessions.group.<name>` identifier: `needs-you`,
    /// the project's folder name, or `shells`.
    public var name: String
    public var sessions: [FlowSession]
    /// Needs-you sessions this header reports. The pinned section's own rows; for
    /// a project (or shells), its sessions shown in the pinned section.
    public var needsYou: Int

    /// Stable and unique even for a project folder literally named `shells`.
    public var id: String { "\(kind.rawValue):\(name)" }

    /// The pinned section's name.
    public static let needsYouName = "needs-you"
    /// Sessions that ended a while ago, folded away at the end.
    public static let endedName = "ended"
    /// The header of sessions without a project.
    public static let noProjectName = "no project"

    /// Sections from the list in display order (`FlowStore.visible`).
    public static func build(_ all: [FlowSession], endedBefore limit: Date? = nil) -> [FlowListSection] {
        let isOld = { (s: FlowSession) in
            guard let limit, s.bucket == .done, let at = s.endedAt ?? s.updatedAt else { return false }
            return at < limit
        }
        let ended = all.filter(isOld)
        let visible = all.filter { !isOld($0) }
        let pinned = visible.filter { $0.bucket == .needsYou }
        var out: [FlowListSection] = []
        if !pinned.isEmpty {
            out.append(FlowListSection(kind: .needsYou, name: needsYouName, sessions: pinned, needsYou: pinned.count))
        }
        // `grouped` never puts a shell in a project group, so an all-shell group is "shells".
        let groups = FlowClientRules.grouped(visible.filter { $0.bucket != .needsYou }).map { (project: $0.project, sessions: $0.sessions, isShells: $0.sessions.allSatisfy { $0.kind == "shell" }) }
        // The most recent project first, to ten minutes: two busy ones would keep trading places.
        let recent = { (all: [FlowSession]) in Int((all.compactMap(\.updatedAt).max()?.timeIntervalSince1970 ?? 0) / 600) }
        let order = groups.enumerated().map { (i: $0.offset, group: $0.element, recent: recent($0.element.sessions)) }
            .sorted { ($0.group.isShells ? 1 : 0, -$0.recent, $0.i) < ($1.group.isShells ? 1 : 0, -$1.recent, $1.i) }
        for (_, group, _) in order {
            let isShells = group.isShells
            let waiting = pinned.filter { s in
                isShells ? s.kind == "shell" : (s.kind != "shell" && FlowClientRules.projectName(s) == group.project)
            }.count
            out.append(FlowListSection(
                kind: isShells ? .shells : .project,
                name: isShells ? "shells" : (group.project.isEmpty ? noProjectName : group.project),
                sessions: group.sessions,
                needsYou: waiting
            ))
        }
        if !ended.isEmpty {
            out.append(FlowListSection(kind: .ended, name: endedName, sessions: ended, needsYou: 0))
        }
        return out
    }
}
