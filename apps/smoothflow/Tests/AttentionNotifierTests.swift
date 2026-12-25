import XCTest
@testable import SmoothFlow

final class AttentionNotifierTests: XCTestCase {
    private func session(_ reason: AttentionReason?, state: SessionState = .needsYou, detail: String? = nil, resumeAt: String? = nil, pid: Int? = nil) -> Session {
        Session(id: "fs-1", title: "labels column", pearlId: "th-1", state: state,
                attention: reason.map { Attention(reason: $0, detail: detail, resumeAt: resumeAt, requestId: "r", pid: pid) })
    }

    func testPermissionMapsToActionableCategory() {
        let n = AttentionNotifier.notification(for: session(.permission, detail: "git push"), settings: NotifySettings())
        XCTAssertEqual(n?.title, "labels column needs approval")
        XCTAssertEqual(n?.body, "git push")
        XCTAssertEqual(n?.category, AttentionNotifier.categoryPermission)
        XCTAssertEqual(n?.sessionId, "fs-1")
    }

    func testEveryReasonHasASettingThatSilencesIt() {
        let cases: [(AttentionReason, WritableKeyPath<NotifySettings, Bool>)] = [
            (.permission, \.permission), (.question, \.question), (.usageLimit, \.usageLimit), (.crashed, \.crashed), (.held, \.held),
        ]
        for (reason, key) in cases {
            XCTAssertNotNil(AttentionNotifier.notification(for: session(reason), settings: NotifySettings()), "\(reason) on")
            var off = NotifySettings()
            off[keyPath: key] = false
            XCTAssertNil(AttentionNotifier.notification(for: session(reason), settings: off), "\(reason) off")
        }
    }

    func testUsageLimitMentionsResumeTime() {
        let n = AttentionNotifier.notification(for: session(.usageLimit, state: .limited, resumeAt: "2026-09-07T16:00:00Z"), settings: NotifySettings())
        XCTAssertEqual(n?.title, "labels column hit the usage limit")
        XCTAssertTrue(n?.body.contains("resumes") == true, n?.body ?? "")
        XCTAssertEqual(n?.category, AttentionNotifier.categoryGeneric)
    }

    func testHeldFallsBackToPid() {
        let n = AttentionNotifier.notification(for: session(.held, state: .idle, pid: 48122), settings: NotifySettings())
        XCTAssertEqual(n?.body, "pid 48122")
    }

    func testFinishedAndDead() {
        let done = AttentionNotifier.notification(for: session(nil, state: .done), settings: NotifySettings())
        XCTAssertEqual(done?.title, "labels column finished")
        var dead = session(nil, state: .dead)
        dead.exitCode = 137
        XCTAssertEqual(AttentionNotifier.notification(for: dead, settings: NotifySettings())?.title, "labels column died (exit 137)")
        var off = NotifySettings()
        off.finished = false
        XCTAssertNil(AttentionNotifier.notification(for: dead, settings: off))
    }

    func testNothingToSayIsNil() {
        XCTAssertNil(AttentionNotifier.notification(for: session(nil, state: .working), settings: NotifySettings()))
        XCTAssertNil(AttentionNotifier.notification(for: session(.unknown), settings: NotifySettings()))
    }

    func testSettingsRoundTripThroughDefaults() {
        let d = UserDefaults(suiteName: "smoothflow.tests.\(UUID())")!
        var s = NotifySettings()
        s.question = false
        s.sound = false
        s.save(d)
        let back = NotifySettings.load(d)
        XCTAssertEqual(back, s)
        XCTAssertTrue(NotifySettings.load(UserDefaults(suiteName: "smoothflow.tests.empty.\(UUID())")!).permission, "defaults are on")
    }

    // MARK: the board

    private func agent(_ name: String, asks: Bool = true, question: String? = nil, live: Bool = true, terminal: Bool = true) -> Agent {
        Agent(name: name, harness: "claude", isLive: live, isWorking: false, needsYou: asks, ago: "1m", summary: "", hasTerminal: terminal, question: question)
    }

    private func board(_ agents: [Agent], lane: String = "projects") -> Board {
        let card = Board.Card(id: "p", kind: "project", lane: lane, title: "SMOODEV-1: Faster login", who: agents.first, project: nil, helpers: [], done: 2, total: 2)
        return Board(agents: agents, repos: [.init(root: "/r", project: "r", cards: [card])])
    }

    private func news(_ a: Board, _ b: Board, _ s: NotifySettings = NotifySettings(), sessionsWait: Bool = false) -> [BoardNotification] {
        BoardNotification.news(from: a, to: b, settings: s, sessionsWait: sessionsWait)
    }

    func testAnAgentsQuestionCanBeAnsweredInTheNotification() {
        let quiet = board([agent("bob", asks: false)]), asks = board([agent("bob", question: "Which color?")])
        let n = news(quiet, asks)
        XCTAssertEqual(n.map(\.title), ["bob asks · Faster login"])
        XCTAssertEqual(n.first?.body, "Which color?")
        XCTAssertEqual(n.first?.category, AttentionNotifier.categoryQuestion)
        XCTAssertEqual(n.first?.agent, "bob")
        XCTAssertEqual(news(asks, asks), [], "said once")
        XCTAssertEqual(news(asks, board([agent("bob", question: "And the size?")])).count, 1, "another question is news")
        XCTAssertEqual(BoardNotification.settled(from: asks, to: quiet), [BoardNotification.id(asks: "bob")])
        XCTAssertEqual(BoardNotification.settled(from: asks, to: asks), [])
    }

    func testPermissionIsNotToldTwiceForASession() {
        let quiet = board([agent("bob", asks: false, terminal: false)]), asks = board([agent("bob", terminal: false)])
        XCTAssertEqual(news(quiet, asks).first?.title, "bob needs your permission · Faster login")
        XCTAssertEqual(news(quiet, asks).first?.category, AttentionNotifier.categoryGeneric, "nothing to type")
        XCTAssertEqual(news(quiet, asks, sessionsWait: true), [])
        XCTAssertEqual(news(quiet, board([agent("bob", live: false)])), [], "a dead agent waits for nobody")
    }

    func testAFinishedProjectIsNews() {
        let open = board([agent("bob", asks: false)]), done = board([agent("bob", asks: false)], lane: "done")
        XCTAssertEqual(news(open, done).map(\.title), ["Faster login is finished"])
        XCTAssertEqual(news(done, done), [])
    }

    func testBoardNewsFollowsTheSettings() {
        var off = NotifySettings()
        off.question = false; off.permission = false; off.finished = false
        let quiet = board([agent("bob", asks: false)])
        XCTAssertEqual(news(quiet, board([agent("bob", question: "?")], lane: "done"), off), [])
        XCTAssertEqual(news(quiet, board([agent("bob")]), off), [])
    }
}
