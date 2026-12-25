@testable import SmoothFlow
import XCTest

/// Replays the SmoothFlow Client Spec conformance vectors (th-3e6020) against
/// this app's `FlowClientRules`. `crates/smooth-flow-client` writes the vectors and
/// the Mac app replays the same files. A failure means the phone disagrees with the
/// spec: fix the app. pane.json and close.json are desktop-only.
final class ConformanceVectorTests: XCTestCase {
    private func cases(_ file: String) throws -> [[String: Any]] {
        let data = try Data(contentsOf: RepoFile.url("spec/vectors/\(file)"))
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let cases = try XCTUnwrap(json["cases"] as? [[String: Any]])
        XCTAssertFalse(cases.isEmpty, "\(file) has no cases")
        return cases
    }

    /// A vector session through the app's own wire codec, as a `flow.session` frame would arrive.
    private func session(_ v: Any?) throws -> FlowSession {
        let dict = try XCTUnwrap(v as? [String: Any], "a vector session is not an object")
        let frame: [String: Any] = ["channel": "flow", "type": "flow.session", "session": dict]
        let data = try JSONSerialization.data(withJSONObject: frame)
        guard case let .session(s) = FlowFrames.decode(data) else {
            throw VectorError(message: "the app's codec rejected a vector session: \(dict)")
        }
        return s
    }

    private struct VectorError: Error, CustomStringConvertible {
        let message: String
        var description: String { message }
    }

    func testTitle() throws {
        let all = try cases("title.json")
        for c in all {
            let name = c["name"] as? String ?? "?"
            let input = try XCTUnwrap(c["input"] as? [String: Any])
            let s = try session(input["session"])
            let want = try XCTUnwrap((c["expected"] as? [String: Any])?["title"] as? String, name)
            XCTAssertEqual(FlowClientRules.tabTitle(s, home: input["home"] as? String ?? ""), want, name)
        }
    }

    func testGate() throws {
        let all = try cases("gate.json")
        XCTAssertEqual(all.count, 6)
        for c in all {
            let name = c["name"] as? String ?? "?"
            let input = try XCTUnwrap(c["input"] as? [String: Any])
            var packet: (head: String?, branch: String?)?
            if let p = input["packet"] as? [String: Any] { packet = (head: p["head"] as? String, branch: p["branch"] as? String) }
            let g = FlowTabGate.of(kind: input["kind"] as? String ?? "", sessionBranch: input["branch"] as? String,
                                   harnessStateSource: input["state_source"] as? String, packet: packet)
            let expected = try XCTUnwrap(c["expected"] as? [String: Any])
            let want = try XCTUnwrap(expected["gate"] as? [String: Any])
            XCTAssertEqual(g.diff, want["diff"] as? Bool, name)
            XCTAssertEqual(g.pr, want["pr"] as? Bool, name)
            XCTAssertEqual(g.activity.rawValue, want["activity"] as? String, name)
            let tabs = try XCTUnwrap(expected["tabs"] as? [[String: Any]])
            XCTAssertEqual(tabs.count, FlowCenterTab.allCases.count, name)
            for t in tabs {
                let tab = try XCTUnwrap(FlowCenterTab(rawValue: t["tab"] as? String ?? ""), "\(name): unknown tab \(t)")
                XCTAssertEqual(g.allows(tab), t["allowed"] as? Bool, "\(name) / \(tab)")
                XCTAssertEqual(g.whyNot(tab), t["why_not"] as? String, "\(name) / \(tab)")
            }
        }
    }

