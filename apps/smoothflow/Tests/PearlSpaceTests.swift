import QuartzCore
import XCTest
@testable import SmoothFlow

/// SMOODEV-4313: the pearls as the daemon tells them, and that all of them fit.
final class PearlSpaceTests: XCTestCase {
    private func pearl(_ i: Int, _ project: String) -> Pearl {
        Pearl(id: "th-\(i)", project: project, title: "Pearl \(i)", status: i % 3 == 0 ? .closed : .open, priority: 2, kind: "task", parent: nil,
              created: "2026-12-2\(i % 5)", updated: "2026-12-24")
    }

    /// One big project, some smaller ones and many tiny ones that hang on nothing.
    private var many: SpaceData {
        let sizes = [4800, 1800, 600] + Array(repeating: 6, count: 16)
        var next = 0
        let pearls = sizes.enumerated().flatMap { p, n in (0 ..< n).map { _ in next += 1; return pearl(next, "p\(p)") } }
        return SpaceData(pearls: pearls, links: [])
    }

    func testReadsWhatTheDaemonSends() throws {
        let json = """
        {"projects":[{"name":"smooth","partOf":null,"path":"/code/smooth"},{"name":"group","partOf":null}],
         "pearls":[{"id":"th-1","project":"smooth","title":"A","status":"in_progress","priority":0,"kind":"task","parent":null,"created":"2026-12-01","updated":"2026-12-02"}],
         "links":[{"from":"th-1","to":"th-gone","kind":"part-of","why":"x"}]}
        """
        let data = try JSONDecoder().decode(SpaceData.self, from: Data(json.utf8))
        XCTAssertEqual(data.roots, ["smooth": "/code/smooth"])
        let layout = SpaceLayout.build(from: data)
        XCTAssertEqual(layout.pearls.count, 1)
        XCTAssertEqual(layout.needsYouCount, 0, "an urgent pearl is not one that asks")
        XCTAssertEqual(SpaceLayout.build(from: data, needsYou: ["th-1"]).needsYouCount, 1)
    }

    func testEveryProjectIsInSightInAnyWindow() {
        let layout = SpaceLayout.build(from: many)
        XCTAssertEqual(layout.projects.count, 19, "also those the list of projects leaves out")
        for size in [CGSize(width: 1280, height: 800), CGSize(width: 640, height: 900), CGSize(width: 390, height: 780), CGSize(width: 1800, height: 500)] {
            let pose = layout.homePose(aspect: Float(size.width / size.height))
            for p in layout.projects {
                for edge in [pose.right, -pose.right, pose.up, -pose.up] {
                    let at = pose.project(p.center + edge * p.radius, viewport: size)?.point
                    XCTAssertTrue(at.map { CGRect(origin: .zero, size: size).contains($0) } ?? false, "\(p.name) at \(String(describing: at)) in \(size)")
                }
            }
        }
    }

    func testAPearlSomebodyIsOnOpensWhereTheyAre() {
        let agent = { (name: String, live: Bool) in
            Agent(name: name, harness: "claude", isLive: live, isWorking: true, needsYou: true, ago: "1m", summary: "", hasTerminal: true)
        }
        let card = { (id: String, kind: String, who: Agent?, project: String?) in
            Board.Card(id: id, kind: kind, lane: "working", title: id, who: who, project: project, helpers: [])
        }
        let bob = agent("bob", true), ivy = agent("ivy", true)
        let board = Board(agents: [bob, ivy], repos: [.init(root: "/r", project: "r", cards: [
            card("goal", "project", nil, nil), card("task", "pearl", bob, "goal"), card("own", "pearl", ivy, nil),
            card("left", "pearl", agent("gone", false), nil),
        ])])
        XCTAssertEqual(board.place(ofPearl: "goal"), .project(root: "/r", id: "goal"))
        XCTAssertEqual(board.place(ofPearl: "task"), .project(root: "/r", id: "goal"))
        XCTAssertEqual(board.place(ofPearl: "own"), .agent("ivy"))
        XCTAssertNil(board.place(ofPearl: "left"))
        XCTAssertNil(board.place(ofPearl: "elsewhere"))
        XCTAssertEqual(board.askingPearls, ["task", "own"])
    }

    @MainActor
    func testNamesStayOffEachOtherAndInTheWindow() {
        let long = SpaceData(pearls: (0 ..< 90).map { pearl($0, $0 % 9 == 0 ? "a" : "a-folder-named-after-a-whole-sentence-\($0 % 9)") }, links: [])
        let space = SpaceController(layout: SpaceLayout.build(from: long), playEntrance: false)
        let size = CGSize(width: 700, height: 600)
        space.viewportSize = size
        let labels = space.projectedProjects(in: size)
        XCTAssertGreaterThan(labels.count, 1)
        let boxes = labels.map { l in
            let w = ProjectedProjectLabel.width(of: l.project, compact: l.compact)
            return CGRect(x: l.point.x - w / 2, y: l.point.y - 13, width: w, height: 26)
        }
        for (i, b) in boxes.enumerated() {
            XCTAssertTrue(b.minX >= 0 && b.maxX <= size.width, "\(b)")
            XCTAssertFalse(boxes[(i + 1)...].contains { $0.intersects(b) })
        }
    }

    /// A frame that asks for the next one never lets the phone's main thread go.
    @MainActor
    func testAStillCameraAsksForNothing() {
        let space = SpaceController(layout: SpaceLayout.build(from: SpaceData(pearls: (0 ..< 9).map { pearl($0, "a") }, links: [])), playEntrance: false)
        var asked: [String] = []
        space.onRequestDraw = { asked.append("draw") }
        space.onAnimationStateChange = { asked.append($0 ? "run" : "stop") }
        space.flyToPearl(3)
        let start = CACurrentMediaTime()
        asked = []
        for i in 0 ..< 200 { space.tick(now: start + Double(i) / 60) }
        XCTAssertEqual(asked, ["stop"], "once, when it arrives")
        space.flyHome()
        asked = []
        space.look(deltaX: 1, deltaY: 1)
        XCTAssertEqual(asked, ["stop", "draw"], "a hand ends the flight")
    }

    /// A phone's card covers the lower half.
    @MainActor
    func testOnAPhoneThePearlIsAboveItsCard() throws {
        let space = SpaceController(layout: SpaceLayout.build(from: SpaceData(pearls: (0 ..< 40).map { pearl($0, $0 % 2 == 0 ? "a" : "b") }, links: [])), playEntrance: false)
        let size = CGSize(width: 393, height: 852)
        space.viewportSize = size
        space.reduceMotion = true
        for i in 0 ..< 40 {
            space.flyToPearl(i)
            let at = try XCTUnwrap(space.pose.project(space.layout.pearls[i].position, viewport: size)).point
            XCTAssertTrue((40 ... 353).contains(at.x) && (140 ... 420).contains(at.y), "pearl \(i) at \(at)")
        }
        space.flyToProject(0)
        let at = try XCTUnwrap(space.pose.project(space.layout.projects[0].center, viewport: size)).point
        XCTAssertTrue((140 ... 420).contains(at.y), "project at \(at)")
    }

    @MainActor
    func testTheFarViewFollowsTheWindow() {
        let layout = SpaceLayout.build(from: many)
        let space = SpaceController(layout: layout, playEntrance: false)
        space.viewportSize = CGSize(width: 500, height: 900)
        XCTAssertEqual(space.pose, space.home)
        space.look(deltaX: 40, deltaY: 0)
        let mine = space.pose
        space.viewportSize = CGSize(width: 1500, height: 900)
        XCTAssertEqual(space.pose, mine, "where the person looks is theirs")
    }
}
