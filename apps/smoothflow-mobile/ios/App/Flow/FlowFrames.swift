import Foundation

// The SmoothFlow v0 flow protocol (epic th-6ac036, "SmoothFlow flow protocol —
// v0 contract"). Every frame is one JSON object `{"channel":"flow","type":"flow.…", …}`.
// Unknown types are ignored, never fatal.
//
// Two frames here are NOT in the v0 spec and are proposed to the engine lane:
//   flow.event   {id, at, kind, text}  — per-session hook/chat events for the Chat tab
//   flow.handoff {id} → {id, pearl, handoff, checkpoints, blocks, pr} — the Pearl
//                rail packet, since the phone has only this socket
// Both decode here and are served by the mock; an engine that never sends them
// simply leaves those tabs empty.

public enum FlowState: String, Codable, Sendable, CaseIterable {
    case starting, working, idle, needsYou = "needs_you", limited, done, dead

    /// Sort rank on the sessions list: what needs a human floats to the top.
    var rank: Int {
        switch self {
        case .needsYou: 0
        case .limited: 1
        case .working, .starting: 2
        case .idle: 3
        case .done: 4
        case .dead: 5
        }
    }
}

public struct FlowAttention: Codable, Sendable, Equatable {
    /// `permission` | `question` | `usage_limit` | `crashed` | `held`
    public var reason: String
    public var detail: String?
    public var resumeAt: Date?
    public var requestId: String?

    public init(reason: String, detail: String? = nil, resumeAt: Date? = nil, requestId: String? = nil) {
        self.reason = reason
        self.detail = detail
        self.resumeAt = resumeAt
        self.requestId = requestId
    }

    public var isPermission: Bool { reason == "permission" && requestId != nil }
}

/// One supervised session — the engine's `sessions` row minus `pid_start`, plus `unread`.
public struct FlowSession: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var kind: String
    public var title: String
    /// Someone gave it this name.
    public var titlePinned: Bool
    public var project: String?
    public var worktree: String?
    public var branch: String?
    public var pearlId: String?
    public var agentSessionId: String?
    public var state: FlowState
    public var attention: FlowAttention?
    public var fanOutId: String?
    public var createdAt: Date?
    public var updatedAt: Date?
    public var endedAt: Date?
    public var exitCode: Int?
    public var unread: Bool
    /// Free-text "what it's doing now" the engine may send (`detail`); not in v0.
    public var detail: String?

    public init(id: String, kind: String = "claude", title: String, titlePinned: Bool = false, project: String? = nil, worktree: String? = nil, branch: String? = nil,
                pearlId: String? = nil, agentSessionId: String? = nil, state: FlowState, attention: FlowAttention? = nil, fanOutId: String? = nil,
                createdAt: Date? = nil, updatedAt: Date? = nil, endedAt: Date? = nil, exitCode: Int? = nil, unread: Bool = false, detail: String? = nil) {
        self.id = id
        self.kind = kind
        self.title = title
        self.titlePinned = titlePinned
        self.project = project
        self.worktree = worktree
        self.branch = branch
        self.pearlId = pearlId
        self.agentSessionId = agentSessionId
        self.state = state
        self.attention = attention
        self.fanOutId = fanOutId
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.endedAt = endedAt
        self.exitCode = exitCode
        self.unread = unread
        self.detail = detail
    }

    /// The sessions-list filter bucket. `limited` sits with needs-you (a human has
    /// to know it's parked), `starting` with working, `dead` with done.
    public var bucket: FlowBucket {
        switch state {
        case .needsYou, .limited: .needsYou
        case .working, .starting: .working
        case .done, .dead: .done
        case .idle: .idle
        }
    }

    /// The last path component of the worktree, for the subtitle.
    public var worktreeName: String? { worktree.map { ($0 as NSString).lastPathComponent } }
}

public enum FlowBucket: String, CaseIterable, Sendable, Identifiable {
    case needsYou, working, done, idle
    public var id: String { rawValue }
    public var label: String {
        switch self {
        case .needsYou: "Needs you"
        case .working: "Working"
        case .done: "Done"
        case .idle: "Idle"
        }
    }
}

