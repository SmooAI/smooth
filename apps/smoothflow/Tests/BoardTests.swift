import XCTest
@testable import SmoothFlow

final class BoardTests: XCTestCase {
    private func agent(_ name: String, live: Bool = true, asks: Bool = false, terminal: Bool = true) -> Agent {
        Agent(name: name, harness: "claude", isLive: live, isWorking: true, needsYou: asks, ago: "1m", summary: "", hasTerminal: terminal)
    }

    private func card(_ id: String, kind: String = "pearl", lane: String = "working", who: Agent? = nil, project: String? = nil, helpers: [String] = []) -> Board.Card {
        Board.Card(id: id, kind: kind, lane: lane, title: id, who: who, project: project, helpers: helpers)
    }

    private func tab(_ crew: [Agent]) -> SurfaceTab {
        var t = SurfaceTab(id: 1, place: .project(root: "/r", id: "p"), title: "p")
        t.sync(crew: crew)
        return t
    }

    private func shown(_ t: SurfaceTab) -> [String] { t.panes.compactMap { t.board?.agents[$0] } }

    func testTheFooterCountsTheProjectsAgentsToo() {
        let agents = [agent("a"), agent("b", asks: true), agent("gone", live: false), agent("in a session", terminal: false)]
        XCTAssertEqual(Running.words((1, 0, 0, 2), agents: agents), "1 needs you · 2 working · 2 idle")
        XCTAssertEqual(Running.words((0, 0, 0, 0), agents: []), "Nothing running")
    }

    // MARK: the board

