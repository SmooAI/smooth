@testable import SmoothFlow
import XCTest

/// th-26f5b9: the Diff tab's wire codec, its slice of the store, and the
/// scalar-offset styling. Twin of Android's DiffTest.
@MainActor
final class DiffTests: XCTestCase {
    /// The engine's shape (and the mock's): empty arrays / false flags omitted,
    /// offsets in Unicode scalars, noise stubbed, a budget stub.
    private let wire = #"""
    {"channel":"flow","type":"flow.diff","id":"fs-1","base":"uncommitted","diff":{
      "base":"uncommitted","from":{"ref":"aaa","label":"HEAD"},"to":{"ref":"bbb","label":"worktree"},
      "files":[
        {"path":"src/lib.rs","status":"modified","language":"Rust","added":1,"deleted":1,"hunks":[
          {"id":"h1","old_start":1,"old_lines":2,"new_start":1,"new_lines":2,"section":"fn main() {","lines":[
            {"kind":"ctx","old":1,"new":1,"text":"let a = 1;","syntax":[[0,3,0],[8,9,3]]},
            {"kind":"del","old":2,"text":"let café = 2;","words":[[11,12]]},
            {"kind":"add","new":2,"text":"let café = 3;","words":[[11,12]],"no_eol":true}
          ],"staged":true}]},
        {"path":"Cargo.lock","status":"modified","added":40,"deleted":2,"noise":"lockfile","collapsed_by_default":true,"hunks_omitted":"collapsed"},
        {"path":"docs/big.md","status":"modified","added":900,"deleted":3,"hunks_omitted":"budget"},
        {"path":"logo.png","status":"added","binary":true,"added":0,"deleted":0}
      ],
      "added":941,"deleted":6,"truncated":true,"files_omitted":2,"legend":["keyword","string","comment","number"]}}
    """#

    private func decoded() throws -> DiffPayload {
        guard case let .diff(id, base, path, d) = FlowFrames.decode(Data(wire.utf8)) else {
            XCTFail("not decoded as flow.diff")
            throw XCTSkip("decode failed")
        }
        XCTAssertEqual(id, "fs-1")
        XCTAssertEqual(base, .uncommitted)
        XCTAssertNil(path)
        return d
    }

    func testDecodesTheEngineWire() throws {
        let d = try decoded()
        XCTAssertEqual(d.files.count, 4)
        XCTAssertEqual([d.added, d.deleted, d.filesOmitted], [941, 6, 2])
        XCTAssertTrue(d.truncated)
        let h = d.files[0].hunks[0]
        XCTAssertTrue(h.staged)
        XCTAssertEqual(h.header, "@@ -1,2 +1,2 @@ fn main() {")
        XCTAssertEqual(h.lines[1].kind, .del)
        XCTAssertEqual(h.lines[1].words, [[11, 12]])
        XCTAssertTrue(h.lines[2].noEol)
        XCTAssertEqual(d.files[1].hunksOmitted, "collapsed")
        XCTAssertTrue(d.files[1].collapsedByDefault, "snake_case keys decode — not renamed by convertFromSnakeCase first")
        XCTAssertEqual(d.files[2].hunksOmitted, "budget")
        XCTAssertTrue(d.files[3].binary)
        XCTAssertEqual(d.files[3].badge, "A")

        XCTAssertEqual(FlowFrames.decode(Data(#"{"type":"flow.diff.changed","id":"fs-1"}"#.utf8)), .diffChanged(id: "fs-1"))
        guard case let .diffResult(r) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.diff.result","id":"fs-1","action":"revert","hunk_id":"h1","file":"a.rs"}"#.utf8))
        else { return XCTFail("flow.diff.result") }
        XCTAssertEqual(r, DiffResult(id: "fs-1", action: "revert", hunkId: "h1", file: "a.rs", message: nil))
        XCTAssertNil(FlowFrames.decode(Data(#"{"type":"flow.diff","id":"x","base":"main","diff":{}}"#.utf8)), "an unknown base is not a frame we know")
    }

    func testOutboundFramesCarryBaseAndSeq() throws {
        func obj(_ f: FlowOutbound) throws -> [String: Any] {
            try XCTUnwrap(JSONSerialization.jsonObject(with: f.encode()) as? [String: Any])
        }
        let diff = try obj(.diff(id: "fs-1", base: .branch, path: nil, seq: 3))
        XCTAssertEqual(diff["type"] as? String, "flow.diff")
        XCTAssertEqual(diff["channel"] as? String, "flow")
        XCTAssertEqual(diff["base"] as? String, "branch")
        XCTAssertTrue(diff["path"] is NSNull)
        XCTAssertEqual(diff["seq"] as? Int, 3)
        XCTAssertEqual(try obj(.diff(id: "fs-1", base: .turn, path: "Cargo.lock", seq: 4))["path"] as? String, "Cargo.lock")
        let revert = try obj(.diffRevert(id: "fs-1", base: .turn, hunkId: "h1", seq: 5))
        XCTAssertEqual([revert["type"] as? String, revert["base"] as? String, revert["hunk_id"] as? String], ["flow.diff.revert", "turn", "h1"])
        XCTAssertEqual(try obj(.diffStage(id: "fs-1", hunkId: "h1", seq: 6))["base"] as? String, "uncommitted", "stage is an index operation")
        XCTAssertEqual(try obj(.diffUnstage(id: "fs-1", hunkId: "h1", seq: 7))["type"] as? String, "flow.diff.unstage")
        let comments = [
            DiffComment(file: "a.rs", hunkId: "h1", range: 3 ... 5, text: "why?"),
            DiffComment(file: "b.rs", hunkId: "h2", range: 9 ... 9, side: "old", text: "keep this"),
            DiffComment(file: "c.rs", text: "general"),
        ]
        let review = try obj(.diffReview(id: "fs-1", base: .turn, comments: comments, seq: 8))
        XCTAssertEqual(review["type"] as? String, "flow.diff.review")
        let sent = try XCTUnwrap(review["comments"] as? [[String: Any]])
        XCTAssertEqual(sent[0]["line_range"] as? [Int], [3, 5])
        XCTAssertEqual(sent[0]["hunk_id"] as? String, "h1")
        XCTAssertEqual(sent[1]["side"] as? String, "old")
        XCTAssertNil(sent[2]["line_range"], "a file comment has no range")
        XCTAssertEqual(comments.map(\.location), ["a.rs:3-5", "b.rs:9", "c.rs"])
    }

    func testStoreFoldsPagesResultsAndForgetsWithTheSession() throws {
        let store = FlowStore()
        store.apply(.hello(daemon: FlowDaemonInfo(), sessions: [
            FlowSession(id: "fs-1", title: "t", state: .working), FlowSession(id: "sh", kind: "shell", title: "s", state: .working),
        ]))
        XCTAssertEqual(store.diffBase("fs-1"), .turn, "an agent opens on its last turn")
        XCTAssertEqual(store.diffBase("sh"), .uncommitted, "a shell on its uncommitted work")
        store.setDiffBase("fs-1", .uncommitted)
        XCTAssertEqual(store.diffBase("fs-1"), .uncommitted, "the pick is remembered per session")

        let listing = try decoded()
        store.apply(.diff(id: "fs-1", base: .uncommitted, path: nil, diff: listing))
        XCTAssertTrue(store.beginPage("fs-1", base: .uncommitted, path: "docs/big.md"))
        XCTAssertFalse(store.beginPage("fs-1", base: .uncommitted, path: "docs/big.md"), "one request per page, not one per render")

        let page = DiffPayload(base: .uncommitted, files: [
            DiffFile(path: "docs/big.md", added: 900, deleted: 3, hunks: [DiffHunk(id: "hb", lines: [DiffLine(kind: .add, new: 1, text: "x")])]),
        ])
        store.apply(.diff(id: "fs-1", base: .uncommitted, path: "docs/big.md", diff: page))
        let merged = try XCTUnwrap(store.diff("fs-1", base: .uncommitted))
        XCTAssertEqual(merged.files.count, 4, "a page replaces its file, nothing else")
        XCTAssertEqual(merged.files[2].hunks.map(\.id), ["hb"])
        XCTAssertNil(merged.files[2].hunksOmitted)
        XCTAssertEqual(merged.added, 941, "the listing's totals stand")
        XCTAssertFalse(store.isPageLoading("fs-1", base: .uncommitted, path: "docs/big.md"))

        // Viewed keys follow the change: a new hunk id brings the file back unviewed.
        let f = merged.files[0]
        store.toggleViewed("fs-1", f)
        XCTAssertTrue(store.isViewed("fs-1", f))
        var changed = f
        changed.hunks[0].id = "h1-again"
        XCTAssertFalse(store.isViewed("fs-1", changed))

        store.addComment("fs-1", DiffComment(file: "src/lib.rs", hunkId: "h1", range: 2 ... 2, text: "x"))
        store.apply(.diffResult(DiffResult(id: "fs-1", action: "revert", hunkId: "h1", file: "src/lib.rs")))
        XCTAssertEqual(store.diffNotices["fs-1"]?.text, "Reverted a hunk in src/lib.rs.")
        XCTAssertEqual(store.comments("fs-1").count, 1, "a hunk action keeps the pending review")
        store.apply(.diffResult(DiffResult(id: "fs-1", action: "review", message: "Code review…")))
        XCTAssertTrue(store.comments("fs-1").isEmpty, "a sent review clears the pending comments")
        XCTAssertEqual(store.diffNotices["fs-1"]?.isError, false)

        store.dropDiffs("fs-1", except: nil)
        XCTAssertNil(store.diff("fs-1", base: .uncommitted))
        store.apply(.diff(id: "fs-1", base: .turn, path: nil, diff: listing))
        XCTAssertNil(store.diff("fs-1", base: .turn), "a reply for a base the user moved off is dropped")
        store.apply(.diff(id: "fs-1", base: .uncommitted, path: nil, diff: listing))
        store.apply(.sessionRemoved(id: "fs-1"))
        XCTAssertNil(store.diff("fs-1", base: .uncommitted), "diffs die with the session")
    }

    func testCommentAnchorsTheLastLineOfItsRangeOnItsSide() throws {
        let f = try decoded().files[0]
        let onAdd = DiffComment(file: f.path, hunkId: "h1", range: 1 ... 2, text: "x")
        XCTAssertTrue(DiffRules.anchors(onAdd, in: f, hunk: 0, line: 2), "new line 2 is the add")
        XCTAssertFalse(DiffRules.anchors(onAdd, in: f, hunk: 0, line: 1), "the del has no new number")
        let onDel = DiffComment(file: f.path, hunkId: "h1", range: 2 ... 2, side: "old", text: "x")
        XCTAssertTrue(DiffRules.anchors(onDel, in: f, hunk: 0, line: 1))
        XCTAssertFalse(DiffRules.anchors(DiffComment(file: f.path, hunkId: "other", range: 2 ... 2, text: "x"), in: f, hunk: 0, line: 2))
        XCTAssertEqual(f.hunks[0].lines[1].anchor?.side, "old")
        XCTAssertEqual(f.hunks[0].lines[2].anchor?.number, 2)
    }

    func testStyleRunsUseScalarOffsets() throws {
        let d = try decoded()
        let lines = d.files[0].hunks[0].lines
        XCTAssertEqual(DiffStyle.runs(lines[0], legend: d.legend), [
            .init(text: "let", token: "keyword", word: false),
            .init(text: " a = ", token: nil, word: false),
            .init(text: "1", token: "number", word: false),
            .init(text: ";", token: nil, word: false),
        ])
        // `é` is two UTF-8 bytes but one scalar: the word span [11,12) is the `3`.
        XCTAssertEqual(DiffStyle.runs(lines[2], legend: d.legend), [
            .init(text: "let café = ", token: nil, word: false),
            .init(text: "3", token: nil, word: true),
            .init(text: ";", token: nil, word: false),
        ])
        // Out-of-range spans clamp; an unknown legend index and a ctx word span are ignored.
        let odd = DiffLine(kind: .ctx, text: "a😀b", syntax: [[1, 99, 1], [0, 1, 42]], words: [[0, 3]])
        XCTAssertEqual(DiffStyle.runs(odd, legend: d.legend), [.init(text: "a", token: nil, word: false), .init(text: "😀b", token: "string", word: false)])
        XCTAssertEqual(DiffStyle.runs(DiffLine(kind: .add, text: ""), legend: d.legend), [])
        XCTAssertEqual(String(DiffStyle.attributed(lines[2], legend: d.legend).characters), "let café = 3; ⏎̸", "no_eol is marked")
    }
}