public struct FlowDaemonInfo: Codable, Sendable, Equatable {
    public var version: String?
    public var machineLabel: String?
    /// The Mac's `$HOME`, so titles abbreviate against it (th-89eb13); nil
    /// from daemons older than smooth#682.
    public var home: String?
}

/// The harness doctor's verdict on one harness, as the Mac's daemon reports it
/// (th-51bf88 / SMOODEV-3242). Absent until the daemon's first pass finishes.
public struct FlowHarnessHealth: Codable, Sendable, Equatable {
    /// `works` | `degraded` | `not_installed`
    public var verdict: String
    /// Why it is not `works`: the first failing check.
    public var reason: String?
    /// The one command that fixes `reason`, to run on the Mac.
    public var fix: String?

    public init(verdict: String, reason: String? = nil, fix: String? = nil) {
        self.verdict = verdict
        self.reason = reason
        self.fix = fix
    }
}

/// One row of `flow.hello.harnesses` / `flow.harnesses` (th-0f6126): a coding
/// harness the engine can launch. Pickers never invent a kind — they render
/// exactly this list, in this order (th-90c53c).
public struct FlowHarness: Codable, Sendable, Equatable, Identifiable {
    public var name: String
    public var displayName: String
    /// The session `kind` (same as `name`).
    public var kind: String
    public var installed: Bool
    public var binaryPath: String?
    /// `hooks` | `scrape` | `native`
    public var stateSource: String
    /// Skipped by pickers. The engine already drops hidden manifests from
    /// `flow.hello`; the phone filters again so a fuller list is safe too.
    public var hidden: Bool
    public var orderIndex: Int
    /// Why `installed` is false, when it is.
    public var reason: String?
    /// `builtin` | `user` | `project` | `package`
    public var origin: String
    /// The doctor's verdict, once the daemon has looked (th-51bf88).
    public var health: FlowHarnessHealth?

    public var id: String { name }

    public init(name: String, displayName: String? = nil, kind: String? = nil, installed: Bool = true, binaryPath: String? = nil,
                stateSource: String = "hooks", hidden: Bool = false, orderIndex: Int = 0, reason: String? = nil, origin: String = "builtin",
                health: FlowHarnessHealth? = nil) {
        self.name = name
        self.displayName = displayName ?? name
        self.kind = kind ?? name
        self.installed = installed
        self.binaryPath = binaryPath
        self.stateSource = stateSource
        self.hidden = hidden
        self.orderIndex = orderIndex
        self.reason = reason
        self.origin = origin
        self.health = health
    }

    // The wire omits `hidden` when false and `reason` when installed; `name` is the only required key.
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        name = try c.decode(String.self, forKey: .name)
        displayName = try c.decodeIfPresent(String.self, forKey: .displayName) ?? name
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? name
        installed = try c.decodeIfPresent(Bool.self, forKey: .installed) ?? false
        binaryPath = try c.decodeIfPresent(String.self, forKey: .binaryPath)
        stateSource = try c.decodeIfPresent(String.self, forKey: .stateSource) ?? "hooks"
        hidden = try c.decodeIfPresent(Bool.self, forKey: .hidden) ?? false
        orderIndex = try c.decodeIfPresent(Int.self, forKey: .orderIndex) ?? 0
        reason = try c.decodeIfPresent(String.self, forKey: .reason)
        origin = try c.decodeIfPresent(String.self, forKey: .origin) ?? ""
        health = try c.decodeIfPresent(FlowHarnessHealth.self, forKey: .health)
    }

    /// Startable, but the doctor found something that breaks part of a session
    /// (no hook state, a missing login, an untrusted hook) — th-51bf88.
    public var isDegraded: Bool { installed && health?.verdict == "degraded" }

    /// The picker text: the display name, plus why it cannot launch or needs
    /// setup (same shape as the macOS sheet).
    public var pickerLabel: String {
        if !installed { return "\(displayName) — \(reason ?? "not installed")" }
        return isDegraded ? "\(displayName) — needs setup" : displayName
    }

    /// Picker candidates: `all` in the engine's order (`order_index`, ties by wire position), hidden ones dropped.
    public static func visible(_ all: [FlowHarness]) -> [FlowHarness] {
        all.enumerated()
            .filter { !$0.element.hidden }
            .sorted { a, b in a.element.orderIndex != b.element.orderIndex ? a.element.orderIndex < b.element.orderIndex : a.offset < b.offset }
            .map(\.element)
    }

    /// What a fresh composer starts: the first launchable harness, else the first
    /// listed (the engine will say why it cannot start), else `claude`.
    public static func defaultKind(_ visible: [FlowHarness]) -> String {
        visible.first { $0.installed }?.name ?? visible.first?.name ?? "claude"
    }
}

