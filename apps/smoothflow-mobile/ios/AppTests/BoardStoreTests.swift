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
}
