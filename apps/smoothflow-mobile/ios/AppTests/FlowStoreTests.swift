@testable import SmoothFlow
import XCTest

/// The session reducer: hello is the whole truth, needs-you floats up, buckets
/// and counts drive the chips + badge, per-session caches die with the session.
@MainActor
final class FlowStoreTests: XCTestCase {
    private func s(_ id: String, _ state: FlowState, updated: TimeInterval = 0, attention: FlowAttention? = nil) -> FlowSession {
        FlowSession(id: id, title: id, state: state, attention: attention, updatedAt: Date(timeIntervalSince1970: updated))
    }

    func testHelloReplacesEverythingAndOrders() {
        let store = FlowStore()
        store.apply(.session(s("stale", .working)))
        store.apply(.hello(daemon: FlowDaemonInfo(version: "1", machineLabel: "studio"), sessions: [
            s("done", .done, updated: 50), s("work-old", .working, updated: 10), s("idle", .idle, updated: 90),
            s("needs", .needsYou, updated: 1, attention: FlowAttention(reason: "permission", requestId: "r")),
            s("limited", .limited, updated: 5), s("work-new", .working, updated: 20),
        ]))
        XCTAssertNil(store.session("stale"), "hello is authoritative")
        XCTAssertEqual(store.ordered.map(\.id), ["needs", "limited", "work-new", "work-old", "idle", "done"])
        XCTAssertEqual(store.connection, .connected)
        XCTAssertEqual(store.daemon?.machineLabel, "studio")
    }