public struct FlowScreen: Codable, Sendable, Equatable {
    public var id: String
    public var cols: Int
    public var rows: Int
    public var text: String
}

/// A Chat-tab card. Proposed `flow.event` frame; `user` cards are also appended
/// locally when this phone steers.
public struct FlowEvent: Codable, Sendable, Equatable, Identifiable {
    public var id: String
    public var sessionId: String
    public var at: Date?
    /// `user` | `agent` | `tool` | `system`
    public var kind: String
    public var text: String

    public init(id: String = UUID().uuidString, sessionId: String, at: Date? = nil, kind: String, text: String) {
        self.id = id
        self.sessionId = sessionId
        self.at = at
        self.kind = kind
        self.text = text
    }
}

/// The Pearl rail packet (`GET /api/flow/sessions/{id}/handoff`, requested over the
/// socket as `flow.handoff {id}`).
public struct FlowHandoff: Codable, Sendable, Equatable {
    public struct Pearl: Codable, Sendable, Equatable {
        public var id: String?
        public var title: String?
        public var status: String?
    }

    public struct Handoff: Codable, Sendable, Equatable {
        public var worktree: String?
        public var branch: String?
        public var head: String?
        public var dirty: [String]?
        public var agentSessionId: String?
        public var next: String?
    }

    public struct Checkpoint: Codable, Sendable, Equatable, Identifiable {
        public var at: Date?
        public var note: String
        public var auto: Bool?
        public var id: String { "\(at?.timeIntervalSince1970 ?? 0)-\(note)" }
    }

    public struct PullRequest: Codable, Sendable, Equatable {
        public var number: Int?
        public var url: String?
        public var ci: String?
    }

    public var pearl: Pearl?
    public var handoff: Handoff?
    public var checkpoints: [Checkpoint]?
    public var blocks: [String]?
    public var pr: PullRequest?

    public var dirtyPaths: [String] { handoff?.dirty ?? [] }
}

public struct FlowError: Codable, Sendable, Equatable {
    public var ref: Int?
    public var code: String
    public var message: String
}

// The decoders below take what Android's do (`FlowFrames.kt`): only the fields a
// frame cannot mean anything without are required, the rest default. Synthesized
// Codable made every non-optional field required, so iOS dropped frames Android
// showed — and one odd session dropped a whole hello.

extension FlowError {
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        try self.init(ref: c.decodeIfPresent(Int.self, forKey: .ref), code: c.decode(String.self, forKey: .code),
                      message: c.decodeIfPresent(String.self, forKey: .message) ?? "")
    }
}

extension FlowSession {
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let id = try c.decode(String.self, forKey: .id)
        try self.init(
            id: id,
            kind: c.decodeIfPresent(String.self, forKey: .kind) ?? "claude",
            title: c.decodeIfPresent(String.self, forKey: .title) ?? id,
            titlePinned: c.decodeIfPresent(Bool.self, forKey: .titlePinned) ?? false,
            project: c.decodeIfPresent(String.self, forKey: .project),
            worktree: c.decodeIfPresent(String.self, forKey: .worktree),
            branch: c.decodeIfPresent(String.self, forKey: .branch),
            pearlId: c.decodeIfPresent(String.self, forKey: .pearlId),
            agentSessionId: c.decodeIfPresent(String.self, forKey: .agentSessionId),
            state: c.decode(FlowState.self, forKey: .state),
            // A malformed attention is no attention, not a lost session.
            attention: (try? c.decodeIfPresent(FlowAttention.self, forKey: .attention)) ?? nil,
            fanOutId: c.decodeIfPresent(String.self, forKey: .fanOutId),
            createdAt: (try? c.decodeIfPresent(Date.self, forKey: .createdAt)) ?? nil,
            updatedAt: (try? c.decodeIfPresent(Date.self, forKey: .updatedAt)) ?? nil,
            endedAt: (try? c.decodeIfPresent(Date.self, forKey: .endedAt)) ?? nil,
            exitCode: c.decodeIfPresent(Int.self, forKey: .exitCode),
            unread: c.decodeIfPresent(Bool.self, forKey: .unread) ?? false,
            detail: c.decodeIfPresent(String.self, forKey: .detail)
        )
    }
}

