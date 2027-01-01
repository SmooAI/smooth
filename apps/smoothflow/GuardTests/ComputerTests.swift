import CoreGraphics
import XCTest
@testable import SmoothFlowGuard

final class ComputerTests: XCTestCase {
    private let t0 = Date(timeIntervalSince1970: 1_000_000)
    private let notes = "com.apple.Notes"

    private func access(_ p: ComputerPolicy, _ id: String, agent: String = "ivy", isActing: Bool = true, after: TimeInterval = 0) -> ComputerPolicy.Access {
        p.access(agent: agent, bundleId: id, isActing: isActing, own: "ai.smoo.smoothflow", now: t0 + after)
    }

    private func isRefused(_ a: ComputerPolicy.Access) -> Bool { if case .refused = a { true } else { false } }

    func testAnAppIsAskedAboutOncePerAgentAndHour() {
        var p = ComputerPolicy()
        XCTAssertEqual(access(p, notes), .ask(isSensitive: false))
        p.answer(.once, agent: "ivy", bundleId: notes, now: t0)
        XCTAssertEqual(access(p, notes, after: 3599), .allowed)
        XCTAssertEqual(access(p, notes, agent: "sam"), .ask(isSensitive: false))
        XCTAssertEqual(access(p, notes, after: 3601), .ask(isSensitive: false))
        p.answer(.always, agent: "ivy", bundleId: notes, now: t0)
        XCTAssertEqual(access(p, notes, agent: "sam", after: 1e6), .allowed)
    }

    func testNoHoldsForAnHourAndStopTakesTheHourBack() {
        var p = ComputerPolicy()
        p.answer(.no, agent: "ivy", bundleId: notes, now: t0)
        XCTAssertTrue(isRefused(access(p, notes, after: 60)))
        XCTAssertEqual(access(p, notes, after: 3601), .ask(isSensitive: false))
        p.answer(.once, agent: "ivy", bundleId: notes, now: t0)
        p.answer(.once, agent: "ivy2", bundleId: notes, now: t0)
        p.stop(agent: "ivy")
        XCTAssertEqual(access(p, notes), .ask(isSensitive: false))
        XCTAssertEqual(access(p, notes, agent: "ivy2"), .allowed, "another agent keeps its own")
    }

    func testMailIsNeverAllowedForGood() {
        var p = ComputerPolicy()
        XCTAssertEqual(access(p, "com.apple.mail"), .ask(isSensitive: true))
        p.answer(.always, agent: "ivy", bundleId: "com.apple.mail", now: t0)
        XCTAssertTrue(p.always.isEmpty)
        XCTAssertEqual(access(p, "com.apple.mail", after: 60), .allowed)
        XCTAssertEqual(access(p, "com.apple.mail", after: 3601), .ask(isSensitive: true))
        // Not even when it got into the saved list some other way.
        p.always = ["com.apple.mail"]
        XCTAssertEqual(access(p, "com.apple.mail", after: 3601), .ask(isSensitive: true))
    }

    func testSomeAppsAreNeverForAgentsWhateverWasSaved() {
        var p = ComputerPolicy()
        for id in ["ai.smoo.smoothflow", "ai.smoo.smoothflow.guard", "ai.smoo.bigsmooth", "com.apple.keychainaccess", "com.1password.1password", "com.apple.SecurityAgent"] {
            p.always.insert(id)
            p.answer(.once, agent: "ivy", bundleId: id, now: t0)
            XCTAssertTrue(isRefused(access(p, id)), id)
            XCTAssertTrue(isRefused(access(p, id, isActing: false)), id)
        }
        for id in ["com.apple.Terminal", "com.mitchellh.ghostty", "com.google.Chrome", "com.anthropic.claudefordesktop", "com.apple.ScriptEditor2"] {
            p.always.insert(id)
            XCTAssertTrue(isRefused(access(p, id)), id)
            XCTAssertEqual(access(p, id, isActing: false), .allowed, "looking is fine")
        }
    }

