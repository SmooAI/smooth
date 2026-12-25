@testable import SmoothFlow
import XCTest

/// The `flow.*` codec against the v0 contract: every inbound frame the phone
/// renders, every outbound frame it sends, and the rules that keep it safe
/// (unknown types ignored, wrong channel ignored, output capped at 16 KiB).
final class FlowFramesTests: XCTestCase {
    private func obj(_ data: Data) throws -> [String: Any] {
        try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    func testDecodeHello() throws {
        let raw = #"""
        {"channel":"flow","type":"flow.hello","daemon":{"version":"0.41.0","machine_label":"studio"},
         "sessions":[{"id":"fs-1","kind":"claude","title":"pearls → sqlite","project":"/r","worktree":"/r-th-d3e842","branch":"th-d3e842","pearl_id":"th-d3e842",
                      "state":"needs_you","attention":{"reason":"permission","detail":"git push","request_id":"rq-1"},"created_at":"2026-09-07T20:00:00Z","updated_at":"2026-09-07T20:05:00.250Z","unread":true}]}
        """#
        guard case let .hello(daemon, sessions, _) = FlowFrames.decode(Data(raw.utf8)) else { return XCTFail("expected hello") }
        XCTAssertEqual(daemon.machineLabel, "studio")
        XCTAssertEqual(sessions.count, 1)
        XCTAssertEqual(sessions[0].state, .needsYou)
        XCTAssertEqual(sessions[0].attention?.requestId, "rq-1")
        XCTAssertTrue(sessions[0].attention?.isPermission == true)
        XCTAssertTrue(sessions[0].unread)
        XCTAssertEqual(sessions[0].worktreeName, "r-th-d3e842")
        XCTAssertNotNil(sessions[0].updatedAt, "fractional-second RFC3339 must parse")
    }

    func testDecodeHelloHarnessesAndHarnessesFrame() throws {
        let raw = #"""
        {"channel":"flow","type":"flow.hello","daemon":{"version":"0.44.0","machine_label":"studio"},"sessions":[],
         "harnesses":[{"name":"claude","display_name":"Claude Code","kind":"claude","installed":true,"binary_path":"/opt/homebrew/bin/claude","state_source":"hooks","order_index":0,"origin":"builtin"},
                      {"name":"opencode","display_name":"OpenCode","kind":"opencode","installed":false,"binary_path":null,"state_source":"hooks","order_index":1,"reason":"`opencode` not found on PATH","origin":"builtin"},
                      {"name":"th-code","display_name":"th code","kind":"th-code","installed":true,"state_source":"native","hidden":true,"order_index":2,"origin":"builtin"}]}
        """#
        guard case let .hello(_, _, harnesses) = FlowFrames.decode(Data(raw.utf8)) else { return XCTFail("expected hello") }
        XCTAssertEqual(harnesses.map(\.name), ["claude", "opencode", "th-code"])
        XCTAssertFalse(harnesses[0].hidden, "omitted `hidden` reads as false")
        XCTAssertNil(harnesses[0].reason)
        XCTAssertEqual(harnesses[0].binaryPath, "/opt/homebrew/bin/claude")
        XCTAssertFalse(harnesses[1].installed)
        XCTAssertNil(harnesses[1].binaryPath, "an explicit null binary_path")
        XCTAssertEqual(harnesses[1].pickerLabel, "OpenCode — `opencode` not found on PATH")
        XCTAssertTrue(harnesses[2].hidden)
        XCTAssertEqual(harnesses[2].stateSource, "native")
        // An older engine sends no list at all.
        let bare = #"{"channel":"flow","type":"flow.hello","daemon":{"version":"0.41.0"},"sessions":[]}"#
        guard case let .hello(_, _, none) = FlowFrames.decode(Data(bare.utf8)) else { return XCTFail("expected hello") }
        XCTAssertTrue(none.isEmpty)
        let list = #"{"channel":"flow","type":"flow.harnesses","harnesses":[{"name":"codex","display_name":"Codex","kind":"codex","installed":true,"state_source":"hooks","order_index":0}]}"#
        guard case let .harnesses(replaced) = FlowFrames.decode(Data(list.utf8)) else { return XCTFail("expected harnesses") }
        XCTAssertEqual(replaced.map(\.name), ["codex"])
        XCTAssertEqual(replaced[0].origin, "", "omitted origin decodes empty")
    }

    /// th-51bf88 / SMOODEV-3242: the doctor's verdict rides each row once the
    /// Mac's daemon has looked; a degraded harness stays startable but is flagged.
    func testDecodeHarnessHealth() throws {
        let raw = #"""
        {"channel":"flow","type":"flow.harnesses","harnesses":[
          {"name":"codex","display_name":"Codex","installed":true,"health":{"verdict":"degraded","reason":"2 of 5 SmoothFlow hooks are not trusted","fix":"codex"}},
          {"name":"claude","display_name":"Claude Code","installed":true,"health":{"verdict":"works"}},
          {"name":"aider","installed":false,"reason":"`aider` not found on PATH","health":{"verdict":"not_installed","fix":"uv tool install aider-chat"}},
          {"name":"pi","installed":true}]}
        """#
        guard case let .harnesses(h) = FlowFrames.decode(Data(raw.utf8)) else { return XCTFail("expected harnesses") }
        XCTAssertTrue(h[0].isDegraded)
        XCTAssertEqual(h[0].pickerLabel, "Codex — needs setup")
        XCTAssertEqual(h[0].health?.fix, "codex")
        XCTAssertFalse(h[1].isDegraded)
        XCTAssertEqual(h[1].pickerLabel, "Claude Code")
        XCTAssertFalse(h[2].isDegraded, "not installed is its own state")
        XCTAssertEqual(h[2].pickerLabel, "aider — `aider` not found on PATH")
        XCTAssertNil(h[3].health, "no verdict until the daemon's first pass")
        XCTAssertEqual(FlowHarness.defaultKind(FlowHarness.visible(h)), "codex", "degraded is still launchable")
    }

    func testHarnessVisibleOrderAndDefaultKind() {
        let all = [
            FlowHarness(name: "opencode", installed: false, orderIndex: 2, reason: "not on PATH"),
            FlowHarness(name: "th-code", hidden: true, orderIndex: 0),
            FlowHarness(name: "codex", orderIndex: 1),
            FlowHarness(name: "claude", orderIndex: 0),
        ]
        let visible = FlowHarness.visible(all)
        XCTAssertEqual(visible.map(\.name), ["claude", "codex", "opencode"], "engine order, hidden dropped")
        XCTAssertEqual(FlowHarness.defaultKind(visible), "claude")
        XCTAssertEqual(FlowHarness.defaultKind([FlowHarness(name: "opencode", installed: false), FlowHarness(name: "codex")]), "codex", "first INSTALLED wins")
        XCTAssertEqual(FlowHarness.defaultKind([FlowHarness(name: "opencode", installed: false)]), "opencode", "nothing installed: the first listed, so the engine can say why")
        XCTAssertEqual(FlowHarness.defaultKind([]), "claude", "no list (older engine): the historical default")
        XCTAssertEqual(FlowHarness.visible([FlowHarness(name: "b"), FlowHarness(name: "a")]).map(\.name), ["b", "a"], "equal order_index keeps wire position")
    }

    func testDecodeSessionAndAttentionAndRemoved() throws {
        let s = #"{"channel":"flow","type":"flow.session","session":{"id":"fs-2","kind":"shell","title":"t","state":"idle","unread":false}}"#
        guard case let .session(session) = FlowFrames.decode(Data(s.utf8)) else { return XCTFail("session") }
        XCTAssertEqual(session.state, .idle)
        let a = #"{"channel":"flow","type":"flow.attention","id":"fs-2","attention":{"reason":"usage_limit","resume_at":"2026-09-07T16:00:00Z"}}"#
        guard case let .attention(id, att) = FlowFrames.decode(Data(a.utf8)) else { return XCTFail("attention") }
        XCTAssertEqual(id, "fs-2")
        XCTAssertEqual(att?.reason, "usage_limit")
        XCTAssertNotNil(att?.resumeAt)
        let cleared = #"{"channel":"flow","type":"flow.attention","id":"fs-2","attention":null}"#
        guard case let .attention(_, none) = FlowFrames.decode(Data(cleared.utf8)) else { return XCTFail("attention null") }
        XCTAssertNil(none)
        guard case let .sessionRemoved(rid) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.session.removed","id":"fs-2"}"#.utf8)) else { return XCTFail("removed") }
        XCTAssertEqual(rid, "fs-2")
    }

    func testDecodeScreenOutputEventHandoffError() throws {
        guard case let .screen(screen) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.screen","id":"fs-1","cols":80,"rows":24,"text":"$ cargo test\nok"}"#.utf8)) else { return XCTFail("screen") }
        XCTAssertEqual(screen.cols, 80)
        XCTAssertTrue(screen.text.hasPrefix("$ cargo"))

        let b64 = Data("hello\r\n".utf8).base64EncodedString()
        guard case let .output(id, seq, bytes) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.output","id":"fs-1","seq":7,"data_b64":"\#(b64)"}"#.utf8)) else { return XCTFail("output") }
        XCTAssertEqual(id, "fs-1"); XCTAssertEqual(seq, 7); XCTAssertEqual(String(decoding: bytes, as: UTF8.self), "hello\r\n")

        guard case let .event(event) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.event","id":"fs-1","kind":"tool","text":"● Edit(store.rs)"}"#.utf8)) else { return XCTFail("event") }
        XCTAssertEqual(event.sessionId, "fs-1"); XCTAssertEqual(event.kind, "tool")

        let h = #"{"channel":"flow","type":"flow.handoff","id":"fs-1","pearl":{"id":"th-d3e842","title":"pearls → sqlite"},"handoff":{"branch":"b","head":"a91c0e2abc","dirty":["a.rs","b.rs"],"next":"push"},"checkpoints":[{"at":"2026-09-07T20:00:00Z","note":"tests green","auto":true}],"blocks":["th-1"],"pr":{"number":2901,"url":"https://github.com/x/y/pull/2901","ci":"green"}}"#
        guard case let .handoff(hid, packet) = FlowFrames.decode(Data(h.utf8)) else { return XCTFail("handoff") }
        XCTAssertEqual(hid, "fs-1"); XCTAssertEqual(packet.dirtyPaths, ["a.rs", "b.rs"]); XCTAssertEqual(packet.pr?.number, 2901); XCTAssertEqual(packet.checkpoints?.count, 1)

        guard case let .error(err) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.error","ref":3,"code":"no_session","message":"gone"}"#.utf8)) else { return XCTFail("error") }
        XCTAssertEqual(err.code, "no_session"); XCTAssertEqual(err.ref, 3)
    }

    func testOutputOver16KiBIsDropped() {
        let big = Data(repeating: 0x41, count: FlowFrames.maxOutputBytes + 1).base64EncodedString()
        XCTAssertNil(FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.output","id":"fs-1","seq":1,"data_b64":"\#(big)"}"#.utf8)))
        let max = Data(repeating: 0x41, count: FlowFrames.maxOutputBytes).base64EncodedString()
        XCTAssertNotNil(FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.output","id":"fs-1","seq":1,"data_b64":"\#(max)"}"#.utf8)))
    }

    func testUnknownTypesAndOtherChannelsAreIgnored() {
        XCTAssertNil(FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.fanout","fan_out":{}}"#.utf8)), "fan-out isn't rendered on the phone in v0")
        XCTAssertNil(FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.something_new","id":"x"}"#.utf8)))
        XCTAssertNil(FlowFrames.decode(Data(#"{"type":"stream_token","data":{}}"#.utf8)), "an operator-dialect frame is not ours")
        XCTAssertNil(FlowFrames.decode(Data(#"{"channel":"chat","type":"flow.session","session":{}}"#.utf8)))
        XCTAssertNil(FlowFrames.decode(Data("not json".utf8)))
        XCTAssertNil(FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.session","session":{"id":"x"}}"#.utf8)), "a session missing required fields is dropped, not crashed on")
    }

    func testBareFrameWithoutChannelIsAccepted() throws {
        // The mock may omit `channel`; the daemon always sends it.
        guard case .hello = FlowFrames.decode(Data(#"{"type":"flow.hello","sessions":[]}"#.utf8)) else { return XCTFail("bare hello") }
    }

    func testOutboundFramesCarryChannelAndFields() throws {
        let approve = try obj(FlowOutbound.approve(id: "fs-1", requestId: "rq-1", decision: .allow).encode())
        XCTAssertEqual(approve["channel"] as? String, "flow")
        XCTAssertEqual(approve["type"] as? String, "flow.approve")
        XCTAssertEqual(approve["request_id"] as? String, "rq-1")
        XCTAssertEqual(approve["decision"] as? String, "allow")
        XCTAssertEqual(try obj(FlowOutbound.approve(id: "x", requestId: "r", decision: .allowSession).encode())["decision"] as? String, "allow_session")

        let new = try obj(FlowOutbound.new(kind: "claude", prompt: "fix it", worktree: nil, project: nil, pearlId: "th-1", title: nil).encode())
        XCTAssertEqual(new["type"] as? String, "flow.new")
        XCTAssertEqual(new["kind"] as? String, "claude")
        XCTAssertEqual(new["prompt"] as? String, "fix it")
        XCTAssertEqual(new["pearl_id"] as? String, "th-1")
        XCTAssertTrue(new["worktree"] is NSNull, "absent optionals are explicit nulls per the spec")

        let input = try obj(FlowOutbound.input(id: "fs-1", data: Data("ls\r".utf8)).encode())
        XCTAssertEqual(input["data_b64"] as? String, Data("ls\r".utf8).base64EncodedString())

        let send = try obj(FlowOutbound.send(id: "fs-1", text: "also run tests").encode())
        XCTAssertEqual(send["type"] as? String, "flow.send"); XCTAssertEqual(send["text"] as? String, "also run tests")

        XCTAssertEqual(try obj(FlowOutbound.markRead(id: "a").encode())["type"] as? String, "flow.mark_read")
        XCTAssertEqual(try obj(FlowOutbound.kill(id: "a", resume: true).encode())["resume"] as? Bool, true)
        XCTAssertEqual(try obj(FlowOutbound.attach(id: "a", cols: 80, rows: 24).encode())["cols"] as? Int, 80)
        XCTAssertEqual(try obj(FlowOutbound.hello.encode())["type"] as? String, "flow.hello")
    }

    func testDeepLink() {
        XCTAssertEqual(FlowDeepLink.sessionId(from: URL(string: "smoothflow://session/fs-a1b2c3d4")!), "fs-a1b2c3d4")
        XCTAssertNil(FlowDeepLink.sessionId(from: URL(string: "smoothflow://session/")!))
        XCTAssertNil(FlowDeepLink.sessionId(from: URL(string: "smoothflow://auth/callback?code=x")!))
        XCTAssertNil(FlowDeepLink.sessionId(from: URL(string: "bigsmooth://session/fs-1")!))
    }

    /// SMOODEV-4136: decoded as leniently as Android's codec. One malformed session
    /// costs its own row, not the whole hello (an empty board); a session missing
    /// kind, title or unread takes the defaults; an error without a message, output
    /// without a seq and an event without text still decode.
    func testLenientDecodeMatchesAndroid() throws {
        let hello = #"""
        {"channel":"flow","type":"flow.hello","daemon":{"machine_label":"studio","home":""},
         "sessions":[{"id":"fs-ok","state":"working"},
                     {"id":"fs-bad","state":"exploded"},
                     "not a session",
                     {"id":"fs-ok2","kind":"codex","title":"t","state":"idle","unread":true,"attention":{"oops":1}}]}
        """#
        guard case let .hello(_, sessions, _) = FlowFrames.decode(Data(hello.utf8)) else { return XCTFail("expected hello") }
        XCTAssertEqual(sessions.map(\.id), ["fs-ok", "fs-ok2"])
        XCTAssertEqual(sessions[0].kind, "claude")
        XCTAssertEqual(sessions[0].title, "fs-ok", "a missing title reads as the id")
        XCTAssertFalse(sessions[0].unread)
        XCTAssertNil(sessions[1].attention, "a malformed attention is no attention, not a lost session")

        guard case let .session(s) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.session","session":{"id":"fs-x","state":"done"}}"#.utf8)) else {
            return XCTFail("a sparse flow.session must decode")
        }
        XCTAssertEqual(s.state, .done)

        guard case let .error(e) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.error","ref":3,"code":"stale"}"#.utf8)) else {
            return XCTFail("an error without a message must decode")
        }
        XCTAssertEqual(e, FlowError(ref: 3, code: "stale", message: ""))

        guard case let .output(_, seq, _) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.output","id":"a","data_b64":"aGk="}"#.utf8)) else {
            return XCTFail("output without a seq must decode")
        }
        XCTAssertEqual(seq, 0)

        guard case let .event(ev) = FlowFrames.decode(Data(#"{"channel":"flow","type":"flow.event","id":"a","kind":"tool"}"#.utf8)) else {
            return XCTFail("an event without text must decode")
        }
        XCTAssertEqual(ev.text, "")
    }
}