    func testDecodesWhatThePageGets() throws {
        let json = #"""
        {"me":"me","harnesses":["claude"],"agents":[{"name":"ada","harness":"codex","is_live":true,"is_working":false,"needs_you":true,"question":"Which?","ago":"4m","summary":"","has_terminal":true}],
         "repos":[{"root":"/r","project":"r","more":{"done":3},"cards":[{"id":"th-1","kind":"project","lane":"projects","title":"SMOODEV-1: Login","who":null,"project":null,"helpers":["ada"],"waits_for":[],"ago":"1m","done":0,"total":2}]}]}
        """#
        let b = try Board.decode(Data(json.utf8))
        XCTAssertEqual(b.agents[0].runsOn, "Codex", "an older th doesn't say the model")
        let newer = try Board.decode(Data(json.replacingOccurrences(of: #""harness":"codex""#, with: #""harness":"codex","model":"gpt-6.3-astra""#).utf8))
        XCTAssertEqual(newer.agents[0].runsOn, "Codex, GPT-6.3 Astra")
        XCTAssertEqual(b.agents[0].doing, "waiting for you")
        XCTAssertEqual(b.projects.map(\.title), ["Login"])
        XCTAssertEqual(b.projects[0].crew.map(\.name), ["ada"], "a helper without a task is on the project")
        XCTAssertTrue(b.projects[0].needsYou)
    }

    func testProjectsWithAgentsComeFirstAndFinishedOnesLast() {
        let ada = agent("ada"), bob = agent("bob"), ivy = agent("ivy")
        let b = Board(agents: [ada, bob, ivy], repos: [
            .init(root: "/a", project: "a", cards: [card("done", kind: "project", lane: "done", who: ada), card("still", kind: "project")]),
            .init(root: "/b", project: "b", cards: [card("login", kind: "project", who: ada), card("t", who: bob, project: "login"), card("u", who: agent("old", live: false), project: "login")]),
        ])
        XCTAssertEqual(b.projects.map(\.card.id), ["login", "still", "done"])
        XCTAssertEqual(b.projects[0].crew.map(\.name), ["ada", "bob"], "the leader first, nobody who has stopped")
        XCTAssertEqual(b.alone.map(\.name), ["ivy"])
        XCTAssertEqual(b.home(of: "bob"), .project(root: "/b", id: "login"))
        XCTAssertEqual(b.home(of: "ivy"), .agent("ivy"))
    }

    func testTheMostRecentProjectComesFirstWhicheverRepoItIsIn() {
        func at(_ id: String, _ time: Int?, lane: String = "projects", who: Agent? = nil) -> Board.Card {
            var c = card(id, kind: "project", lane: lane, who: who)
            c.activeAt = time
            return c
        }
        let ada = agent("ada")
        let b = Board(agents: [ada], repos: [
            .init(root: "/a", project: "a", cards: [at("old", 10, who: ada), at("new", 30), at("done", 99, lane: "done")]),
            .init(root: "/b", project: "b", cards: [at("mid", 20)]),
        ])
        XCTAssertEqual(b.projects.map(\.card.id), ["new", "mid", "old", "done"])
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

    func testHelpersStandBelowTheAgentThatStartedThem() {
        func made(_ name: String, by: String? = nil, at: Int = 0) -> Agent {
            var a = agent(name)
            (a.startedBy, a.activeAt) = (by, at)
            return a
        }
        func list(_ agents: [Agent]) -> [String] {
            Board(agents: agents, repos: []).work().map { w in
                guard case let .agent(a, _, helpers) = w else { return "?" }
                return ([a.name] + helpers.map(\.name)).joined(separator: " ")
            }
        }
        XCTAssertEqual(list([made("app", at: 1), made("ux", by: "app", at: 9), made("art", by: "ux"), made("else", at: 5)]), ["app ux art", "else"], "and lift it up")
        XCTAssertEqual(list([made("ux", by: "gone")]), ["ux"])
        XCTAssertEqual(list([made("a", by: "b", at: 2), made("b", by: "a", at: 1)]), ["a", "b"], "nobody is lost in a circle")
    }

    func testHelpersOfAProjectsAgentsAreOnTheProject() {
        var goal = card("goal", kind: "project", lane: "projects", who: agent("ada"))
        goal.activeAt = 1
        var other = card("other", kind: "project", lane: "projects", who: agent("bob"))
        other.activeAt = 1
        var bob = agent("bob"), eve = agent("eve"), art = agent("art")
        (bob.startedBy, eve.startedBy, art.startedBy) = ("ada", "ada", "eve")
        let b = Board(agents: [agent("ada"), bob, art, eve], repos: [.init(root: "/r", project: "r", cards: [goal, other])])
        XCTAssertEqual(b.projects.map { $0.crew.map(\.name) }, [["ada", "eve", "art"], ["bob"]], "bob has a project already")
        XCTAssertEqual(b.alone, [])
        XCTAssertEqual(b.home(of: "art"), b.projects[0].place)
    }

    func testClosedAgentsStandAmongTheWorkAndTheRestAreAFoldAway() throws {
        let now = Date(timeIntervalSince1970: 100 * 86_400)
        func closed(_ name: String, _ hoursAgo: Int, root: String? = "/r", session: String? = nil) -> Agent {
            var a = agent(name)
            a.isLive = false
            a.isWorking = false
            a.hasTerminal = false
            a.ago = "\(hoursAgo)h"
            a.root = root
            a.session = session
            a.activeAt = 100 * 86_400 - hoursAgo * 3_600
            return a
        }
        var ada = agent("ada")
        ada.root = "/r"
        ada.activeAt = 100 * 86_400 - 2 * 3_600
        var b = Board(agents: [ada], repos: [
            .init(root: "/r", project: "r", cards: [], activeAt: 100 * 86_400),
            .init(root: "/only", project: "only", cards: [], activeAt: 100 * 86_400),
        ])
        XCTAssertEqual(b.work(now: now).map(\.id), ["folder /only", "agent ada"], "an older th tells of none")

        b.closed = [closed("max", 1), closed("ada", 1), closed("row", 1, session: "s1"), closed("sam", 3, root: "/only"), closed("home", 4, root: nil)]
        XCTAssertEqual(b.work(shown: ["s1"], now: now).map(\.id), ["agent max", "agent ada", "agent sam", "agent home"],
                       "by time, not twice, and in place of the folder's own line")
        XCTAssertEqual(b.work(shown: ["s1"], now: now).first, .agent(closed("max", 1), folder: "r", helpers: []))
        XCTAssertEqual(b.known("max")?.doing, "closed 1h ago")
        XCTAssertNil(b.agent("max"), "it does not run")
        XCTAssertEqual(b.known("ada")?.isLive, true, "a running one comes before a closed one of that name")

        b.closed = (1 ... 9).map { closed("c\($0)", $0) }
        XCTAssertEqual(b.work(now: now).filter { $0.id.hasPrefix("agent c") }.count, Board.closedListed)
        XCTAssertEqual(b.earlierAgents().map(\.name), ["c7", "c8", "c9"])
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

    func testAKeyIsLeftOutOfATitleUnlessItIsAllThereIs() {
        XCTAssertEqual(["SMOODEV-12: Fix the login", "Fix: the login", "SMOODEV-12:"].map(WorkName.of), ["Fix the login", "Fix: the login", "SMOODEV-12:"])
    }

    // MARK: a project's tab

    func testEveryoneGetsAPaneAndTheLeaderIsLeft() throws {
        let t = tab([agent("ada"), agent("bob"), agent("eve")])
        XCTAssertEqual(shown(t), ["ada", "bob", "eve"])
        XCTAssertEqual(t.focusedAgent, "ada")
        XCTAssertNil(t.zoomed)
        let f = t.root.frames(in: CGRect(x: 0, y: 0, width: 100, height: 100))
        XCTAssertEqual(try XCTUnwrap(f[t.panes[0]]), CGRect(x: 0, y: 0, width: 60, height: 100))
        XCTAssertEqual(try XCTUnwrap(f[t.panes[1]]).height, 50, accuracy: 0.01)
    }

    /// The numbers in the model must be what is on screen, also for a divider
    /// inside a divider, and after one agent filled the tab.
    @MainActor
    func testThePanesOnScreenHaveTheirSizes() throws {
        let crew = [agent("ada"), agent("bob"), agent("eve")]
        var t = tab(crew)
        // As a tab opens: far too low, then its real size.
        let v = PaneTreeView(frame: CGRect(x: 0, y: 0, width: 1000, height: 24))
        v.onFractionChanged = { f, _, _ in XCTFail("nobody moved a divider: \(f)") }
        let w = NSWindow(contentRect: v.frame, styleMask: [.borderless], backing: .buffered, defer: true)
        w.isReleasedWhenClosed = false
        w.contentView = v
        func check(_ when: String) {
            v.layoutSubtreeIfNeeded()
            let size = t.panes.map { v.pane($0).frame.size }
            XCTAssertEqual(size[0].width, 600, accuracy: 3, when)
            XCTAssertEqual(size[1].height, 400, accuracy: 3, when)
            XCTAssertEqual(size[2].height, 400, accuracy: 3, when)
        }
        v.apply(root: t.root, focused: t.focused, zoomed: nil)
        w.setContentSize(CGSize(width: 1000, height: 800))
        check("first")
        t.show(only: "bob")
        t.sync(crew: crew)
        v.apply(root: t.root, focused: t.focused, zoomed: t.zoomed)
        v.layoutSubtreeIfNeeded()
        t.show(only: nil)
        t.sync(crew: crew)
        v.apply(root: t.root, focused: t.focused, zoomed: t.zoomed)
        check("after one filled the tab")
    }

    func testManyHelpersStandInTwoEvenColumns() {
        let t = tab((0 ..< 6).map { agent("a\($0)") })
        let f = t.root.frames(in: CGRect(x: 0, y: 0, width: 120, height: 120))
        let helpers = t.panes.dropFirst().compactMap { f[$0] }
        XCTAssertEqual(Set(helpers.map { $0.minX.rounded() }).count, 2)
        XCTAssertTrue(helpers.allSatisfy { $0.height >= 39 && $0.width >= 29 }, "\(helpers)")
    }

    func testOneAgentFillsTheTabAndEveryoneComesBack() {
        let crew = [agent("ada"), agent("bob"), agent("eve")]
        var t = tab(crew)
        let root = t.root
        t.show(only: "bob")
        t.sync(crew: crew)
        XCTAssertEqual(t.board?.agents[t.zoomed!], "bob")
        XCTAssertEqual(t.focusedAgent, "bob")
        XCTAssertEqual(t.board?.subject, .agent("bob"), "the panel beside it is about bob")
        t.show(only: nil)
        t.sync(crew: crew)
        XCTAssertNil(t.zoomed)
        XCTAssertEqual(t.root, root, "nobody moved")
        XCTAssertEqual(t.board?.subject, .project(root: "/r", id: "p"))
    }

    func testAProjectOfOneIsStillAboutTheProjectUntilTheAgentIsOpened() {
        var t = tab([agent("ada")])
        XCTAssertEqual(t.board?.subject, .project(root: "/r", id: "p"))
        t.show(only: "ada")
        t.sync(crew: [agent("ada")])
        XCTAssertNil(t.zoomed, "there is nothing to zoom out of")
        XCTAssertEqual(t.board?.subject, .agent("ada"))
    }

    func testPanesFollowWhoIsOnItAndKeepTheirTerminals() {
        var t = tab([agent("ada")])
        let ada = t.panes[0]
        t.sync(crew: [agent("ada"), agent("bob")])
        XCTAssertEqual(shown(t), ["ada", "bob"])
        XCTAssertEqual(t.panes[0], ada, "the same pane, so the same terminal view")
        t.root = t.root.settingFraction(0.3, between: t.panes[0], and: t.panes[1])
        let moved = t.root
        t.sync(crew: [agent("ada", asks: true), agent("bob")])
        XCTAssertEqual(t.root, moved, "a divider somebody moved stays")
        t.show(only: "bob")
        t.sync(crew: [agent("ada")])
        XCTAssertEqual(shown(t), ["ada"])
        XCTAssertNil(t.board?.only, "bob is gone, so everybody is back")
        XCTAssertEqual(t.panes[0], ada)
    }

    func testAClosedPaneStaysClosedUntilTheProjectIsOpenedAgain() {
        let crew = [agent("ada"), agent("bob")]
        var t = tab(crew)
        t.board?.closed.insert("bob")
        t.sync(crew: crew)
        t.sync(crew: crew)
        XCTAssertEqual(shown(t), ["ada"])
        t.show(only: "bob")
        t.sync(crew: crew)
        XCTAssertEqual(t.focusedAgent, "bob", "asking for bob by name brings bob back")
        t.board?.closed.insert("ada")
        t.show(only: nil)
        t.sync(crew: crew)
        XCTAssertEqual(shown(t), ["ada", "bob"])
    }

    func testAnAgentInAWindowOfItsOwnIsWatchedNextToTheRest() {
        XCTAssertEqual(shown(tab([agent("ada"), agent("ivy", terminal: false)])), ["ada", "ivy"])
    }

    func testAnAgentThatHasStoppedOnlyShowsWhenAskedForOrAlone() {
        let gone = agent("ivy", live: false, terminal: false)
        let crew = [agent("ada"), gone]
        var t = tab(crew)
        XCTAssertEqual(shown(t), ["ada"])
        t.show(only: "ivy")
        t.sync(crew: crew)
        XCTAssertEqual(t.board?.agents[t.zoomed!], "ivy")
        XCTAssertEqual(shown(tab([gone])), ["ivy"])
    }

    func testNobodyLeavesOneEmptyPane() {
        var t = tab([agent("ada"), agent("bob")])
        t.sync(crew: [])
        XCTAssertEqual(t.panes.count, 1)
        XCTAssertEqual(shown(t), [])
        let root = t.root
        t.sync(crew: [])
        XCTAssertEqual(t.root, root)
        t.sync(crew: [agent("eve")])
        XCTAssertEqual(shown(t), ["eve"])
    }

    // MARK: terminals beside agents

    private func frame(_ t: SurfaceTab, _ pane: PaneID) -> CGRect { t.root.frames(in: CGRect(x: 0, y: 0, width: 100, height: 100))[pane] ?? .zero }

    func testASplitStaysInTheTabBesideItsAgent() {
        let crew = [agent("ada"), agent("bob")]
        var t = tab(crew)
        let ada = t.panes[0]
        let shell = t.splitTerminal(.right)
        t.sessions[shell] = "fs-1"
        t.sync(crew: crew)
        XCTAssertEqual(t.panes.count, 3)
        XCTAssertEqual(t.focused, shell, "the keyboard goes to the new terminal")
        XCTAssertEqual(t.focusedParent, "ada")
        XCTAssertEqual(frame(t, shell).minX, frame(t, ada).maxX, accuracy: 0.01)
        let root = t.root
        t.sync(crew: crew, children: [("fs-1", "ada")])
        XCTAssertEqual(t.root, root, "a look at the board moves nothing")
        // Split off from a terminal: the same agent's.
        let second = t.splitTerminal(.down)
        XCTAssertEqual(t.board?.terminals[second], "ada")
    }

    func testOneAgentIsShownWithItsTerminalsAndTheOthersComeBack() {
        let crew = [agent("ada"), agent("bob")]
        var t = tab(crew)
        t.show(only: "bob")
        t.sync(crew: crew)
        let shell = t.splitTerminal(.down)
        t.sessions[shell] = "fs-1"
        t.sync(crew: crew)
        XCTAssertEqual(shown(t), ["bob"])
        XCTAssertEqual(t.panes.count, 2)
        XCTAssertNil(t.zoomed)
        XCTAssertEqual(t.focused, shell)
        t.show(only: nil)
        t.sync(crew: crew)
        XCTAssertEqual(shown(t), ["ada", "bob"])
        XCTAssertTrue(t.panes.contains(shell))
        t.show(only: "ada")
        t.sync(crew: crew)
        XCTAssertEqual(t.board?.agents[t.zoomed!], "ada", "ada has no terminals, so nobody moves")
        XCTAssertEqual(t.focusedAgent, "ada")
    }

    func testTerminalsOutliveTheirAgentAndComeBackWithIt() {
        var t = tab([agent("ada")])
        let shell = t.splitTerminal(.right)
        t.sessions[shell] = "fs-1"
        t.sync(crew: [])
        XCTAssertEqual(t.panes, [shell])
        t.sync(crew: [agent("ada")])
        XCTAssertEqual(shown(t), ["ada"])
        XCTAssertEqual(t.panes.count, 2)

        // After a relaunch, or in a new tab.
        var again = tab([agent("ada")])
        again.sync(crew: [agent("ada")], children: [("fs-1", "ada"), ("fs-2", "ada")])
        XCTAssertEqual(again.panes.count, 3)
        XCTAssertEqual(Set(again.sessions.values), ["fs-1", "fs-2"])
        XCTAssertEqual(again.focusedAgent, "ada")
    }

    func testAClosedTerminalStaysClosedUntilItsAgentIsOpenedAgain() {
        let crew = [agent("ada")], children = [(session: "fs-1", agent: "ada")]
        var t = tab(crew)
        t.sync(crew: crew, children: children)
        t.focused = t.sessions.first!.key
        XCTAssertTrue(t.closeFocused())
        t.sync(crew: crew, children: children)
        XCTAssertEqual(t.panes.count, 1)
        XCTAssertEqual(t.focusedAgent, "ada")
        t.show(only: "ada")
        t.sync(crew: crew, children: children)
        XCTAssertEqual(t.panes.count, 2)
    }

    func testAProjectsTabComesBackAfterARelaunch() throws {
        var t = tab([agent("ada"), agent("bob")])
        t.show(only: "bob")
        var plain = SurfaceTab(id: 2, pane: PaneID.next())
        plain.sessions[plain.focused] = "fs-1"
        let data = try JSONEncoder().encode(SavedLayout([t, plain], active: 0))
        let saved = try JSONDecoder().decode(SavedLayout.self, from: data)
        XCTAssertEqual(saved.version, 1, "an older build can still read it")
        var back = try XCTUnwrap(saved.restore(firstTabId: 5)).tabs[0]
        XCTAssertEqual(back.board?.place, .project(root: "/r", id: "p"))
        back.sync(crew: [agent("ada"), agent("bob")])
        XCTAssertEqual(back.board?.agents[try XCTUnwrap(back.zoomed)], "bob")
        XCTAssertNil(try XCTUnwrap(saved.restore(firstTabId: 5)).tabs[1].board)
    }

    // MARK: addresses

    private let endpoint = DaemonAddress.Endpoint(host: "127.0.0.1", port: 80, token: "a+b&c")

    func testTheTerminalAddressKeepsNamesAndTokensWhole() {
        let url = AgentTerminal.url(endpoint, agent: "build x", cols: 91, rows: 17)
        XCTAssertEqual(url.absoluteString, "ws://127.0.0.1:80/api/board/terminal?agent=build%20x&cols=91&rows=17&token=a%2Bb%26c")
    }

    func testAFolderNameReachesTheDaemonWhole() {
        let url = BoardStore.url(endpoint, "card", [URLQueryItem(name: "root", value: "/a b/c&d+e")])
        XCTAssertEqual(url.absoluteString, "http://127.0.0.1:80/api/board/card?root=/a%20b/c%26d%2Be")
        XCTAssertEqual(BoardStore.url(endpoint, "").absoluteString, "http://127.0.0.1:80/api/board", "the token is a header, never in the address")
    }

    func testProblemsAreSaidInWords() {
        XCTAssertEqual(BoardStore.explain(status: 503, body: Data(#"{"error":"This th is too old for the board. Update it."}"#.utf8)), "This th is too old for the board. Update it.")
        XCTAssertTrue(BoardStore.explain(status: 404, body: Data()).contains("too old"))
        XCTAssertEqual(BoardStore.explain(status: 404, body: Data(#"{"error":"no such repo on the board"}"#.utf8)), "no such repo on the board")
        XCTAssertTrue(BoardStore.explain(status: 500, body: Data("oops".utf8)).contains("500"))
    }

    func testReconnectingSlowsDown() {
        XCTAssertEqual((1 ... 7).map(AgentTerminal.delay), [1, 2, 4, 8, 10, 10, 10])
    }

    // MARK: palette and keys

    func testThePaletteFindsProjectsAndAgents() {
        let b = Board(agents: [agent("ada"), agent("bob", asks: true)], repos: [.init(root: "/r", project: "r", cards: [card("Login", kind: "project", who: agent("ada"))])])
        let items = CommandPalette.board(b)
        XCTAssertEqual(items.map(\.title), ["Login", "ada", "bob"])
        XCTAssertEqual(CommandPalette.filter(items, query: "bob").first?.target, .board(.agent("bob")))
        XCTAssertEqual(CommandPalette.board(nil), [])
    }

    func testActionsOnAHiddenSessionAreMarked() {
        for a in [FlowAction.kill, .killResume, .allow, .deny, .closeOut, .steerAll] { XCTAssertTrue(a.needsSession, a.rawValue) }
        for a in [FlowAction.overview, .zoomPane, .closePane, .newShell, .commandPalette] { XCTAssertFalse(a.needsSession, a.rawValue) }
    }
}
