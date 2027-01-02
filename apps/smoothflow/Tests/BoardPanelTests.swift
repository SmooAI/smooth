import SwiftUI
import XCTest
@testable import SmoothFlow

/// What the native panels show: stories, jobs, teams and the agents' Markdown.
final class BoardPanelTests: XCTestCase {
    @MainActor
    func testTheChatLeavesRoomForAScrollBarThatTakesSome() {
        XCTAssertEqual(StoryLog<EmptyView>.textWidth(in: 340, style: .overlay), 340)
        let bar = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
        XCTAssertEqual(StoryLog<EmptyView>.textWidth(in: 340, style: .legacy), 340 - bar)
        XCTAssertEqual(StoryLog<EmptyView>.textWidth(in: 4, style: .legacy), 0)
    }

    private func agent(_ name: String, live: Bool = true, asks: Bool = false) -> Agent {
        Agent(name: name, harness: "claude", isLive: live, isWorking: true, needsYou: asks, ago: "1m", summary: "", hasTerminal: true)
    }

    private func card(_ id: String, kind: String = "pearl", title: String? = nil, who: Agent? = nil, project: String? = nil, helpers: [String] = []) -> Board.Card {
        Board.Card(id: id, kind: kind, lane: "working", title: title ?? id, who: who, project: project, helpers: helpers)
    }

    // MARK: a story