/// An array that keeps the elements that decode and skips the rest.
struct LossyArray<Element: Decodable>: Decodable {
    var elements: [Element]

    init(from decoder: Decoder) throws {
        var c = try decoder.unkeyedContainer()
        var out: [Element] = []
        while !c.isAtEnd {
            if let e = try? c.decode(Element.self) {
                out.append(e)
            } else {
                // A failed decode doesn't advance the container; step over the element.
                _ = try? c.decode(Skip.self)
            }
        }
        elements = out
    }

    private struct Skip: Decodable { init(from _: Decoder) {} }
}

/// Everything the engine sends a client.
public enum FlowInbound: Sendable, Equatable {
    case hello(daemon: FlowDaemonInfo, sessions: [FlowSession], harnesses: [FlowHarness] = [])
    /// The picker list changed (`PUT /api/flow/harnesses/prefs` on the Mac); same shape as `flow.hello.harnesses`.
    case harnesses([FlowHarness])
    case session(FlowSession)
    case sessionRemoved(id: String)
    /// Raw PTY bytes (already base64-decoded). Only while attached; ≤16 KiB.
    case output(id: String, seq: UInt64, data: Data)
    case screen(FlowScreen)
    case attention(id: String, attention: FlowAttention?)
    case event(FlowEvent)
    case handoff(id: String, packet: FlowHandoff)
    /// The reply to `flow.diff` (th-26f5b9) — never broadcast. `path` set = one file's page.
    case diff(id: String, base: DiffBase, path: String?, diff: DiffPayload)
    /// A hunk action or a review went through.
    case diffResult(DiffResult)
    /// Broadcast: the session's diff may have changed — re-request it if it's on screen.
    case diffChanged(id: String)
    /// The answer to `flow.board`; `data` is the JSON the Mac's `/api/board` gives.
    case board(ref: Int, status: Int, data: Data)
    case error(FlowError)
}

public enum FlowFrames {
    /// Phones never receive more than this per `flow.output` frame.
    public static let maxOutputBytes = 16 * 1024