    func testFleet() throws {
        let all = try cases("fleet.json")
        XCTAssertEqual(all.count, 2)
        for c in all {
            let name = c["name"] as? String ?? "?"
            let input = try XCTUnwrap(c["input"] as? [String: Any])
            let sessions = try (input["sessions"] as? [Any] ?? []).map { try session($0) }
            let expected = try XCTUnwrap(c["expected"] as? [String: Any])
            let groups = FlowClientRules.grouped(sessions).map { [$0.project] + $0.sessions.map(\.id) }
            let want = (expected["groups"] as? [[String: Any]] ?? []).map { g in [g["project"] as? String ?? ""] + (g["sessions"] as? [String] ?? []) }
            XCTAssertEqual(groups, want, name)
            let n = FlowClientRules.counts(sessions)
            let wc = try XCTUnwrap(expected["counts"] as? [String: Int])
            XCTAssertEqual([n.working, n.needsYou, n.done, n.idle], [wc["working"], wc["needs_you"], wc["done"], wc["idle"]].map { $0 ?? -1 }, name)
        }
    }

    func testDirectory() throws {
        let all = try cases("directory.json")
        XCTAssertEqual(all.count, 15)
        for (i, c) in all.enumerated() {
            let input = try XCTUnwrap(c["input"] as? [String: Any])
            let home = input["home"] as? String ?? ""
            let label = "directory.json case \(i)"
            switch input["fn"] as? String {
            case "abbreviate":
                XCTAssertEqual(FlowClientRules.abbreviate(input["path"] as? String ?? "", home: home), c["expected"] as? String, label)
            case "expanded_path":
                // JSON null decodes as NSNull, which `as? String` maps to nil.
                XCTAssertEqual(FlowClientRules.expandedPath(input["typed"] as? String ?? "", home: home), c["expected"] as? String, label)
            case "moved":
                XCTAssertEqual(FlowClientRules.moved(input["index"] as? Int ?? 0, by: input["delta"] as? Int ?? 0, count: input["count"] as? Int ?? 0),
                               c["expected"] as? Int, label)
            default:
                XCTFail("unknown fn in \(label): \(String(describing: input["fn"]))")
            }
        }
    }

    func testReferenceIsShownBesideTheNameOnce() {
        func tag(_ title: String, pearl: String? = nil, pinned: Bool = false) -> String? {
            FlowClientRules.reference(FlowSession(id: "a", title: title, titlePinned: pinned, pearlId: pearl, state: .idle), home: "")
        }
        XCTAssertEqual(tag("fix the parser", pearl: "th-1"), "th-1")
        XCTAssertEqual(tag("SMOODEV-12: Fix the login"), "SMOODEV-12")
        XCTAssertNil(tag("SMOODEV-12: Fix the login", pinned: true), "it is still in the name")
        XCTAssertNil(tag("", pearl: "th-1"), "the pearl is the name")
        XCTAssertNil(tag("fix the parser", pearl: " "))
    }

    /// The session-shaped gate the UI calls: the harness's state source from the
    /// engine's list, the packet once fetched.
    func testGateForASessionRow() {
        let s = FlowSession(id: "a", kind: "aider", title: "t", branch: "main", state: .working)
        let scrape = [FlowHarness(name: "aider", stateSource: "scrape")]
        XCTAssertEqual(FlowTabGate.of(session: s, harnesses: scrape, handoff: nil), FlowTabGate(diff: true, pr: true, activity: .thin))
        let noHead = FlowHandoff(pearl: nil, handoff: .init(worktree: nil, branch: nil, head: nil, dirty: nil, agentSessionId: nil, next: nil))
        XCTAssertEqual(FlowTabGate.of(session: s, harnesses: [], handoff: noHead), FlowTabGate(diff: false, pr: false, activity: .full))
        XCTAssertEqual(FlowTabGate.nothing.resolve(.diff), .terminal)
    }