    private let story = #"""
    {"id":"th-1","about":"Goal","log":[{"time":"2026-12-24T10:00:00Z","at":"10:00","text":"opened"},{"time":"2026-12-24T12:00:00+01:00","at":"11:00","text":"split"}],
     "tasks":[{"id":"t1","title":"SMOODEV-3: One","is_done":true},{"id":"t2","title":"Two","is_done":false},{"id":"t3","title":"Three","is_done":false}],
     "docs":[],"messages":[
      {"id":"m1","peer":"ada","is_mine":true,"body":"About project th-1 (Login (new)): go on\nplease","at":"10:30","time":"2026-12-24T10:30:00.5Z"},
      {"id":"m2","peer":"ada","is_mine":false,"body":"About project th-1 (x): mine","at":"09:00","time":"2026-12-24T09:00:00Z"}],
     "changes":[],"team":{"lead":{"role":"lead","on":"codex","model":null,"effort":null,"job":""},"helpers":[]},"seats":{"code_review":"eve"}}
    """#

    func testAStoryIsInOneOrderWhateverTheTimeZone() throws {
        let s = try Story.decode(Data(story.utf8))
        XCTAssertEqual(s.lines.map(\.id), ["m2", "log-0", "m1", "log-1"])
        XCTAssertEqual(s.events.map(\.text), ["opened", "split"], "a task's page leaves the messages out")
        XCTAssertEqual(s.lines[0].text, "About project th-1 (x): mine", "what an agent wrote is not touched")
        XCTAssertEqual(s.seats, ["code_review": "eve"], "a role is not a key to rename")
        XCTAssertNil(s.team?.trust)
    }

    func testAnAgentsOwnFilesComeAfterTheDocumentsOnItsWork() throws {
        var work = try Story.decode(Data(story.utf8)), own = work
        work.docs = [.init(name: "plan", by: "ada", content: "shared")]
        own.docs = [.init(name: "plan", by: "ada", content: "own"), .init(name: "notes.md", by: "ada", content: "n")]
        XCTAssertEqual(Story.docs(of: work, and: own).map(\.content), ["shared", "n"], "names stay apart")
        XCTAssertEqual(Story.docs(of: nil, and: own), own.docs)
    }

    func testOwnMessagesLeaveOutWhatIsOnScreenAlready() throws {
        let s = try Story.decode(Data(story.replacingOccurrences(of: "(Login (new))", with: "(Login)").utf8))
        XCTAssertEqual(s.lines.first { $0.id == "m1" }?.text, "go on\nplease")
    }

    func testATabWithNothingInItIsNotShown() {
        func open(_ picked: PanelTab, _ all: [PanelTab], isReading: Bool = false) -> PanelTab { PanelTab.choose(picked, of: all, isReading: isReading).shown }
        XCTAssertEqual(open(.docs, [.messages, .docs]), .docs)
        XCTAssertEqual(open(.docs, [.chat]), .chat)
        XCTAssertEqual(open(.chat, [.messages, .team], isReading: true), .messages, "a project has no conversation of its own")
        XCTAssertEqual(open(.docs, [.chat], isReading: true), .docs, "it may yet have some")
        XCTAssertEqual(PanelTab.choose(.docs, of: [.chat], isReading: true).all, [.chat, .docs])
        XCTAssertEqual(open(.tasks, [.chat, .task]), .task, "a project has tasks, an agent a task")
        XCTAssertEqual(open(.tasks, [.chat]), .chat)
    }

    func testAFoldersPageIsReadAndOnlyLinksToTheWeb() throws {
        let brief = try JSONDecoder().decode(FolderBrief.self, from: Data(#"{"about":"","branch":null,"changed":0,"link":"https://github.com/h/b","pull":{"number":1,"title":"x","url":"file:///etc","state":"open"},"stands":null,"commits":[],"files":[{"path":"/t/a/plan.md","name":"a/plan.md","by":"ada","ago":"now","size":10}]}"#.utf8))
        XCTAssertEqual(brief.siteName, "h/b")
        XCTAssertNil(brief.pullSite)
        XCTAssertNil(brief.changes)
        let file = try XCTUnwrap(brief.files.first)
        XCTAssertEqual(file.title, "plan.md")
        XCTAssertTrue(file.isMarkdown)
        XCTAssertTrue(file.source.hasPrefix("a · ada · just now"), file.source)
    }

    @MainActor
    func testStartFillsInWhatItCan() {
        let form = StartForm()
        XCTAssertFalse(form.canStart)
        form.said = "Build a recipe scaler"
        XCTAssertFalse(form.canStart, "no folder yet")
        form.use(folder: "/w/smooth")
        form.trust = true
        XCTAssertTrue(form.canStart)
        XCTAssertEqual(form.plan(newIn: nil), "⌘↩ starts it in smooth.")
        form.spot = .clone
        XCTAssertFalse(form.trust, "trust was given for the folder, not for somebody's code")
        XCTAssertFalse(form.canStart)
        form.spot = .new
        XCTAssertTrue(form.trust)
        XCTAssertEqual(form.start.folderName, "recipe-scaler")
        XCTAssertEqual(form.plan(newIn: "/w"), "⌘↩ makes /w/recipe-scaler and starts it there.")
        form.trust = false
        form.use(folder: "/w/smooth")
        XCTAssertEqual(form.spot, .folder)
        form.trust = true
        form.use(folder: "/w/smooth")
        XCTAssertTrue(form.trust, "it is the same folder")
        form.use(folder: "/w/other")
        XCTAssertFalse(form.trust)
    }

    func testWhatNeedsSomebodyIsFirstAndDoneIsLast() throws {
        let tasks = try Story.decode(Data(story.utf8)).tasks
        let rows = TasksPage.rows(tasks, cards: [card("t2", who: agent("old", live: false)), card("t3", who: agent("bob", asks: true))])
        XCTAssertEqual(rows.map(\.id), ["t3", "t2", "t1"])
        XCTAssertEqual(rows.map(\.state), [.ask, .quiet, .done])
        XCTAssertNil(rows[1].who, "an agent that stopped is nobody")
    }

    @MainActor
    func testAnOldAnswerNeverUndoesANewOne() throws {
        let stories = Stories()
        let key = Stories.Key(root: "/r", id: "th-1")
        let first = stories.nextTurn(key), second = stories.nextTurn(key)
        var newer = try Story.decode(Data(story.utf8))
        newer.about = "new"
        stories.keep(newer, of: key, turn: second)
        stories.keep(try Story.decode(Data(story.utf8)), of: key, turn: first)
        XCTAssertEqual(stories.known[key]?.about, "new")
    }

    // MARK: jobs

    func testAnAgentsJobIsItsTaskThenItsProjectThenTheOneItHelps() {
        let ada = agent("ada"), bob = agent("bob", asks: true), eve = agent("eve"), ivy = agent("ivy")
        let b = Board(agents: [ada, bob, eve, ivy], repos: [.init(root: "/r", project: "r", cards: [
            card("p", kind: "project", who: ada, helpers: ["bob", "eve"]), card("t", who: bob, project: "p"),
        ])])
        XCTAssertEqual(b.job(of: ada).card?.id, "p")
        XCTAssertEqual(b.job(of: bob).card?.id, "t")
        XCTAssertEqual(b.job(of: bob).project?.id, "p")
        XCTAssertNil(b.job(of: eve).card)
        XCTAssertEqual(b.job(of: eve).about?.id, "p")
        XCTAssertNil(b.job(of: ivy).root)
        XCTAssertEqual(b.asks.map(\.id), ["bob"])
    }

    func testTheNumberOfAProjectIsADetail() {
        XCTAssertEqual(card("th-1", title: "SMOODEV-12: Login").references, "SMOODEV-12 · th-1")
        XCTAssertEqual(card("th-1", title: "Login").references, "th-1")
        XCTAssertEqual(card("th-1").tasksDone, "No tasks yet")
    }

    // MARK: teams

    private let teams = Teams(models: [
        "claude": [.init(id: "claude-opus-5-6", efforts: ["low", "high", "max"]), .init(id: "claude-haiku-5-5", efforts: ["low"])],
        "opencode": [.init(id: "x/y", efforts: [])],
    ], templates: [])

    func testModelsAreNamedTheWayPeopleSayThem() {
        XCTAssertEqual(["claude-opus-5-6", "claude-haiku-4-5-20251001", "gpt-6.3-astra", "openrouter/x-1"].map(Seat.title(ofModel:)),
                       ["Opus 5.6", "Haiku 4.5", "GPT-6.3 Astra", "openrouter/x-1"])
        XCTAssertEqual(Seat(role: "r", on: "codex", model: "gpt-6.3-astra", effort: "high").runsOn, "Codex, GPT-6.3 Astra at high effort")
    }

    func testAModelOrEffortThatNoLongerFitsIsDropped() {
        let was = Seat(role: "r", on: "claude", model: "claude-opus-5-6", effort: "max")
        var haiku = was, open = was, none = was
        haiku.model = "claude-haiku-5-5"
        open.on = "opencode"
        none.model = nil
        XCTAssertNil(teams.fitted(haiku, was: was).effort)
        XCTAssertNil(teams.fitted(open, was: was).model)
        XCTAssertNil(teams.fitted(none, was: was).effort, "only what every model takes")
        XCTAssertEqual(teams.efforts(for: none), ["low"])
        XCTAssertEqual(teams.fitted(was, was: was), was)
    }

    func testHelpersGetNamesOfTheirOwnAndOnlySafeLetters() {
        var t = Team.alone
        for _ in 0 ..< 3 { t.addHelper(on: "claude") }
        XCTAssertEqual(t.helpers.map(\.role), ["build", "design", "review"])
        XCTAssertEqual(SeatFields.role("Code Révïew_2"), "code-r-v-ew-2")
        var same = t
        same.dir = ""
        same.trust = false
        XCTAssertTrue(t.isSame(as: same))
        same.trust = true
        XCTAssertFalse(t.isSame(as: same))
    }

    // MARK: Markdown

    private func plain(_ b: Prose.Block) -> String { String(b.text.characters) }

    func testMarkdownBecomesNativeBlocks() {
        let b = Markdown.parse("# Plan\n\nKeys **first**.\n\n- one\n- two\n  1. inner\n\n> said\n\n```rust\nlet a = 1;\n\nlet b = 2;\n```\n\n---\n")
        XCTAssertEqual(b.map(\.kind), [.heading(1), .text, .text, .text, .text, .quote, .code, .rule])
        XCTAssertEqual(b.map(\.marker), [nil, nil, "•", "•", "1.", nil, nil, nil])
        XCTAssertEqual(b.map(\.indent), [0, 0, 0, 0, 1, 0, 0, 0])
        XCTAssertEqual(plain(b[1]), "Keys first.")
        XCTAssertEqual(plain(b[6]), "let a = 1;\n\nlet b = 2;")
    }

    func testAnItemHasItsMarkerOnce() {
        let b = Markdown.parse("1. first\n\n   more of it\n2. second")
        XCTAssertEqual(b.map(\.marker), ["1.", nil, "2."])
        XCTAssertEqual(b.map(plain), ["first", "more of it", "second"])
    }

    func testATableKeepsItsRows() {
        let b = Markdown.parse("Before\n\n| a | b |\n|---|---|\n| 1 | **2** |\n| 3 | 4 |\n\nAfter")
        XCTAssertEqual(b.count, 3)
        guard case let .table(rows) = b[1].kind else { return XCTFail("\(b)") }
        XCTAssertEqual(rows.map { $0.map { String($0.characters) } }, [["a", "b"], ["1", "2"], ["3", "4"]])
        XCTAssertEqual(plain(b[2]), "After")
    }

    func testPlainTextStaysAsItIs() {
        XCTAssertEqual(Markdown.parse("Which cache?").map(plain), ["Which cache?"])
        XCTAssertEqual(Markdown.parse(""), [])
    }
}
