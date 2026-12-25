@testable import SmoothFlow
import XCTest

/// The approval round-trip as the mock server (apps/smoothflow-mobile/mock)
/// implements it: the phone answers `flow.approve`, drops the card at once, and
/// the engine's `flow.session` confirms working-with-no-attention (or restores
/// the card if the answer was refused). Wire fixtures here are byte-for-byte what
/// the mock sends; mock/server.test.mjs proves the mock end.
@MainActor
final class ApprovalFlowTests: XCTestCase {
    private let pending = #"""
    {"channel":"flow","type":"flow.session","session":{"id":"fs-1","kind":"claude","title":"pearls → sqlite","state":"needs_you",
     "attention":{"reason":"permission","detail":"allow: git push -u origin th-d3e842","request_id":"rq-1"},"unread":true}}
    """#
    private let confirmed = #"""
    {"channel":"flow","type":"flow.session","session":{"id":"fs-1","kind":"claude","title":"pearls → sqlite","state":"working","attention":null,"unread":false}}
    """#

    func testApproveClearsCardThenEngineConfirms() throws {
        let env = FlowEnvironment(store: FlowSettingsStore(defaults: UserDefaults(suiteName: "approval-tests")!))
        let client = FlowClient(env: env)
        client.store.apply(try XCTUnwrap(FlowFrames.decode(Data(pending.utf8))))
        let session = try XCTUnwrap(client.store.session("fs-1"))
        XCTAssertTrue(session.attention?.isPermission == true)
        XCTAssertEqual(client.store.needsYouCount, 1)

        // Answering: the frame the engine receives, and the optimistic local state.
        let frame = FlowOutbound.approve(id: session.id, requestId: session.attention!.requestId!, decision: .allow)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: frame.encode()) as? [String: Any])
        XCTAssertEqual(json["request_id"] as? String, "rq-1")
        client.approve(session: session, decision: .allow)
        XCTAssertNil(client.store.session("fs-1")?.attention)
        XCTAssertEqual(client.store.session("fs-1")?.state, .working)
        XCTAssertEqual(client.store.needsYouCount, 0, "badge drops with the card")

        // The engine's confirmation is idempotent over the optimistic state.
        client.store.apply(try XCTUnwrap(FlowFrames.decode(Data(confirmed.utf8))))
        XCTAssertEqual(client.store.session("fs-1")?.state, .working)
        XCTAssertNil(client.store.session("fs-1")?.attention)
    }

    func testEngineCanRestoreTheCard() throws {
        // A refused decision (say the request expired) comes back as the same
        // needs_you session; the card returns and so does the badge.
        let store = FlowStore()
        store.apply(try XCTUnwrap(FlowFrames.decode(Data(pending.utf8))))
        store.clearAttention(sessionId: "fs-1")
        XCTAssertEqual(store.needsYouCount, 0)
        store.apply(try XCTUnwrap(FlowFrames.decode(Data(pending.utf8))))
        XCTAssertEqual(store.needsYouCount, 1)
        XCTAssertEqual(store.session("fs-1")?.attention?.requestId, "rq-1")
    }

    func testApproveWithoutRequestIdIsANoOp() {
        let env = FlowEnvironment(store: FlowSettingsStore(defaults: UserDefaults(suiteName: "approval-tests-2")!))
        let client = FlowClient(env: env)
        let question = FlowSession(id: "q", title: "q", state: .needsYou, attention: FlowAttention(reason: "question", detail: "which db?"))
        client.store.apply(.session(question))
        client.approve(session: question, decision: .allow)
        XCTAssertEqual(client.store.session("q")?.attention?.reason, "question", "a question isn't answered with Allow — it's answered by steering")
    }
}