    func testTheOutlineSaysWhatIsThere() {
        let nodes = [
            ComputerNode(ref: nil, role: "window", name: "Groceries", depth: 0),
            ComputerNode(ref: 1, role: "button", name: "Add", isEnabled: false, depth: 1),
            ComputerNode(ref: 2, role: "text field", name: "Title", value: "two\nlines", isFocused: true, depth: 1),
            ComputerNode(ref: nil, role: "static text", name: "", value: "Milk", depth: 1),
        ]
        XCTAssertEqual(ComputerOutline.text(nodes), """
        window "Groceries"
          [a1] button "Add" disabled
          [a2] text field "Title" value="two ⏎ lines" focused
          static text value="Milk"
        """)
        XCTAssertEqual(ComputerOutline.matching(nodes, "milk").map(\.role), ["window", "static text"])
        XCTAssertTrue(ComputerOutline.matching(nodes, "eggs").isEmpty)
        let many = (0 ..< 500).map { ComputerNode(ref: $0, role: "button", name: "b\($0)", depth: 0) }
        XCTAssertEqual(ComputerOutline.text(many).split(separator: "\n").count, ComputerOutline.maxLines + 1)
        XCTAssertEqual(ComputerOutline.role("AXPopUpButton"), "pop up button")
        XCTAssertEqual(ComputerOutline.ref("a12"), 12)
        XCTAssertNil(ComputerOutline.ref("e12"), "that is a browser's")
    }

    func testARowWithOneTextIsOneLine() {
        func n(_ ref: Int?, _ role: String, _ value: String?, _ depth: Int) -> ComputerNode { ComputerNode(ref: ref, role: role, name: "", value: value, depth: depth) }
        let nodes = [n(nil, "table", nil, 0), n(1, "row", nil, 1), n(2, "cell", nil, 2), n(nil, "static text", "Milk", 3),
                     n(3, "row", nil, 1), n(4, "cell", nil, 2), n(nil, "static text", "Eggs", 3), n(5, "cell", nil, 2), n(nil, "static text", "12", 3),
                     n(6, "row", nil, 1), n(7, "cell", nil, 2), n(8, "button", nil, 3)]
        XCTAssertEqual(ComputerOutline.text(ComputerOutline.folded(nodes)), """
        table
          [a1] row "Milk"
          [a3] row
            [a4] cell "Eggs"
            [a5] cell "12"
          [a6] row
            [a7] cell
              [a8] button
        """)
    }