    /// snake_case wire ↔ camelCase Swift, RFC3339 timestamps (with or without
    /// fractional seconds).
    public static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        d.dateDecodingStrategy = .custom { decoder in
            let s = try decoder.singleValueContainer().decode(String.self)
            if let date = Self.parseDate(s) { return date }
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "bad RFC3339 date: \(s)"))
        }
        return d
    }()

    public static let encoder: JSONEncoder = {
        let e = JSONEncoder()
        e.keyEncodingStrategy = .convertToSnakeCase
        e.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        e.dateEncodingStrategy = .iso8601
        return e
    }()

    nonisolated(unsafe) private static let rfc3339Fractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    nonisolated(unsafe) private static let rfc3339: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f
    }()

    public static func parseDate(_ s: String) -> Date? {
        rfc3339Fractional.date(from: s) ?? rfc3339.date(from: s)
    }

    /// Decode one inbound frame. Nil for anything that isn't a flow frame we know —
    /// unknown types, other channels, malformed JSON — which the caller ignores.
    public static func decode(_ data: Data) -> FlowInbound? {
        guard let head = try? decoder.decode(Head.self, from: data) else { return nil }
        // A frame that names a channel must name ours; a bare frame is tolerated so
        // the mock server needn't repeat it.
        if let channel = head.channel, channel != "flow" { return nil }
        switch head.type {
        case "flow.hello":
            guard let f = try? decoder.decode(Hello.self, from: data) else { return nil }
            return .hello(daemon: f.daemon ?? FlowDaemonInfo(), sessions: f.sessions?.elements ?? [], harnesses: f.harnesses ?? [])
        case "flow.harnesses":
            guard let f = try? decoder.decode(HarnessList.self, from: data) else { return nil }
            return .harnesses(f.harnesses ?? [])
        case "flow.session":
            guard let f = try? decoder.decode(SessionFrame.self, from: data) else { return nil }
            return .session(f.session)
        case "flow.session.removed":
            guard let id = head.id else { return nil }
            return .sessionRemoved(id: id)
        case "flow.output":
            guard let f = try? decoder.decode(Output.self, from: data),
                  let bytes = Data(base64Encoded: f.dataB64), bytes.count <= maxOutputBytes
            else { return nil }
            return .output(id: f.id, seq: f.seq ?? 0, data: bytes)
        case "flow.screen":
            guard let f = try? decoder.decode(FlowScreen.self, from: data) else { return nil }
            return .screen(f)
        case "flow.attention":
            guard let f = try? decoder.decode(Attention.self, from: data) else { return nil }
            return .attention(id: f.id, attention: f.attention)
        case "flow.event":
            guard let f = try? decoder.decode(EventFrame.self, from: data) else { return nil }
            return .event(FlowEvent(id: f.eventId ?? UUID().uuidString, sessionId: f.id, at: f.at, kind: f.kind, text: f.text ?? ""))
        case "flow.handoff":
            guard let id = head.id, let packet = try? decoder.decode(FlowHandoff.self, from: data) else { return nil }
            return .handoff(id: id, packet: packet)
        case "flow.diff":
            guard let f = try? DiffWire.decoder.decode(DiffFrame.self, from: data) else { return nil }
            return .diff(id: f.id, base: f.base, path: f.path, diff: f.diff)
        case "flow.diff.result":
            guard let f = try? DiffWire.decoder.decode(DiffResultFrame.self, from: data) else { return nil }
            return .diffResult(DiffResult(id: f.id, action: f.action, hunkId: f.hunkId, file: f.file, message: f.message))
        case "flow.diff.changed":
            guard let id = head.id else { return nil }
            return .diffChanged(id: id)
        case "flow.board":
            guard let o = try? JSONSerialization.jsonObject(with: data) as? [String: Any], let ref = o["ref"] as? Int, let status = o["status"] as? Int,
                  let body = try? JSONSerialization.data(withJSONObject: o["data"] ?? NSNull(), options: .fragmentsAllowed)
            else { return nil }
            return .board(ref: ref, status: status, data: body)
        case "flow.error":
            guard let f = try? decoder.decode(FlowError.self, from: data) else { return nil }
            return .error(f)
        default:
            return nil
        }
    }

    private struct Head: Decodable { let channel: String?; let type: String; let id: String? }
    private struct Hello: Decodable { let daemon: FlowDaemonInfo?; let sessions: LossyArray<FlowSession>?; let harnesses: [FlowHarness]? }
    private struct HarnessList: Decodable { let harnesses: [FlowHarness]? }
    private struct SessionFrame: Decodable { let session: FlowSession }
    private struct Output: Decodable { let id: String; let seq: UInt64?; let dataB64: String }
    private struct Attention: Decodable { let id: String; let attention: FlowAttention? }
    private struct EventFrame: Decodable { let id: String; let eventId: String?; let at: Date?; let kind: String; let text: String? }
    private struct DiffFrame: Decodable { let id: String; let base: DiffBase; let path: String?; let diff: DiffPayload }
    private struct DiffResultFrame: Decodable {
        let id: String
        let action: String
        let hunkId: String?
        let file: String?
        let message: String?
        enum CodingKeys: String, CodingKey { case id, action, hunkId = "hunk_id", file, message }
    }
}

/// Everything a client sends the engine.
public enum FlowOutbound: Sendable, Equatable {
    /// Client-initiated nudge so the daemon opens the flow WS and
    /// answers with `flow.hello`. Not in v0 (the engine ignores unknown types).
    case hello
    case attach(id: String, cols: Int, rows: Int)
    case detach(id: String)
    case input(id: String, data: Data)
    case resize(id: String, cols: Int, rows: Int)
    case snapshot(id: String)
    case new(kind: String, prompt: String?, worktree: String?, project: String?, pearlId: String?, title: String?)
    case send(id: String, text: String)
    case approve(id: String, requestId: String, decision: FlowDecision)
    case kill(id: String, resume: Bool)
    case markRead(id: String)
    case handoff(id: String)
    // th-26f5b9. Each carries a client `seq` the engine echoes as `flow.error.ref`,
    // so a `stale` / `blocked` error finds its way back to the Diff screen.
    case diff(id: String, base: DiffBase, path: String?, seq: Int)
    case diffRevert(id: String, base: DiffBase, hunkId: String, seq: Int)
    case diffStage(id: String, hunkId: String, seq: Int)
    case diffUnstage(id: String, hunkId: String, seq: Int)
    case diffReview(id: String, base: DiffBase, comments: [DiffComment], seq: Int)
    /// `ask` is what follows `/api/board/`, `with` its query or body.
    case board(ask: String, with: JSONValue, seq: Int)