    func testBucketsCountsAndFilter() {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: [
            s("a", .needsYou), s("b", .limited), s("c", .working), s("d", .starting), s("e", .done), s("f", .dead), s("g", .idle),
        ]))
        XCTAssertEqual(store.count(.needsYou), 2)
        XCTAssertEqual(store.count(.working), 2)
        XCTAssertEqual(store.count(.done), 2)
        XCTAssertEqual(store.count(.idle), 1)
        XCTAssertEqual(store.needsYouCount, 2, "badge = needs-you incl. usage-limited")
        store.filter = .working
        XCTAssertEqual(Set(store.visible.map(\.id)), ["c", "d"])
        store.filter = nil
        XCTAssertEqual(store.visible.count, 7)
    }

    // MARK: - Sections (th-741245, Client Spec §4)

    private func p(_ id: String, _ state: FlowState, project: String?, kind: String = "claude", updated: TimeInterval) -> FlowSession {
        // Projects are ordered by steps of ten minutes, and a step must not end among these.
        let step = (Date().timeIntervalSince1970 / 600).rounded(.down) * 600 - 600
        return FlowSession(id: id, kind: kind, title: id, project: project, state: state, updatedAt: Date(timeIntervalSince1970: step + updated))
    }

    private func fleet() -> [FlowSession] {
        [
            p("smooth-work", .working, project: "/dev/smooth", updated: 30),
            p("smooai-work", .working, project: "/dev/smooai/", updated: 40),
            p("smooth-needs", .needsYou, project: "/dev/smooth", updated: 1),
            p("smooai-limited", .limited, project: "/dev/smooai", updated: 2),
            p("smooth-done", .done, project: "/dev/smooth", updated: 50),
            p("sh", .working, project: "/dev/smooai", kind: "shell", updated: 99),
            p("loose", .idle, project: nil, updated: 5),
        ]
    }

    func testWhatEndedADayAgoIsFoldedAwayUnlessAskedFor() {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: [
            p("quiet", .idle, project: "/dev/smooth", updated: -500_000), p("old", .done, project: "/dev/smooth", updated: -500_000),
            p("sh", .dead, project: nil, kind: "shell", updated: -500_000), p("just", .done, project: "/dev/smooth", updated: 0),
        ]))
        XCTAssertEqual(store.sections.map(\.kind), [.project, .ended])
        XCTAssertEqual(store.sections[0].sessions.map(\.id), ["quiet", "just"], "one still running stays, however quiet")
        XCTAssertEqual(Set(store.sections[1].sessions.map(\.id)), ["old", "sh"])
        store.filter = .done
        XCTAssertFalse(store.sections.contains { $0.kind == .ended }, "asked for the finished ones: all in their places")
    }

    func testSectionsPinNeedsYouThenGroupByProjectShellsLast() {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: fleet()))
        let sections = store.sections
        XCTAssertEqual(sections.map(\.name), ["needs-you", "smooai", "smooth", "no project", "shells"],
                       "pinned first; projects in first-seen order of the phone's ordered list; shells last even when freshest")
        XCTAssertEqual(sections.map(\.kind), [.needsYou, .project, .project, .project, .shells])
        XCTAssertEqual(sections[0].sessions.map(\.id), ["smooth-needs", "smooai-limited"], "needs-you incl. usage-limited, across projects")
        XCTAssertEqual(sections[0].needsYou, 2)
        XCTAssertEqual(sections[1].sessions.map(\.id), ["smooai-work"], "a trailing slash is the same project")
        XCTAssertEqual(sections[1].needsYou, 1, "smooai's limited session waits up in the pinned section")
        XCTAssertEqual(sections[2].sessions.map(\.id), ["smooth-work", "smooth-done"], "inside a group: the ordered list's order")
        XCTAssertEqual(sections[2].needsYou, 1)
        XCTAssertEqual(sections[3].needsYou, 0)
        XCTAssertEqual(sections[4].sessions.map(\.id), ["sh"])
        let ids = sections.flatMap(\.sessions).map(\.id)
        XCTAssertEqual(ids.count, Set(ids).count, "a session appears once — not again under its project")
        XCTAssertEqual(Set(ids), Set(store.ordered.map(\.id)))
        XCTAssertEqual(Set(sections.map(\.id)).count, sections.count, "section ids are unique")
    }

    func testSectionsFollowTheFilterAndHideEmptyGroups() {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: fleet()))
        store.filter = .working
        XCTAssertEqual(store.sections.map(\.name), ["smooai", "smooth", "shells"], "no pinned section and no empty groups under a filter")
        XCTAssertEqual(store.sections.map(\.needsYou), [0, 0, 0], "nothing is pinned under this filter")
        store.filter = .needsYou
        XCTAssertEqual(store.sections.map(\.name), ["needs-you"])
        store.filter = .done
        XCTAssertEqual(store.sections.map(\.name), ["smooth"])
        store.filter = nil
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: []))
        XCTAssertTrue(store.sections.isEmpty)
    }

    func testSectionsKeepAProjectNamedShellsApartFromShells() {
        let sections = FlowListSection.build([
            p("a", .working, project: "/dev/shells", updated: 2),
            p("b", .working, project: "/dev/x", kind: "shell", updated: 1),
        ])
        XCTAssertEqual(sections.map(\.kind), [.project, .shells])
        XCTAssertEqual(Set(sections.map(\.id)).count, 2)
    }

    func testSessionUpdateAttentionAndRemoval() {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: [s("a", .working)]))
        store.apply(.attention(id: "a", attention: FlowAttention(reason: "permission", detail: "git push", requestId: "rq")))
        XCTAssertEqual(store.session("a")?.attention?.requestId, "rq")
        store.apply(.session(s("a", .needsYou, attention: FlowAttention(reason: "permission", requestId: "rq"))))
        XCTAssertEqual(store.session("a")?.state, .needsYou)
        store.apply(.screen(FlowScreen(id: "a", cols: 80, rows: 24, text: "x")))
        store.apply(.event(FlowEvent(sessionId: "a", kind: "tool", text: "Edit")))
        store.apply(.handoff(id: "a", packet: FlowHandoff()))
        store.apply(.sessionRemoved(id: "a"))
        XCTAssertNil(store.session("a"))
        XCTAssertNil(store.screens["a"])
        XCTAssertTrue(store.events(for: "a").isEmpty)
        XCTAssertNil(store.handoffs["a"])
        store.apply(.attention(id: "ghost", attention: nil))
        XCTAssertNil(store.session("ghost"), "attention for an unknown session doesn't conjure one")
    }

    func testReplayedEventIsNotAppendedTwice() {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: [s("a", .working)]))
        store.apply(.event(FlowEvent(id: "a-0", sessionId: "a", kind: "user", text: "run the tests")))
        store.apply(.event(FlowEvent(id: "a-0", sessionId: "a", kind: "user", text: "replayed on reconnect")))
        XCTAssertEqual(store.events(for: "a").map(\.id), ["a-0"], "the engine replays events on every (re)connect; cards are identified by id")
        XCTAssertEqual(store.events(for: "a").first?.text, "run the tests")
        store.apply(.event(FlowEvent(id: "a-1", sessionId: "a", kind: "agent", text: "On it")))
        XCTAssertEqual(store.events(for: "a").map(\.id), ["a-0", "a-1"])
    }

    func testHelloAndHarnessesFrameDriveThePicker() {
        let store = FlowStore()
        XCTAssertEqual(store.defaultKind, "claude", "before any hello the composer still has a kind")
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: [], harnesses: [
            FlowHarness(name: "th-code", hidden: true, orderIndex: 0),
            FlowHarness(name: "opencode", installed: false, orderIndex: 1, reason: "not on PATH"),
            FlowHarness(name: "codex", orderIndex: 2),
        ]))
        XCTAssertEqual(store.harnesses.map(\.name), ["opencode", "codex"], "hidden dropped, order kept")
        XCTAssertEqual(store.defaultKind, "codex", "first installed")
        store.apply(.harnesses([FlowHarness(name: "claude", orderIndex: 0), FlowHarness(name: "codex", orderIndex: 1)]))
        XCTAssertEqual(store.harnesses.map(\.name), ["claude", "codex"], "flow.harnesses replaces the list")
        XCTAssertEqual(store.defaultKind, "claude")
        store.reset()
        XCTAssertTrue(store.harnesses.isEmpty)
    }

    func testLocalSteerAndErrors() {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: [s("a", .working)]))
        store.appendLocalSteer(sessionId: "a", text: "also make it idempotent")
        XCTAssertEqual(store.events(for: "a").last?.kind, "user")
        store.apply(.event(FlowEvent(sessionId: "a", kind: "agent", text: "Done.")))
        XCTAssertEqual(store.events(for: "a").map(\.kind), ["user", "agent"])
        store.apply(.error(FlowError(ref: nil, code: "boom", message: "bad")))
        XCTAssertEqual(store.lastError, "boom: bad")
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: []))
        XCTAssertNil(store.lastError, "a fresh hello clears the last error")
    }

    /// th-89eb13: titles abbreviate against the daemon's home once hello says it.
    func testHomeComesFromTheHello() throws {
        let store = FlowStore()
        XCTAssertEqual(store.home, FlowClientRules.remoteHome)
        let raw = #"{"channel":"flow","type":"flow.hello","daemon":{"version":"1","machine_label":"studio","home":"/Users/me"},"sessions":[]}"#
        store.apply(try XCTUnwrap(FlowFrames.decode(Data(raw.utf8))))
        XCTAssertEqual(store.home, "/Users/me")
        let home = FlowSession(id: "h", title: "", project: "/Users/me", worktree: "/Users/me", state: .idle)
        XCTAssertEqual(FlowClientRules.tabTitle(home, home: store.home), "~")
    }

    /// SMOODEV-4136: a hello repeating an id keeps the last row (as Android does)
    /// instead of trapping; an empty `home` is "didn't say"; dismissing the error
    /// banner clears it; a dropped socket ends every page load.
    func testDuplicateIdsEmptyHomeDismissAndEndAllPages() throws {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: [s("a", .working), s("a", .done)]))
        XCTAssertEqual(store.session("a")?.state, .done)

        let raw = #"{"channel":"flow","type":"flow.hello","daemon":{"machine_label":"studio","home":""},"sessions":[]}"#
        store.apply(try XCTUnwrap(FlowFrames.decode(Data(raw.utf8))))
        XCTAssertEqual(store.home, FlowClientRules.remoteHome)

        store.apply(.error(FlowError(ref: nil, code: "harness_unavailable", message: "no opencode")))
        store.dismissError()
        XCTAssertNil(store.lastError)

        XCTAssertTrue(store.beginPage("a", base: .turn, path: "x.rs"))
        store.endAllPages()
        XCTAssertFalse(store.isPageLoading("a", base: .turn, path: "x.rs"))
        XCTAssertTrue(store.beginPage("a", base: .turn, path: "x.rs"), "the page can be asked for again after a drop")
    }

    /// SMOODEV-4136: what the empty board says (twin of Android's EmptyBoardTest).
    func testEmptyBoard() {
        XCTAssertEqual(EmptyBoard.of(connection: .connected, filter: .done, hasSessions: true, useMock: false),
                       EmptyBoard(title: "Nothing in Done", hint: "Other sessions are hidden by the filter.", showAll: true))
        XCTAssertEqual(EmptyBoard.of(connection: .connected, filter: .done, hasSessions: false, useMock: false).title, "No sessions")
        XCTAssertEqual(EmptyBoard.of(connection: .connected, filter: nil, hasSessions: false, useMock: false).hint, "Start one below.")
        XCTAssertEqual(EmptyBoard.of(connection: .connecting, filter: nil, hasSessions: false, useMock: true).title, "Connecting…")
        XCTAssertEqual(EmptyBoard.of(connection: .offline("x"), filter: nil, hasSessions: false, useMock: true).hint, "Is the mock server running?")
        XCTAssertEqual(EmptyBoard.of(connection: .offline("x"), filter: nil, hasSessions: false, useMock: false).hint, "Pair this phone with your Mac to begin.")
        XCTAssertEqual(EmptyBoard.of(connection: .offline("x"), filter: nil, hasSessions: false, useMock: false, tailnet: true).title, "Your Mac doesn't answer")
    }
}