    /// The real engine on this process's own window. An app may always read itself, and
    /// such calls run on the calling thread, so this stays on the main one.
    @MainActor
    func testTheEngineReadsAndUsesAWindow() throws {
        final class Page: NSObject {
            let label = NSTextField(labelWithString: "nothing yet"), field = NSTextField(string: "old"), secret = NSSecureTextField(string: "hunter2")
            var isSent = false
            @objc func sent() { isSent = true }
            @objc func add() { label.stringValue = "added \(field.stringValue)" }
        }
        let page = Page(), w = NSWindow(contentRect: NSRect(x: 40, y: 40, width: 260, height: 160), styleMask: [.titled], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.title = "Computer test"
        w.contentView = NSStackView(views: [page.label, page.field, page.secret, NSButton(title: "Add it", target: page, action: #selector(Page.add))])
        w.orderBack(nil)
        defer { w.close() }
        let engine = ComputerEngine(), app = ComputerEngine.App(pid: getpid(), bundleId: "test", name: "Test")
        engine.isTrusted = { true }
        func ref(_ text: String, _ find: String) throws -> String {
            let line = try XCTUnwrap(text.split(separator: "\n").first { $0.contains(find) }, "\(find) in\n\(text)")
            return String(line.drop { $0 != "[" }.dropFirst().prefix { $0 != "]" })
        }
        let first = try engine.snapshot(app, find: nil)
        XCTAssertTrue(first.contains("window \"Computer test\""), first)
        XCTAssertFalse(first.contains("hunter2") || first.contains("•••"), first)
        let field = try ref(first, "value=\"old\""), button = try ref(first, "Add it"), secret = try ref(first, "(hidden)")
        try engine.type(app, ref: field, text: "milk é 👩‍👩‍👧", isAdding: false)
        try engine.click(app, ref: button, point: nil, count: 1, isRight: false)
        XCTAssertEqual(page.label.stringValue, "added milk é 👩‍👩‍👧")
        page.field.target = page
        page.field.action = #selector(Page.sent)
        try engine.click(app, ref: field, point: nil, count: 1, isRight: false)
        XCTAssertFalse(page.isSent, "a click on a field is not Return")
        do { try engine.type(app, ref: secret, text: "x", isAdding: false); XCTFail("typed a password") } catch { XCTAssertTrue("\(error)".contains("password")) }
        let again = try engine.snapshot(app, find: "Add it")
        XCTAssertEqual(try ref(again, "Add it"), button, "the same button keeps its ref")
        do { try engine.click(app, ref: "a99999", point: nil, count: 1, isRight: false); XCTFail("clicked nothing") } catch { XCTAssertTrue("\(error)".contains("new one")) }
    }

    func testKeysAreReadTheWayPeopleWriteThem() {
        XCTAssertEqual(ComputerKey("Return")?.code, 36)
        XCTAssertEqual(ComputerKey("cmd+shift+s")?.flags, [.maskCommand, .maskShift])
        XCTAssertEqual(ComputerKey("Cmd+S")?.code, 1)
        XCTAssertEqual(ComputerKey("cmd++")?.flags, [.maskCommand, .maskShift])
        XCTAssertNil(ComputerKey("hyper+s"))
        XCTAssertNil(ComputerKey("banana"))
        XCTAssertNil(ComputerKey(""))
    }

    func testMenuTitlesMatchWithoutTheirDotsAndTextStaysWhole() {
        XCTAssertTrue(ComputerEngine.sameTitle("Export as PDF…", "export as pdf"))
        XCTAssertFalse(ComputerEngine.sameTitle("Save", "Save As"))
        XCTAssertEqual("ab👩‍👩‍👧cd".chunked(3).map(String.init), ["ab👩‍👩‍👧", "cd"])
    }

    func testAnAppIsFoundByNameOrId() throws {
        let apps = [ComputerEngine.App(pid: 1, bundleId: notes, name: "Notes"), .init(pid: 2, bundleId: "a.x", name: "X"), .init(pid: 3, bundleId: "b.x", name: "X")]
        XCTAssertEqual(try ComputerEngine.find("notes", in: apps).pid, 1)
        XCTAssertEqual(try ComputerEngine.find("COM.apple.notes", in: apps).pid, 1)
        XCTAssertThrowsError(try ComputerEngine.find("x", in: apps))
        XCTAssertEqual(try ComputerEngine.find("b.x", in: apps).pid, 3)
        XCTAssertThrowsError(try ComputerEngine.find("Mail", in: apps))
    }

    func testTheSocketAnswersAndOnlyTheOwnerCanOpenIt() throws {
        let path = "/tmp/sfc-\(UUID().uuidString.prefix(8))/app.sock"
        defer { try? FileManager.default.removeItem(atPath: (path as NSString).deletingLastPathComponent) }
        let server = ComputerServer(path: path) { method, agent, params in
            if method == "no" { throw ComputerError("not that") }
            return "\(agent) \(method) \(params["n"] ?? "")"
        }
        try server.start()
        defer { server.stop() }
        XCTAssertEqual(try FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? Int, 0o600)
        let p = Process(), input = Pipe(), output = Pipe()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/nc")
        p.arguments = ["-U", path]
        p.standardInput = input
        p.standardOutput = output
        try p.run()
        input.fileHandleForWriting.write(Data("{\"method\":\"hi\",\"agent\":\"ivy\",\"params\":{\"n\":3}}\n{\"method\":\"no\"}\nrubbish\n".utf8))
        var got = Data()
        while got.filter({ $0 == 0x0A }).count < 3 {
            let more = output.fileHandleForReading.availableData
            if more.isEmpty { break }
            got.append(more)
        }
        p.terminate()
        XCTAssertEqual(String(decoding: got, as: UTF8.self), "{\"result\":\"ivy hi 3\"}\n{\"error\":{\"message\":\"not that\"}}\n{\"error\":{\"message\":\"bad request\"}}\n")
    }

    @MainActor
    func testAnAgentWaitsForTheAnswer() async throws {
        let use = ComputerUse()
        func ask() async -> Error? {
            await withCheckedContinuation { done in
                DispatchQueue.global().async {
                    do { try use.allow("ivy", app: "Notes", bundleId: "com.apple.Notes", isActing: true); done.resume(returning: nil) } catch { done.resume(returning: error) }
                }
            }
        }
        func answering(_ a: ComputerPolicy.Answer) async throws -> Error? {
            async let result = ask()
            for _ in 0 ..< 200 where use.question == nil { try await Task.sleep(for: .milliseconds(10)) }
            XCTAssertEqual(use.question?.agent, "ivy")
            use.answer(a)
            return await result
        }
        let refused = try await answering(.no)
        XCTAssertEqual((refused as? ComputerError)?.message, "agents can't use Notes: your user said no")
        let again = await ask()
        XCTAssertNotNil(again, "no is no, without a second question")
        XCTAssertNil(use.question)

        let other = ComputerUse()
        other.patience = 0.1
        let late = await withCheckedContinuation { done in
            DispatchQueue.global().async {
                do { try other.allow("ivy", app: "Notes", bundleId: "com.apple.Notes", isActing: true); done.resume(returning: "") } catch { done.resume(returning: (error as? ComputerError)?.message ?? "") }
            }
        }
        XCTAssertTrue(late.contains("hasn't answered"), late)
        // It can still be answered, and then the next try goes through.
        XCTAssertEqual(other.question?.app, "Notes")
        other.answer(.always)
        XCTAssertNil(other.question)
        try other.allow("sam", app: "Notes", bundleId: "com.apple.Notes", isActing: true)
        XCTAssertEqual((try other.handle("status", agent: "x", [:]) as? [String: Any])?["always"] as? [String], ["com.apple.Notes"])
        _ = try other.handle("forget", agent: "x", ["app": "com.apple.Notes"])
        XCTAssertThrowsError(try other.allow("sam", app: "Notes", bundleId: "com.apple.Notes", isActing: true))
        // Nothing is kept: a list on disk is one an agent could add to.
        let next = ComputerUse()
        next.patience = 0.1
        XCTAssertThrowsError(try next.allow("sam", app: "Notes", bundleId: "com.apple.Notes", isActing: true))
    }

    func testWindowNamesOfOtherAppsShowThatTheScreenIsAllowed() {
        func window(_ pid: Int32, _ name: String?, layer: Int = 0) -> [String: Any] {
            var w: [String: Any] = [kCGWindowOwnerPID as String: pid, kCGWindowLayer as String: layer]
            w[kCGWindowName as String] = name
            return w
        }
        XCTAssertFalse(ComputerUse.seesWindowNames([window(1, "mine"), window(2, nil), window(2, ""), window(3, "Menubar", layer: 24)], me: 1))
        XCTAssertTrue(ComputerUse.seesWindowNames([window(2, "Notes")], me: 1))
    }

    // MARK: taking over

    private final class Clock: @unchecked Sendable {
        private let lock = NSLock()
        private var at = Date(timeIntervalSince1970: 1_000_000)
        var now: Date { lock.withLock { at } }
        func go(on s: TimeInterval) { lock.withLock { at += s } }
    }

    private final class Phone: @unchecked Sendable {
        private let lock = NSLock()
        private var all: [ScreenTalk.Agents] = []
        let id = UUID()
        var last: ScreenTalk.Agents? { lock.withLock { all.last } }
        func come(to use: ComputerUse) { use.phoneCame(id) { [self] a, _ in lock.withLock { all.append(a) } } }
    }

    private static func said(_ e: Error?) -> String { (e as? ComputerError)?.message ?? "" }

    /// One call of an agent, without an app: what `handle` does once it found one.
    private func call(_ use: ComputerUse, _ method: String, stops: Int = 0, patience: TimeInterval = 5) async -> Error? {
        await withCheckedContinuation { done in
            DispatchQueue.global().async {
                do { try use.run(method, stops, Date() + patience, "ivy", "Notes", "com.apple.Notes") {}; done.resume(returning: nil) } catch { done.resume(returning: error) }
            }
        }
    }

    @MainActor private func until(_ what: String, _ done: () -> Bool) async {
        for _ in 0 ..< 500 where !done() { try? await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(done(), what)
    }

    @MainActor func testAgentsWaitWhileThePersonHasTheMac() async throws {
        let use = ComputerUse()
        let first = await call(use, "snapshot")
        XCTAssertNil(first)
        use.takeOver()
        XCTAssertTrue(use.isHeld)
        let late = await call(use, "snapshot", patience: 0.1)
        XCTAssertTrue(Self.said(late).contains("took over"), Self.said(late))

        async let reading = call(use, "snapshot")
        async let acting = call(use, "click")
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(use.work?.agent, "ivy")
        use.handBack()
        XCTAssertFalse(use.isHeld)
        let (read, acted) = await (reading, acting)
        XCTAssertNil(read, "reading goes on")
        // Whichever came first: the click was meant for what was there before, unless the agent has looked since.
        if let acted { XCTAssertTrue(Self.said(acted).contains("take a new snapshot"), Self.said(acted)) }
        let after = await call(use, "click")
        XCTAssertNil(after, "it has looked")
    }

    @MainActor func testAClickMeantForBeforeIsRefused() async throws {
        let use = ComputerUse()
        _ = await call(use, "snapshot")
        use.takeOver()
        async let waiting = call(use, "click")
        try await Task.sleep(for: .milliseconds(200))
        use.handBack()
        let waited = await waiting
        XCTAssertTrue(Self.said(waited).contains("take a new snapshot"), Self.said(waited))
        // It didn't call while the person had the Mac: what it saw is as old.
        let next = await call(use, "type")
        XCTAssertTrue(Self.said(next).contains("take a new snapshot"), Self.said(next))
        _ = await call(use, "screenshot")
        let then = await call(use, "type")
        XCTAssertNil(then)
    }

    @MainActor func testStopEndsATakeOverAndWhatWaited() async throws {
        let use = ComputerUse()
        use.takeOver()
        async let waiting = call(use, "snapshot")
        try await Task.sleep(for: .milliseconds(200))
        use.stop()
        XCTAssertFalse(use.isHeld)
        XCTAssertNil(use.work)
        let said = await Self.said(waiting)
        XCTAssertTrue(said.contains("pressed Stop"), said)
    }

    @MainActor func testStopWhileNoAgentIsNamedStopsThemAll() async throws {
        let use = ComputerUse()
        use.patience = 0.1
        func isAsked() -> Bool { (try? use.allow("ivy", app: "Notes", bundleId: "com.apple.Notes", isActing: true)) == nil }
        XCTAssertTrue(isAsked())
        await until("the question") { use.question != nil }
        use.answer(.once)
        XCTAssertFalse(isAsked())
        use.takeOver()
        XCTAssertNil(use.work)
        use.stop()
        XCTAssertFalse(use.isHeld)
        XCTAssertTrue(isAsked())
    }

    @MainActor func testAPhoneThatIsGoneIsAStop() async throws {
        let clock = Clock(), phone = Phone()
        let use = ComputerUse(now: { clock.now })
        use.patience = 0.1
        func isAsked() -> Bool { (try? use.allow("ivy", app: "Notes", bundleId: "com.apple.Notes", isActing: true)) == nil }
        XCTAssertTrue(isAsked())
        await until("the question") { use.question != nil }
        use.answer(.always)
        XCTAssertFalse(isAsked())

        phone.come(to: use)
        use.phoneSaid(phone.id, .takeOver)
        await until("the phone hears") { phone.last?.isHeld == true }
        use.phoneLeft(phone.id)
        clock.go(on: 9 * 60)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertTrue(use.isHeld, "it may come back")
        phone.come(to: use)
        try await Task.sleep(for: .milliseconds(100))
        clock.go(on: 9 * 60)
        // Still open, and it says so.
        use.phoneSaid(phone.id, .agents)
        try await Task.sleep(for: .milliseconds(100))
        clock.go(on: 9 * 60)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertTrue(use.isHeld)
        async let waiting = call(use, "snapshot")
        try await Task.sleep(for: .milliseconds(200))
        // A line that only looks open counts as gone, too.
        clock.go(on: 61)
        await until("the end") { !use.isHeld }
        let said = await Self.said(waiting)
        XCTAssertTrue(said.contains("pressed Stop"), said)
        XCTAssertTrue(isAsked(), "no agent goes on by itself")
    }

    @MainActor func testTakenOverAtTheMacNoPhoneIsMissed() async throws {
        let clock = Clock()
        let use = ComputerUse(now: { clock.now })
        use.takeOver()
        clock.go(on: 3600)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertTrue(use.isHeld)
        // Locking the Mac ends it all the same.
        use.leftAlone()
        XCTAssertFalse(use.isHeld)
        // And without a take over, locking changes nothing here.
        let other = ComputerUse()
        other.leftAlone()
        let fine = await call(other, "snapshot")
        XCTAssertNil(fine)
    }

    @MainActor func testAPhoneAnswersOnlyTheQuestionItShows() async throws {
        let use = ComputerUse(), phone = Phone()
        use.patience = 0.05
        func ask(_ app: String, _ id: String) -> Bool { (try? use.allow("ivy", app: app, bundleId: id, isActing: true)) != nil }
        XCTAssertFalse(ask("Mail", "com.apple.mail"))
        await until("the question") { use.question != nil }
        let q = use.question!
        // A phone that never came says nothing.
        use.phoneSaid(phone.id, .answer(question: q.id, with: .once))
        phone.come(to: use)
        await until("the phone hears") { phone.last?.question?.id == q.id }
        XCTAssertEqual(phone.last?.question, .init(id: q.id, agent: "ivy", app: "Mail", isSensitive: true))
        for a: ScreenTalk.FromPhone in [.answer(question: UUID(), with: .once), .answer(question: q.id, with: .always)] { use.phoneSaid(phone.id, a) }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(use.question, q, "neither counts")
        XCTAssertFalse(ask("Mail", "com.apple.mail"))
        use.phoneSaid(phone.id, .answer(question: q.id, with: .once))
        await until("the answer") { use.question == nil }
        XCTAssertTrue(ask("Mail", "com.apple.mail"))
        await until("the phone hears") { phone.last?.question == nil }

        XCTAssertFalse(ask("Notes", "com.apple.Notes"))
        await until("the next question") { use.question != nil }
        use.phoneSaid(phone.id, .answer(question: q.id, with: .no))
        use.phoneSaid(phone.id, .answer(question: use.question!.id, with: .always))
        await until("the answer") { use.question == nil }
        XCTAssertTrue(ask("Notes", "com.apple.Notes"))
    }

    /// Any program can ask this: names, and nothing to answer with.
    @MainActor func testWhatIsGoingOnIsToldInNames() async throws {
        let use = ComputerUse()
        XCTAssertEqual(use.nowInNames as NSDictionary, ["held": false])
        use.patience = 0.05
        XCTAssertThrowsError(try use.allow("ivy", app: "Mail", bundleId: "com.apple.mail", isActing: true))
        _ = await call(use, "snapshot")
        use.takeOver()
        await until("the question") { use.question != nil && use.work != nil }
        XCTAssertEqual(use.nowInNames as NSDictionary, ["held": true, "question": ["agent": "ivy", "app": "Mail"], "work": ["agent": "ivy", "app": "Notes"]])
        let told = await Task.detached { () -> (idle: Double?, signIn: Bool) in
            let now = try? use.handle("now", agent: "phone", [:]) as? [String: Any]
            return (now?["idle"] as? Double, now?["signIn"] != nil)
        }.value
        XCTAssertGreaterThanOrEqual(try XCTUnwrap(told.idle), 0)
        XCTAssertFalse(told.signIn)
        for m in ["answer", "stop", "takeOver", "takeover", "handBack", "handback", "stopAgents"] {
            XCTAssertThrowsError(try use.handle(m, agent: "ivy", ["app": "nothing like it"]), m)
        }
        XCTAssertTrue(use.isHeld)
        XCTAssertNotNil(use.question)
    }

    func testTheWindowInFrontIsTheOneShown() {
        func window(_ id: CGWindowID, pid: Int32 = 7, layer: Int = 0, isOnScreen: Bool = true, _ r: CGRect = CGRect(x: 10, y: 20, width: 300, height: 200)) -> [String: Any] {
            [kCGWindowOwnerPID as String: pid, kCGWindowLayer as String: layer, kCGWindowNumber as String: id, kCGWindowBounds as String: r.dictionaryRepresentation, kCGWindowIsOnscreen as String: isOnScreen]
        }
        let all = [window(1, pid: 8), window(2, layer: 25), window(3, CGRect(x: 0, y: 0, width: 20, height: 20)), window(4, isOnScreen: false), window(5), window(6)]
        XCTAssertEqual(AgentWindow.front(of: 7, in: all)?.id, 5)
        XCTAssertEqual(AgentWindow.front(of: 7, in: [all[3]])?.id, 4, "on another space, better than none")
        XCTAssertNil(AgentWindow.front(of: 9, in: all))
        let d = AgentWindow(id: 5, frame: CGRect(x: -1900, y: 40, width: 300, height: 200), scale: 1).display(named: "Notes", from: CGPoint(x: -1920, y: 0))
        XCTAssertEqual(d, .init(id: ScreenTalk.agentWindow, name: "Notes", size: CGSize(width: 300, height: 200), scale: 1, origin: CGPoint(x: 20, y: 40), takesInput: false))
    }
}