    public var type: String {
        switch self {
        case .hello: "flow.hello"
        case .attach: "flow.attach"
        case .detach: "flow.detach"
        case .input: "flow.input"
        case .resize: "flow.resize"
        case .snapshot: "flow.snapshot"
        case .new: "flow.new"
        case .send: "flow.send"
        case .approve: "flow.approve"
        case .kill: "flow.kill"
        case .markRead: "flow.mark_read"
        case .handoff: "flow.handoff"
        case .diff: "flow.diff"
        case .diffRevert: "flow.diff.revert"
        case .diffStage: "flow.diff.stage"
        case .diffUnstage: "flow.diff.unstage"
        case .diffReview: "flow.diff.review"
        case .board: "flow.board"
        }
    }

    /// The wire object. `channel` is always present so the daemon
    /// routes it to the flow handler instead of the operator WS.
    public var json: JSONValue {
        var o: [String: JSONValue] = ["channel": .string("flow"), "type": .string(type)]
        switch self {
        case .hello:
            break
        case let .attach(id, cols, rows), let .resize(id, cols, rows):
            o["id"] = .string(id); o["cols"] = .number(Double(cols)); o["rows"] = .number(Double(rows))
        case let .detach(id), let .snapshot(id), let .markRead(id), let .handoff(id):
            o["id"] = .string(id)
        case let .input(id, data):
            o["id"] = .string(id); o["data_b64"] = .string(data.base64EncodedString())
        case let .new(kind, prompt, worktree, project, pearlId, title):
            o["kind"] = .string(kind)
            o["prompt"] = prompt.map(JSONValue.string) ?? .null
            o["worktree"] = worktree.map(JSONValue.string) ?? .null
            o["project"] = project.map(JSONValue.string) ?? .null
            o["pearl_id"] = pearlId.map(JSONValue.string) ?? .null
            o["title"] = title.map(JSONValue.string) ?? .null
            o["argv"] = .null
        case let .send(id, text):
            o["id"] = .string(id); o["text"] = .string(text)
        case let .approve(id, requestId, decision):
            o["id"] = .string(id); o["request_id"] = .string(requestId); o["decision"] = .string(decision.rawValue)
        case let .kill(id, resume):
            o["id"] = .string(id); o["resume"] = .bool(resume)
        case let .diff(id, base, path, seq):
            o["id"] = .string(id); o["base"] = .string(base.rawValue); o["path"] = path.map(JSONValue.string) ?? .null
            o["seq"] = .number(Double(seq))
        case let .diffRevert(id, base, hunkId, seq):
            o["id"] = .string(id); o["base"] = .string(base.rawValue); o["hunk_id"] = .string(hunkId); o["seq"] = .number(Double(seq))
        case let .diffStage(id, hunkId, seq), let .diffUnstage(id, hunkId, seq):
            // Stage / unstage are index operations: the uncommitted view only.
            o["id"] = .string(id); o["base"] = .string(DiffBase.uncommitted.rawValue); o["hunk_id"] = .string(hunkId)
            o["seq"] = .number(Double(seq))
        case let .diffReview(id, base, comments, seq):
            o["id"] = .string(id); o["base"] = .string(base.rawValue); o["comments"] = .array(comments.map(\.json))
            o["seq"] = .number(Double(seq))
        case let .board(ask, with, seq):
            o["ask"] = .string(ask); o["with"] = with; o["seq"] = .number(Double(seq))
        }
        return .object(o)
    }

    public func encode() -> Data {
        // JSONValue's encoder never fails for a value we built ourselves.
        (try? FlowFrames.encoder.encode(json)) ?? Data("{}".utf8)
    }
}

public enum FlowDecision: String, Sendable, Equatable {
    case allow, deny, allowSession = "allow_session"
}
