@testable import SmoothFlow
import XCTest

/// Projects as folders, the most recently worked in first (SMOODEV-4315).
final class FolderTests: XCTestCase {
    private func agent(_ name: String) -> Agent {
        Agent(name: name, harness: "claude", isLive: true, isWorking: true, needsYou: false, ago: "1m", summary: "", hasTerminal: true)
    }

    private func card(_ id: String, kind: String = "pearl", lane: String = "working", who: Agent? = nil) -> Board.Card {
        Board.Card(id: id, kind: kind, lane: lane, title: id, who: who, project: nil, helpers: [])
    }

    func testAFolderIsAsRecentAsWhatHappenedInIt() {
        let now = Date(timeIntervalSince1970: 100 * 86_400)
        func at(_ id: String, day: Int, kind: String = "project", lane: String = "projects", who: Agent? = nil) -> Board.Card {
            var c = card(id, kind: kind, lane: lane, who: who)
            c.activeAt = day * 86_400
            return c
        }
        var ada = agent("ada"), ivy = agent("ivy"), twice = agent("twice")
        ivy.root = "/new"
        twice.root = "/new"
        twice.session = "s1"
        ada.root = "/busy"
        let b = Board(agents: [ada, ivy, twice, agent("home")], repos: [
            .init(root: "/old", project: "old", cards: (1 ... 6).map { at("o\($0)", day: 40) }, activeAt: 40 * 86_400),
            .init(root: "/busy", project: "busy", cards: [at("goal", day: 10, who: ada), at("stale", day: 9), at("done", day: 99, lane: "done")], activeAt: 98 * 86_400),
            .init(root: "/new", project: "new", cards: [at("t", day: 99, kind: "pearl", lane: "working"), at("left", day: 3, kind: "pearl", lane: "left-unfinished")], activeAt: 99 * 86_400),
            .init(root: "/private/tmp/x", project: "x", cards: [], activeAt: 99 * 86_400),
            .init(root: "/never", project: "never", cards: [], activeAt: 0),
        ])
        let all = b.folders(shown: ["s1"])
        XCTAssertEqual(all.map(\.name), ["new", "busy", "old"], "the most recent first, without experiments and empty ones")
        XCTAssertEqual(all.filter { $0.isRecent(now: now) }.map(\.name), ["new", "busy"])
        XCTAssertEqual(all[0].agents.map(\.name), ["ivy"], "a session with a row of its own is not listed twice")
        XCTAssertEqual(all[0].doing(now: now), "t")
        XCTAssertEqual(all[0].recentWork(now: now).map(\.id), ["t"])
        XCTAssertEqual(all[1].listedGoals(now: now).map(\.card.id), ["goal"], "an old goal somebody is on stays, a stale one doesn't")
        XCTAssertEqual(all[1].listedGoals(now: now, opened: .project(root: "/busy", id: "stale")).map(\.card.id), ["goal", "stale"])
        XCTAssertTrue(all[1].agents.isEmpty, "ada is on the goal")
        XCTAssertEqual(b.homeless().map(\.name), ["home"])
        XCTAssertEqual(all.map { $0.lastActive(now: now) }, ["1d ago", "2d ago", "60d ago"])
    }

    func testTheNewestWorkComesFirstWhicheverFolderItIsIn() {
        let now = Date(timeIntervalSince1970: 100 * 86_400)
        func hours(_ h: Int) -> Int { 100 * 86_400 - h * 3_600 }
        func goal(_ id: String, _ h: Int) -> Board.Card {
            var c = card(id, kind: "project", lane: "projects")
            c.activeAt = hours(h)
            return c
        }
        var gift = agent("gift"), home = agent("home")
        gift.root = "/rager"
        gift.activeAt = hours(3)
        home.activeAt = hours(5)
        let b = Board(agents: [gift, home], repos: [
            .init(root: "/smooth", project: "smooth", cards: [goal("new", 1), goal("mid", 4), goal("ages", 2_000)], activeAt: hours(0)),
            .init(root: "/rager", project: "rager", cards: [], activeAt: hours(3)),
            .init(root: "/docs", project: "docs", cards: [], activeAt: hours(48)),
            .init(root: "/quiet", project: "quiet", cards: [], activeAt: hours(2_000)),
        ])
        XCTAssertEqual(b.work(now: now).map(\.id), ["project /smooth new", "agent gift", "project /smooth mid", "agent home", "folder /docs"])
    }

    func testAnOlderMacTellsAFolderByItsCards() {
        let ada = agent("ada")
        var t = card("t", who: ada)
        t.activeAt = 50
        let b = Board(agents: [ada, agent("ivy")], repos: [.init(root: "/r", project: "r", cards: [t])])
        XCTAssertEqual(b.folders().map(\.activeAt), [50])
        XCTAssertEqual(b.folders().first?.agents.map(\.name), ["ada"])
        XCTAssertEqual(b.homeless().map(\.name), ["ivy"])
    }
}