    /// spec §14 (th-26f5b9): the Diff viewer's pure rules — the same cases the Mac
    /// app and Android replay. A `next_*` step that finds nothing stays put.
    func testDiff() throws {
        let all = try cases("diff.json")
        XCTAssertEqual(all.count, 26)
        for c in all {
            let name = c["name"] as? String ?? "?"
            let input = try XCTUnwrap(c["input"] as? [String: Any])
            let expected = c["expected"]
            switch input["fn"] as? String {
            case "side_by_side":
                let kinds = try XCTUnwrap(input["kinds"] as? [String]).compactMap(DiffLineKind.init(rawValue:))
                let rows = DiffRules.sideBySide(kinds).map { [$0.left ?? -1, $0.right ?? -1] }
                let want = try XCTUnwrap((expected as? [String: Any])?["rows"] as? [[String: Any]]).map { [$0["left"] as? Int ?? -1, $0["right"] as? Int ?? -1] }
                XCTAssertEqual(rows, want, name)
            case "tree":
                let paths = try XCTUnwrap(input["paths"] as? [String])
                let exp = try XCTUnwrap(expected as? [String: Any])
                let rows = DiffRules.tree(paths).map { "\($0.kind)|\($0.name)|\($0.path)|\($0.depth)|\($0.file ?? -1)" }
                let want = try XCTUnwrap(exp["rows"] as? [[String: Any]]).map {
                    "\($0["kind"] as? String ?? "")|\($0["name"] as? String ?? "")|\($0["path"] as? String ?? "")|\($0["depth"] as? Int ?? -1)|\($0["file"] as? Int ?? -1)"
                }
                XCTAssertEqual(rows, want, name)
                XCTAssertEqual(DiffRules.fileOrder(paths), exp["file_order"] as? [Int], name)
            case "display":
                // Through the app's own wire decoder, as a `flow.diff` file would arrive.
                let data = try JSONSerialization.data(withJSONObject: try XCTUnwrap(input["file"]))
                let file = try DiffWire.decoder.decode(DiffFile.self, from: data)
                let exp = try XCTUnwrap(expected as? [String: Any])
                let d = DiffRules.display(file, viewed: input["viewed"] as? Bool ?? false)
                let want = try XCTUnwrap(exp["display"] as? [String: Any])
                XCTAssertEqual(d.collapsed, want["collapsed"] as? Bool, name)
                XCTAssertEqual(d.reason, want["reason"] as? String, name)
                XCTAssertEqual(d.fetch, want["fetch"] as? Bool, name)
                XCTAssertEqual(DiffRules.viewedKey(file), exp["viewed_key"] as? String, name)
            case "next_hunk":
                let counts = try XCTUnwrap(input["hunks"] as? [Int])
                let collapsed = try XCTUnwrap(input["collapsed"] as? [Bool])
                let order = try XCTUnwrap(input["order"] as? [Int])
                var at: DiffRules.Pos?
                for step in try XCTUnwrap((expected as? [String: Any])?["steps"] as? [[String: Any]]) {
                    at = DiffRules.nextHunk(hunkCounts: counts, order: order, collapsed: collapsed, at: at, forward: step["forward"] as? Bool ?? true) ?? at
                    XCTAssertEqual(at.map { [$0.file, $0.hunk] }, step["at"] as? [Int], name)
                }
            case "next_file":
                let order = try XCTUnwrap(input["order"] as? [Int])
                var at: Int?
                for step in try XCTUnwrap((expected as? [String: Any])?["steps"] as? [[String: Any]]) {
                    at = DiffRules.nextFile(order: order, at: at, forward: step["forward"] as? Bool ?? true) ?? at
                    XCTAssertEqual(at, step["at"] as? Int, name)
                }
            case "default_base":
                XCTAssertEqual(DiffRules.defaultBase(kind: input["kind"] as? String ?? "").rawValue, expected as? String, name)
            case "base_label":
                let base = try XCTUnwrap(DiffBase(rawValue: input["base"] as? String ?? ""))
                let ref = (input["from_label"] as? String).flatMap(DiffRules.branchRef(fromLabel:))
                XCTAssertEqual(DiffRules.baseLabel(base, branchRef: ref), expected as? String, name)
            case "keys":
                // A phone has no shortcut layer; the table is still the spec's, and every
                // action is a visible control on the Diff screen.
                let want = try XCTUnwrap(expected as? [[String: Any]]).map { "\($0["key"] as? String ?? "")=\($0["action"] as? String ?? "")" }
                XCTAssertEqual(DiffRules.actions.map { "\($0.key)=\($0.action)" }, want, name)
            default:
                XCTFail("unknown fn in \(name)")
            }
        }
    }
}
