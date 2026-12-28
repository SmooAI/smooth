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
}
