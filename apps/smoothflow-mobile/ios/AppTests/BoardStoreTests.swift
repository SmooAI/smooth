@testable import SmoothFlow
import XCTest

@MainActor
final class BoardStoreTests: XCTestCase {
    private static let overview = #"{"me":"me","harnesses":["claude"],"agents":[{"name":"bob","harness":"codex","is_live":true,"is_working":false,"needs_you":true,"question":"Which?","ago":"4m","summary":"","has_terminal":true}],"repos":[{"root":"/r","project":"r","cards":[{"id":"p","kind":"project","lane":"projects","title":"SMOODEV-1: Faster login","who":null,"project":null,"helpers":["bob"],"waits_for":[],"ago":"1m","done":0,"total":2}]}]}"#

    func testTheFrameBothWays() throws {
        let sent = try JSONSerialization.jsonObject(with: FlowOutbound.board(ask: "card", with: .object(["id": .string("p")]), seq: 7).encode()) as? NSDictionary
        XCTAssertEqual(sent, ["channel": "flow", "type": "flow.board", "ask": "card", "with": ["id": "p"], "seq": 7])
        guard case let .board(ref, status, data) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.board","ref":7,"status":400,"data":{"error":"no"}}"#.utf8)) else {
            return XCTFail("not a board frame")
        }
        XCTAssertEqual([ref, status], [7, 400])
        XCTAssertThrowsError(try BoardStore.unwrap(status: status, data: data)) { XCTAssertEqual($0 as? BoardStore.Refusal, .init(text: "no")) }
    }

    func testAnAnswerGoesToWhoAskedAboutTheirProject() async throws {
        var asked: [(String, JSONValue)] = []
        let store = BoardStore { what, with in
            asked.append((what, with))
            return Data((what.isEmpty ? Self.overview : #"{"note":"sent"}"#).utf8)
        }
        await store.refresh()
        let bob = try XCTUnwrap(store.board?.asks.first?.who)
        XCTAssertEqual(store.board?.projects.map(\.title), ["Faster login"])
        let result = await store.send("the blue one", to: bob)
        XCTAssertEqual(result, .success(.init(note: "sent", id: nil, root: nil)))
        XCTAssertEqual(asked.map(\.0), ["", "send", ""], "and the board is read again")
        XCTAssertEqual(asked[1].1, .object(["root": .string("/r"), "to": .string("bob"), "body": .string("the blue one"), "about": .string("p")]))
    }

    func testThePearlsAndWhereEachOneOpens() async throws {
        var asked: [(String, JSONValue)] = []
        let store = BoardStore { what, with in
            asked.append((what, with))
            let graph = #"{"projects":[{"name":"r","partOf":null,"path":"/r"}],"pearls":[{"id":"x","project":"r","title":"Quieter","status":"open","priority":2,"kind":"task","parent":null,"created":"2026-12-20","updated":"2026-12-24"}],"links":[]}"#
            return Data((what == "graph" ? graph : what.isEmpty ? Self.overview : #"{"note":"started"}"#).utf8)
        }
        await store.refresh()
        let data = try await store.graph().get()
        XCTAssertEqual(data.pearls.map(\.title), ["Quieter"])
        XCTAssertEqual(data.roots, ["r": "/r"])
        XCTAssertEqual(store.board?.place(ofPearl: "p"), .project(root: "/r", id: "p"))
        XCTAssertNil(store.board?.place(ofPearl: "x"), "nobody is on it")
        _ = await store.start(.init(root: "/r", id: "x"), saying: "go", on: "claude")
        let start = try XCTUnwrap(asked.first { $0.0 == "start" })
        XCTAssertEqual(start.1, .object(["root": .string("/r"), "id": .string("x"), "said": .string("go"), "on": .string("claude")]))
    }

    func testWhatAStartSends() async throws {
        var asked: [(String, JSONValue)] = []
        let store = BoardStore { what, with in
            asked.append((what, with))
            return Data((what.isEmpty ? Self.overview : #"{"root":"/dev/x","agent":"scale-recipes","note":"started"}"#).utf8)
        }
        let codex = Seat(role: "lead", on: "codex", model: "gpt-6.3-astra", effort: "high")
        let answer = await store.begin(Start(said: " go\n", place: .new(" x "), team: Team(lead: codex, helpers: []), trust: true))
        XCTAssertEqual(try answer.get().agent, "scale-recipes")
        XCTAssertEqual(asked[0].1, .object(["said": .string("go"), "folder": .string("x"), "on": .string("codex:gpt-6.3-astra@high"), "trust": .bool(true)]))
        _ = await store.begin(Start(said: "go", place: .clone("a/b")))
        XCTAssertEqual(asked[2].1, .object(["said": .string("go"), "clone": .string("a/b"), "trust": .bool(false)]))
        _ = await store.begin(Start(said: "go", place: .folder("/r"), team: Team(lead: codex, helpers: [codex])))
        guard case let .object(o) = asked[4].1 else { return XCTFail("not an object") }
        XCTAssertNotNil(o["team"], "more than one is a team")
        XCTAssertNil(o["on"])
    }

    func testWhereAStartIs() {
        XCTAssertEqual(Start.suggestedFolder(for: "Build a recipe scaler that prints PDFs, please"), "recipe-scaler-prints")
        XCTAssertEqual(Start.suggestedFolder(for: "¿Qué?"), "qu")
        for from in ["SmooAI/smooth", "https://github.com/SmooAI/smooth.git", "git@github.com:SmooAI/smooth.git/"] {
            XCTAssertEqual(Start(said: "x", place: .clone(from)).folderName, "smooth", from)
        }
        XCTAssertFalse(Start(said: "x", place: .clone(" ")).isReady)
        XCTAssertFalse(Start(said: " ", place: .folder("/r")).isReady)
    }

    func testASearchFindsProjectsAgentsAndPearls() throws {
        let board = try Board.decode(Data(Self.overview.utf8))
        func hits(_ q: String) -> [String] {
            let h = SearchHits.of(PearlFinder.words(q), board: board, sessions: [], home: "/h")
            return h.projects.map(\.card.id) + h.agents.map(\.name)
        }
        XCTAssertEqual(hits("LOGIN fast"), ["p"], "words in any order")
        XCTAssertEqual(hits("bob"), ["p", "bob"], "a project is found by who is on it")
        XCTAssertEqual(hits("smoodev-1"), ["p"])
        XCTAssertEqual(hits(""), ["p", "bob"], "everything, before anything is typed")
        XCTAssertTrue(SearchHits.of(["zzz"], board: board, sessions: [], home: "/h").isEmpty)
        let pearl = { Pearl(id: $0, project: "r", title: "T", status: .closed, priority: 2, kind: "task", parent: nil, created: "", updated: "") }
        XCTAssertEqual(HomeRoute.of(pearl: pearl("p"), root: "/r", on: board), .project(root: "/r", id: "p"))
        XCTAssertEqual(HomeRoute.of(pearl: pearl("x"), root: "/r", on: nil), .pearl(.init(root: "/r", id: "x", title: "T", isFinished: true)))
    }

    func testARefusalIsToldAndALostConnectionKeepsWhatWasKnown() async throws {
        var fails: Error?
        let store = BoardStore { _, _ in
            if let fails { throw fails }
            return Data(Self.overview.utf8)
        }
        await store.refresh()
        fails = CancellationError()
        await store.refresh()
        XCTAssertNotNil(store.board)
        XCTAssertNil(store.problem)
        fails = BoardStore.tooOld
        await store.refresh()
        XCTAssertEqual(store.problem, BoardStore.tooOld.text)
        let bob = try XCTUnwrap(store.board?.agents.first)
        let result = await store.send("hi", to: bob)
        XCTAssertEqual(result, .failure(BoardStore.tooOld))
        store.reset()
        XCTAssertNil(store.board)
    }

    func testAFoldersPageAndItsFiles() async throws {
        var letsFail = false
        let store = BoardStore { what, with in
            switch what {
            case "folder":
                XCTAssertEqual(with, .object(["root": .string("/r")]))
                return Data(#"{"about":"Bills people.","branch":"fix","changed":1,"link":"https://github.com/h/b","pull":{"number":142,"title":"Credits","url":"javascript:alert(1)","state":"open"},"stands":{"text":"Merged","next":null,"from":"ada","ago":"now"},"commits":[],"files":[{"path":"/t/docs/a.pdf","name":"docs/a.pdf","by":null,"ago":"2h","size":2048}]}"#.utf8)
            case "file":
                if letsFail { throw BoardStore.Refusal(text: "too big") }
                return Data(#"{"path":"/t/docs/a.pdf","data":"JVBERg=="}"#.utf8)
            default: return Data(Self.overview.utf8)
            }
        }
        await store.refresh()
        let following = Task { await store.follow(folder: "/r") }
        defer { following.cancel() }
        for _ in 0 ..< 200 where store.folders["/r"] == nil { try await Task.sleep(for: .milliseconds(10)) }
        let brief = try XCTUnwrap(store.folders["/r"])
        XCTAssertEqual([brief.changes, brief.siteName, brief.stands?.source], ["1 file changed", "h/b", "ada, just now"])
        XCTAssertNil(brief.pullSite, "only the web is opened")
        let file = try XCTUnwrap(brief.files.first)
        XCTAssertEqual([file.title, file.kind, file.symbol], ["a.pdf", "pdf", "doc.richtext"])
        XCTAssertTrue(file.source.hasPrefix("docs · 2h ago · "), file.source)
        let data = await store.file(file.path, in: "/r")
        XCTAssertEqual(data, .success(Data("%PDF".utf8)))
        letsFail = true
        let refused = await store.file(file.path, in: "/r")
        XCTAssertEqual(refused, .failure(.init(text: "too big")))
        store.reset()
        XCTAssertTrue(store.folders.isEmpty)
    }

    func testAClosedAgentIsOpenedOnceHoweverOftenItIsTapped() async throws {
        var asked: [String] = []
        var letGo: CheckedContinuation<Void, Never>?
        let store = BoardStore { what, with in
            guard what == "resume" else { return Data(#"{"agents":[],"harnesses":[],"repos":[]}"#.utf8) }
            asked.append(String(decoding: try JSONEncoder().encode(with), as: UTF8.self))
            await withCheckedContinuation { letGo = $0 }
            return Data(#"{"note":"max is back"}"#.utf8)
        }
        let max = Agent(name: "max", harness: "codex", isLive: false, isWorking: false, needsYou: false, ago: "3h", summary: "", hasTerminal: false)
        async let first = store.resume(max)
        while letGo == nil { await Task.yield() }
        XCTAssertEqual(store.resuming, ["max"])
        _ = await store.resume(max)
        letGo?.resume()
        let answer = await first
        XCTAssertEqual(try answer.get().note, "max is back")
        XCTAssertEqual(asked, [#"{"agent":"max"}"#])
        XCTAssertTrue(store.resuming.isEmpty)
    }
}
