import XCTest

/// SmoothFlow iOS UI tests against the mock flow server (SMOODEV-3139).
///
/// Contract: `SMOOTHFLOW_MOCK_URL` (e.g. `ws://127.0.0.1:8787/ws`) must be in the
/// runner's environment — `TEST_RUNNER_SMOOTHFLOW_MOCK_URL=… xcodebuild test` on
/// the simulator — with `node mock/server.mjs <port>` already listening. Every
/// test skips without it. The app gets the URL + `SMOOTHFLOW_UI_TEST=1` as its
/// launch environment, so it dials the mock over a bare WebSocket and keeps its
/// settings in a throwaway defaults suite.
@MainActor
final class SmoothFlowUITests: XCTestCase {
    private var app: XCUIApplication!
    private var mockURL = ""

    // Async overrides on purpose: under Swift 6 XCTest's synchronous `setUp` /
    // `tearDown` are nonisolated, so a main-actor test class cannot touch `app`
    // from them; the async variants may carry the class's isolation.
    override func setUp() async throws {
        continueAfterFailure = false
        guard let url = ProcessInfo.processInfo.environment["SMOOTHFLOW_MOCK_URL"], !url.isEmpty else {
            throw XCTSkip("SMOOTHFLOW_MOCK_URL is not set — run `node mock/server.mjs 8787` and export TEST_RUNNER_SMOOTHFLOW_MOCK_URL=ws://127.0.0.1:8787/ws")
        }
        mockURL = url
        // The mock is stateful for the whole run; put it back to its seed so no test
        // sees what another left behind (test order is not a contract).
        try MockObserver.reset(url)
        app = XCUIApplication()
        app.launchEnvironment["SMOOTHFLOW_MOCK_URL"] = url
        app.launchEnvironment["SMOOTHFLOW_UI_TEST"] = "1"
        // Xcode asks for every log line of the app on its output as well, XCTest's own among
        // them: over a million a run. On a busy machine the app then waits for somebody to
        // read them until the test times out.
        app.launchEnvironment["OS_ACTIVITY_DT_MODE"] = "NO"
        app.launch()
    }

    override func tearDown() async throws {
        if let run = testRun, run.totalFailureCount > 0, let app {
            let shot = XCTAttachment(screenshot: app.screenshot())
            shot.name = "failure-\(name)"
            shot.lifetime = .keepAlways
            add(shot)
        }
        app?.terminate()
    }

    // MARK: - helpers

    // What has to happen gets 30 s everywhere: GitHub's machine stands still for 20 s now and
    // then, and a wait that succeeds costs nothing. Shorter ones are there on purpose.

    /// Any element carrying `identifier`, whatever its type (SwiftUI decides).
    private func element(_ identifier: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: identifier).firstMatch
    }

    private func waitFor(_ identifier: String, timeout: TimeInterval = 30, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let el = element(identifier)
        XCTAssertTrue(el.waitForExistence(timeout: timeout), "no element `\(identifier)` within \(timeout)s", file: file, line: line)
        return el
    }

    /// Swipes a list up until `identifier` is on screen: rows below the
    /// fold are lazy (not in the tree), and the grouped list (th-741245) moves
    /// rows around, so tests find rows by identifier, never by position.
    private func scrollTo(_ identifier: String, on screen: String = "sessions.list", maxSwipes: Int = 8, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let el = element(identifier)
        let list = waitFor(screen, file: file, line: line)
        var swipes = 0
        while !(el.exists && el.isHittable), swipes < maxSwipes {
            list.swipeUp(velocity: .slow)
            swipes += 1
        }
        XCTAssertTrue(el.waitForExistence(timeout: 30) && el.isHittable, "no on-screen `\(identifier)` after \(swipes) swipes", file: file, line: line)
        return el
    }

    private func waitForText(containing text: String, timeout: TimeInterval = 30, file: StaticString = #filePath, line: UInt = #line) {
        let q = app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", text)).firstMatch
        XCTAssertTrue(q.waitForExistence(timeout: timeout), "no text containing `\(text)` within \(timeout)s", file: file, line: line)
    }

    // MARK: - tests

    /// Any page can open a pairing link, so it asks first and sends nothing before the yes.
    func testALinkFromOutsideAsksBeforeItPairs() throws {
        _ = waitFor("sessions.list")
        let link = URL(string: "smoothflow://pair?v=1&p=1a2b3c4d&d=daemon-0123456789ab&k=hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo&c=EDJUdpi63P4BI0VniavN7w&l=studio&u=https%3A%2F%2Fstudio.ts.net.other.invalid%3A8443")!
        app.open(link)
        XCTAssertEqual(waitFor("pair.ask").label, "Connect to studio?")
        XCTAssertEqual(element("pair.ask.host").label, "studio.ts.net.other.invalid")
        XCTAssertFalse(element("pair.message").exists)
        element("pair.ask.no").tap()
        XCTAssertTrue(element("pair.ask").waitForNonExistence(timeout: 30))
        // Still with the Mac it had.
        _ = waitFor("sessions.list")
        XCTAssertFalse(element("connect.pair").exists)

        // Nor does it wait for iOS to say whether notifications are allowed.
        app.launchEnvironment["SMOOTHFLOW_SLOW_NOTIFICATIONS"] = "1"
        app.open(link)
        waitFor("pair.ask.yes").tap()
        // Now it dials, and nobody can be there.
        XCTAssertTrue(waitFor("pair.message", timeout: 40).label.hasPrefix("Couldn't start pairing"))
        XCTAssertFalse(element("pair.ask").exists)
    }

    /// The code on the Mac, then an agent that wants a login: yes, no and later. The mock
    /// opens what the phone sealed with its own code (mock/board/vault.mjs).
    func testApprovingASignInFromThePhone() throws {
        _ = waitFor("sessions.list")
        let mac = try MockObserver(url: mockURL)
        defer { mac.close() }
        func vault(_ with: [String: Any] = [:]) {
            mac.send(["channel": "flow", "type": "flow.mock.vault"].merging(with) { $1 })
        }
        var link = ""
        vault()
        XCTAssertTrue(mac.wait(timeout: 30) { m in
            guard m["type"] as? String == "flow.mock.vault.ok", let l = m["link"] as? String else { return false }
            link = l
            return true
        })
        app.open(URL(string: link)!)
        waitFor("approvals.connect").tap()
        waitForText(containing: "You can approve from here now")
        keepShot("approvals-on")
        waitFor("approvals.done").tap()

        vault(["agent": "ivy", "choices": [["id": "l1", "title": "GitHub", "username": "ada@example.test"], ["id": "l2", "title": "GitHub, work", "username": "ada@work.example.test"]]])
        waitForText(containing: "ivy wants to sign in to github.com")
        keepShot("approvals-question")
        app.buttons.containing(NSPredicate(format: "label CONTAINS 'work.example'")).firstMatch.tap()
        waitFor("signin.yes").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("signin.yes").exists })

        vault(["agent": "bob"])
        waitForText(containing: "bob wants to sign in to github.com")
        let title = waitFor("signin.title").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        title.press(forDuration: 0.05, thenDragTo: title.withOffset(CGVector(dx: 0, dy: 400)))
        let later = waitFor("signin.later")
        XCTAssertTrue(waitUntil(timeout: 30) { later.isHittable })
        keepShot("approvals-later")
        later.tap()
        waitFor("signin.no").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("signin.no").exists })

        // While another sheet is open, it waits for that to close.
        waitFor("home.start").tap()
        let said = waitFor("start.said")
        vault(["agent": "eve"])
        XCTAssertTrue(mac.wait(timeout: 30) { $0["type"] as? String == "flow.mock.vault.ok" })
        XCTAssertFalse(waitUntil(timeout: 2) { self.element("signin.no").isHittable })
        XCTAssertTrue(said.exists)
        app.navigationBars.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.98)))
        waitForText(containing: "eve wants to sign in to github.com")
        waitFor("signin.no").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("signin.no").exists })

        vault()
        XCTAssertTrue(mac.wait(timeout: 30) { $0["type"] as? String == "flow.mock.vault.ok" && ($0["log"] as? [String]) == ["yes l2", "no", "no"] })
    }

    private func keepShot(_ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    /// The mock does the Guard's half on its own (mock/board/screen.mjs), with a real picture.
    func testTheMacsScreenIsAllowedOnceThenSeenAndMoved() throws {
        let mac = try MockObserver(url: mockURL)
        defer { mac.close() }
        var told: [String: Any] = [:], asked = 0
        func ask(_ with: [String: Any] = [:]) {
            asked += 1
            mac.send(["channel": "flow", "type": "flow.mock.screen", "ref": asked].merging(with) { $1 })
            XCTAssertTrue(mac.wait(timeout: 30) { m in
                guard m["type"] as? String == "flow.mock.screen.ok", m["ref"] as? Int == asked else { return false }
                told = m
                return true
            })
        }
        func looks() -> [[String: Any]] { ask(); return told["looks"] as? [[String: Any]] ?? [] }

        /// The buttons and the pointer aren't the picture, so only a part without them.
        func isShown(_ canvas: XCUIElement) -> Bool {
            guard let all = canvas.screenshot().image.cgImage, let part = all.cropping(to: CGRect(x: all.width / 4, y: all.height / 2, width: all.width / 2, height: all.height / 8)) else { return false }
            var grey = [UInt8](repeating: 0, count: 64 * 64)
            guard let c = CGContext(data: &grey, width: 64, height: 64, bitsPerComponent: 8, bytesPerRow: 64, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return false }
            c.draw(part, in: CGRect(x: 0, y: 0, width: 64, height: 64))
            return grey.filter { $0 > 12 }.count > 64 * 64 / 2
        }

        ask(["looking": true])
        defer { ask(["looking": false]) }
        waitFor("home.screen").tap()
        let digits = waitFor("screen.digits").label
        ask()
        XCTAssertEqual(told["digits"] as? String, digits, "both have to show the same")
        XCTAssertFalse(element("screen.canvas").exists)
        keepShot("screen-digits")
        // The Mac may be seen only through another app here: leaving to answer must not end it.
        XCUIDevice.shared.press(.home)
        RunLoop.current.run(until: Date().addingTimeInterval(3))
        app.activate()
        XCTAssertTrue(waitUntil(timeout: 30) { self.element("screen.digits").exists && self.element("screen.digits").label != digits }, "it asks again by itself")
        XCUIDevice.shared.press(.home)
        RunLoop.current.run(until: Date().addingTimeInterval(3))
        ask(["allow": true])
        app.activate()
        let canvas = waitFor("screen.canvas")
        XCTAssertTrue(waitUntil(timeout: 30) { isShown(canvas) }, "the Mac sent a picture, but it isn't on the screen")
        XCTAssertTrue(waitUntil(timeout: 30) { !looks().isEmpty && told["drew"] as? Int ?? 0 > 0 })
        keepShot("screen-live")
        // It goes after the pointer by itself.
        let start = looks().count
        XCTAssertTrue(waitUntil(timeout: 30) { looks().count > start + 5 }, "it doesn't follow the pointer")

        let follow = waitFor("screen.follow")
        XCTAssertTrue(follow.isSelected)
        canvas.swipeLeft()
        XCTAssertTrue(waitUntil(timeout: 30) { !follow.isSelected }, "moving it by hand has to stop the following")
        let wide = { ((looks().last?["rect"] as? [[Double]])?.last?.first) ?? 0 }
        let before = wide()
        canvas.pinch(withScale: 2.5, velocity: 2)
        XCTAssertTrue(waitUntil(timeout: 30) { wide() < before * 0.8 }, "a pinch shows less of it, larger")
        keepShot("screen-close-up")
        canvas.doubleTap()
        XCTAssertTrue(waitUntil(timeout: 30) { wide() >= 1919 }, "a double tap shows all of it")
        keepShot("screen-whole")
        XCUIDevice.shared.orientation = .landscapeLeft
        defer { XCUIDevice.shared.orientation = .portrait }
        XCTAssertTrue(waitUntil(timeout: 30) { canvas.frame.width > canvas.frame.height })
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        let turned = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        (turned.name, turned.lifetime) = ("screen-landscape", .keepAlways)
        add(turned)
        waitFor("screen.displays").tap()
        app.buttons["Studio Display"].firstMatch.tap()
        XCTAssertTrue(waitUntil(timeout: 30) { looks().last?["display"] as? Int == 2 })
        XCTAssertTrue(waitUntil(timeout: 30) { isShown(canvas) })
        waitFor("screen.close").tap()
        XCUIDevice.shared.orientation = .portrait

        // Next time nobody at the Mac is asked.
        waitFor("home.screen").tap()
        let again = waitFor("screen.canvas")
        XCTAssertFalse(element("screen.digits").exists)
        XCTAssertTrue(waitUntil(timeout: 30) { isShown(again) })
        waitFor("screen.close").tap()
        _ = waitFor("sessions.list")
    }

    /// SmoothFlow was closed, and a tap on "Approval needed" starts it (SMOODEV-4340).
    func testATappedNotificationGoesToTheQuestion() throws {
        let mac = try MockObserver(url: mockURL)
        defer { mac.close() }
        func ask(_ ref: Int, _ with: [String: Any]) {
            mac.send(["channel": "flow", "type": "flow.mock.screen", "ref": ref].merging(with) { $1 })
            XCTAssertTrue(mac.wait(timeout: 30) { $0["type"] as? String == "flow.mock.screen.ok" && $0["ref"] as? Int == ref })
        }
        ask(4001, ["agents": ["question": ["id": UUID().uuidString, "agent": "ivy", "app": "Notes", "isSensitive": false]]])
        app.terminate()
        app.launchEnvironment["SMOOTHFLOW_TAPPED"] = "smoothflow://mac"
        app.launch()
        XCTAssertTrue(waitUntil(timeout: 30) { self.element("screen.digits").exists || self.element("screen.canvas").exists })
        if element("screen.digits").exists { ask(4002, ["allow": true]) }
        waitFor("screen.question.once").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { self.element("screen.agent").exists && self.element("screen.agent").label.contains("ivy is using Notes") })
        // Once: closing it doesn't bring it back.
        waitFor("screen.close").tap()
        _ = waitFor("sessions.list")
        RunLoop.current.run(until: Date().addingTimeInterval(2))
        XCTAssertFalse(element("screen.canvas").exists)
    }

    /// From Home to the agent's window, then over to the person and back (SMOODEV-4324).
    func testAnAgentIsWatchedTakenOverHandedBackAndStopped() throws {
        let mac = try MockObserver(url: mockURL)
        defer { mac.close() }
        var told: [String: Any] = [:], asked = 2000
        func ask(_ with: [String: Any] = [:]) {
            asked += 1
            mac.send(["channel": "flow", "type": "flow.mock.screen", "ref": asked].merging(with) { $1 })
            XCTAssertTrue(mac.wait(timeout: 30) { m in
                guard m["type"] as? String == "flow.mock.screen.ok", m["ref"] as? Int == asked else { return false }
                told = m
                return true
            })
        }
        func display() -> Int? { ask(); return (told["looks"] as? [[String: Any]])?.last?["display"] as? Int }
        func said() -> [String] { ask(); return (told["said"] as? [[String: Any]] ?? []).compactMap { $0.keys.first } }
        func words(_ id: String, _ s: String) { XCTAssertTrue(waitUntil(timeout: 30) { self.element(id).exists && self.element(id).label.contains(s) }, "\(id) should say \(s)") }
        let window: [String: Any] = ["id": 4_294_967_295, "name": "Notes", "size": [1200, 800], "scale": 2, "origin": [2100, 150], "takesInput": false]
        let q = UUID().uuidString, sensitive = UUID().uuidString

        _ = waitFor("sessions.list")
        XCTAssertFalse(element("home.agent").exists)
        ask(["agents": ["question": ["id": q, "agent": "ivy", "app": "Notes", "isSensitive": false]]])
        words("home.agent", "ivy wants to use Notes")
        keepShot("agent-home-asks")
        element("home.agent").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { self.element("screen.digits").exists || self.element("screen.canvas").exists })
        if element("screen.digits").exists { ask(["allow": true]) }
        words("screen.question", "ivy wants to use Notes")
        XCTAssertTrue(element("screen.question.always").exists)
        RunLoop.current.run(until: Date().addingTimeInterval(1.5))
        keepShot("agent-question")
        element("screen.question.once").tap()
        words("screen.agent", "ivy is using Notes")
        XCTAssertFalse(element("screen.question").exists)

        // It came for the agent, so it goes to its window once there is one.
        ask(["agents": ["window": window]])
        XCTAssertTrue(waitUntil(timeout: 30) { display() == 4_294_967_295 })
        _ = waitFor("screen.agent.whole")
        XCTAssertFalse(element("screen.keyboard").exists, "only to look at")
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        keepShot("agent-watch")
        element("screen.agent.whole").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { display() == 0 })
        waitFor("screen.agent.watch").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { display() == 4_294_967_295 })

        element("screen.agent.takeOver").tap()
        words("screen.agent", "You have taken over. ivy waits.")
        XCTAssertTrue(waitUntil(timeout: 30) { display() == 2 }, "the display the window is on")
        ask()
        XCTAssertEqual(told["pointer"] as? [Double], [780, 550], "in the middle of the window")
        _ = waitFor("screen.keyboard")
        RunLoop.current.run(until: Date().addingTimeInterval(1.5))
        keepShot("agent-taken-over")
        element("screen.agent.handBack").tap()
        words("screen.agent", "ivy is using Notes")
        XCTAssertTrue(waitUntil(timeout: 30) { display() == 4_294_967_295 })

        ask(["agents": ["question": ["id": sensitive, "agent": "bob", "app": "Mail", "isSensitive": true]]])
        words("screen.question", "bob wants to use Mail")
        XCTAssertFalse(element("screen.question.always").exists)
        XCUIDevice.shared.orientation = .landscapeLeft
        defer { XCUIDevice.shared.orientation = .portrait }
        RunLoop.current.run(until: Date().addingTimeInterval(1.5))
        let turned = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        (turned.name, turned.lifetime) = ("agent-question-landscape", .keepAlways)
        add(turned)
        element("screen.question.no").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("screen.question").exists })
        XCUIDevice.shared.orientation = .portrait

        waitFor("screen.agent.stop").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("screen.agent").exists })
        XCTAssertTrue(waitUntil(timeout: 30) { display() == 0 })
        XCTAssertEqual(said(), ["answer", "takeOver", "handBack", "answer", "stopAgents"])
        waitFor("screen.close").tap()
        _ = waitFor("sessions.list")
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("home.agent").exists })
    }

    /// Fingers are the Mac's mouse, and the keyboard is its keyboard.
    func testTheMacIsUsedFromThePhone() throws {
        let mac = try MockObserver(url: mockURL)
        defer { mac.close() }
        var told: [String: Any] = [:], asked = 1000
        func ask(_ with: [String: Any] = [:]) {
            asked += 1
            mac.send(["channel": "flow", "type": "flow.mock.screen", "ref": asked].merging(with) { $1 })
            XCTAssertTrue(mac.wait(timeout: 30) { m in
                guard m["type"] as? String == "flow.mock.screen.ok", m["ref"] as? Int == asked else { return false }
                told = m
                return true
            })
        }
        func pointer() -> [Double] { ask(); return told["pointer"] as? [Double] ?? [] }
        /// What came since the last time, in short: "left down", "type a", "scroll".
        var seen = 0
        func new() -> [String] {
            ask()
            let all = told["inputs"] as? [[String: Any]] ?? []
            defer { seen = all.count }
            return all.dropFirst(seen).map { m in
                if let b = m["button"] as? [String: Any] { return "\(b["_0"] ?? "") \(b["isDown"] as? Bool == true ? "down" : "up")" }
                if let t = m["type"] as? [String: Any] { return "type \(t["_0"] ?? "")" }
                if let k = m["key"] as? [String: Any] { return "key \(k["_0"] ?? "")" }
                return "scroll"
            }
        }
        func expect(_ what: [String], _ why: String) {
            var got: [String] = []
            _ = waitUntil(timeout: 5) { got += new(); return got.count >= what.count }
            XCTAssertEqual(got, what, why)
        }

        ask(["looking": false])
        waitFor("home.screen").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { self.element("screen.digits").exists || self.element("screen.canvas").exists })
        if element("screen.digits").exists { ask(["allow": true]) }
        let canvas = waitFor("screen.canvas")
        _ = waitFor("screen.keyboard")
        _ = new()
        RunLoop.current.run(until: Date().addingTimeInterval(1.5))
        keepShot("control-start")

        // The pointer goes with the finger; the picture goes past below it.
        let start = pointer()
        let middle = canvas.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        middle.press(forDuration: 0.02, thenDragTo: canvas.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.5)))
        XCTAssertTrue(waitUntil(timeout: 30) { pointer()[0] > start[0] + 60 }, "it moved from \(start) to \(pointer())")
        XCTAssertEqual(new(), [], "moving isn't clicking")

        canvas.tap()
        expect(["left down", "left up"], "a tap is a click")
        canvas.doubleTap()
        expect(["left down", "left up", "left down", "left up"], "two taps are two clicks")
        canvas.twoFingerTap()
        expect(["right down", "right up"], "two fingers are the right button")

        let before = pointer()
        middle.press(forDuration: 0.8, thenDragTo: canvas.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.6)))
        expect(["left down", "left up"], "holding is dragging")
        XCTAssertLessThan(pointer()[0], before[0] - 60)

        func wide() -> Double { ask(); return ((told["looks"] as? [[String: Any]])?.last?["rect"] as? [[Double]])?.last?.first ?? 0 }
        let close = wide()
        canvas.pinch(withScale: 0.4, velocity: -2)
        XCTAssertTrue(waitUntil(timeout: 30) { wide() > close * 1.4 }, "a pinch shows more")
        waitFor("screen.fit").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { wide() >= 3839 }, "both displays fit")
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        keepShot("control-both-displays")
        XCTAssertEqual(new().filter { $0 != "scroll" }, [], "a pinch clicks nothing")
        waitFor("screen.fit").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { wide() < 1000 }, "and back to reading size")

        waitFor("screen.mouse").tap()
        waitFor("screen.button.middle").tap()
        expect(["middle down", "middle up"], "the middle button")
        keepShot("control-buttons")
        waitFor("screen.mouse").tap()

        waitFor("screen.keyboard").tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 30))
        XCTAssertTrue(waitFor("screen.canvas").frame.maxY <= app.keyboards.firstMatch.frame.minY, "the picture ends above the keyboard")
        app.typeText("hi")
        expect(["type h", "type i"], "letters")
        app.buttons["Command"].firstMatch.tap()
        app.typeText("c")
        expect(["key cmd+c"], "a shortcut")
        app.typeText("c")
        expect(["type c"], "⌘ counts once")
        waitFor("screen.key.escape").tap()
        app.typeText("\n")
        expect(["key escape", "key return"], "keys")
        keepShot("control-keyboard")
        waitFor("screen.keyboard").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.app.keyboards.firstMatch.exists })

        waitFor("screen.help").tap()
        waitForText(containing: "Drags and drops")
        keepShot("control-help")
        app.swipeDown(velocity: .fast)
        app.swipeDown(velocity: .fast)
        XCTAssertTrue(waitUntil(timeout: 30) { !self.app.staticTexts["Your fingers"].exists })
        waitFor("screen.hide").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("screen.close").exists })
        keepShot("control-hidden")
        waitFor("screen.show").tap()
        waitFor("screen.close").tap()
        _ = waitFor("sessions.list")
    }

    func testANoAtTheMacIsSaid() throws {
        let mac = try MockObserver(url: mockURL)
        defer { mac.close() }
        waitFor("home.screen").tap()
        _ = waitFor("screen.digits")
        mac.send(["channel": "flow", "type": "flow.mock.screen", "allow": false])
        waitForText(containing: "said no")
        keepShot("screen-no")
        waitFor("screen.again").tap()
        _ = waitFor("screen.digits")
        waitFor("screen.close").tap()
    }

    /// The fixture fleet (mock/server.mjs seedSessions) renders with each row's
    /// state in its identifier, needs-you pinned first, and the limit/usage rows
    /// carry their subtitles. Rows below the fold are lazy (not in the tree), so
    /// the working row is scrolled to and the done row reached through its chip.
    func testSessionsListRendersFixtureWithStates() {
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you")
        _ = waitFor("sessions.row.fs-3041bbbb.limited", timeout: 30)
        waitForText(containing: "usage limit · resumes at", timeout: 30)
        waitForText(containing: "allow: git push", timeout: 30)
        let connection = waitFor("sessions.connection", timeout: 30)
        XCTAssertTrue(waitUntil(timeout: 30) { connection.label.contains("· connected") }, "header never said connected: \(connection.label)")
        // The needs-you chip carries its count (the permission row, plus the limited one on this fixture).
        let chip = waitFor("sessions.filter.needs_you", timeout: 30)
        XCTAssertTrue(waitUntil(timeout: 30) { chip.label.hasPrefix("Needs you · ") && chip.label != "Needs you · 0" }, "needs-you chip: \(chip.label)")
        _ = scrollTo("sessions.row.fs-1b8e05cc.working")
        waitFor("sessions.filter.done", timeout: 30).tap()
        _ = waitFor("sessions.row.fs-3033eeee.done", timeout: 30)
        waitForText(containing: "PR #2901 green", timeout: 30)
        element("sessions.filter.done").tap() // clear the filter
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you", timeout: 30)
    }

    /// The list is grouped (th-741245, Client Spec §4): every needs-you session
    /// sits in the pinned "Needs you" section, and — under the Working filter,
    /// where the whole fixture fits on screen — each session sits under its
    /// project's header, with the plain shell last under "shells" although it is
    /// fresher than the smooth rows. Empty groups hide under a filter.
    func testSessionsGroupedByProjectShellsLast() {
        let pinned = waitFor("sessions.group.needs-you")
        let needs = waitFor("sessions.row.fs-d3e842aa.needs_you", timeout: 30)
        XCTAssertGreaterThan(needs.frame.minY, pinned.frame.minY, "the permission row sits under the pinned header")
        XCTAssertEqual(app.descendants(matching: .any).matching(identifier: "sessions.row.fs-d3e842aa.needs_you").count, 1, "a pinned row is not repeated under its project")

        waitFor("sessions.filter.working", timeout: 30).tap()
        let smooai = waitFor("sessions.group.smooai", timeout: 30)
        let smooth = waitFor("sessions.group.smooth", timeout: 30)
        let shells = waitFor("sessions.group.shells", timeout: 30)
        let relay = waitFor("sessions.row.fs-3040dddd.working", timeout: 30)
        let supervisor = waitFor("sessions.row.fs-1b8e05cc.working", timeout: 30)
        let shell = waitFor("sessions.row.fs-devshell.working", timeout: 30)
        XCTAssertFalse(element("sessions.group.needs-you").exists, "an empty group hides under a filter")
        XCTAssertTrue(relay.frame.minY > smooai.frame.minY && relay.frame.minY < smooth.frame.minY, "the smooai row sits under its header")
        XCTAssertTrue(supervisor.frame.minY > smooth.frame.minY && supervisor.frame.minY < shells.frame.minY, "the smooth row sits under its header")
        XCTAssertGreaterThan(shells.frame.minY, smooth.frame.minY, "shells last")
        XCTAssertGreaterThan(shells.frame.minY, smooai.frame.minY, "shells last")
        XCTAssertGreaterThan(shell.frame.minY, shells.frame.minY, "the shell sits under shells")
        element("sessions.filter.working").tap() // clear the filter
        _ = waitFor("sessions.group.needs-you", timeout: 30)
    }

    /// A session that another client started reaches needs-you (the mock asks for
    /// permission 5 s in); tapping Allow on ITS inline card sends `flow.approve`:
    /// the mock flips it to working ("pushing"), which the row and a second
    /// observer socket both see — the observer proves the frame reached the
    /// server, not just the store. Creating a fresh session keeps the seeded
    /// fixture untouched for the other tests (the mock is stateful for the run).
    func testApproveAllowSendsFlowApprove() throws {
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you")
        let observer = try MockObserver(url: mockURL)
        defer { observer.close() }
        let title = "ui-approve \(Int.random(in: 1000 ... 9999))"
        observer.send(["channel": "flow", "type": "flow.new", "kind": "claude", "prompt": title])
        // The new row, once it needs us: identifier `sessions.row.<id>.needs_you` and the title inside it.
        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier BEGINSWITH 'sessions.row.' AND identifier ENDSWITH '.needs_you'"))
            .containing(NSPredicate(format: "label CONTAINS %@", title))
            .firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 30), "the new session never reached needs_you")
        row.descendants(matching: .any).matching(identifier: "approval.allow").firstMatch.tap()
        let seen = observer.wait(timeout: 30) { frame in
            guard frame["type"] as? String == "flow.session", let session = frame["session"] as? [String: Any] else { return false }
            return (session["title"] as? String)?.contains(title) == true && session["state"] as? String == "working" && session["detail"] as? String == "pushing"
        }
        XCTAssertTrue(seen, "the mock never broadcast the new session → working after Allow")
        // 3 s after an allow the mock finishes the session; the done filter brings its row on screen.
        waitFor("sessions.filter.done", timeout: 30).tap()
        let done = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier BEGINSWITH 'sessions.row.' AND identifier ENDSWITH '.done'"))
            .containing(NSPredicate(format: "label CONTAINS %@", title))
            .firstMatch
        XCTAssertTrue(done.waitForExistence(timeout: 30), "the app row never showed the allowed session as done")
        element("sessions.filter.done").tap() // clear the filter
        // The seeded permission row is still pending — this test did not consume it.
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you", timeout: 30)
    }

    /// (SMOODEV-4136) An engine `flow.error` — here the one `flow.new` gets for a
    /// harness the Mac can't launch — shows as a banner until dismissed, never
    /// silently dropped; and a sparse `flow.session` (no kind, title or unread,
    /// which Android always defaulted and iOS used to reject) still renders its
    /// row. Both arrive through the mock's `flow.mock.emit` hook.
    func testEngineErrorBannerAndSparseSession() throws {
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you")
        let observer = try MockObserver(url: mockURL)
        defer { observer.close() }
        observer.send(["channel": "flow", "type": "flow.mock.emit",
                       "frame": ["type": "flow.error", "code": "harness_unavailable", "message": "opencode is not on PATH"]])
        let banner = waitFor("flow.error", timeout: 30)
        XCTAssertTrue(banner.label.contains("opencode is not on PATH"), "banner: \(banner.label)")
        waitFor("flow.error.dismiss", timeout: 30).tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("flow.error").exists }, "the banner stayed after Dismiss")

        observer.send(["channel": "flow", "type": "flow.mock.emit",
                       "frame": ["type": "flow.session", "session": ["id": "fs-sparse01", "state": "working"]]])
        waitFor("sessions.filter.working", timeout: 30).tap()
        _ = waitFor("sessions.row.fs-sparse01.working", timeout: 30)
        element("sessions.filter.working").tap() // clear the filter
    }

    /// Opening a session shows the four tabs; Terminal renders the mock pane and
    /// Pearl the pearl id.
    func testSessionViewTabsRender() {
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you")
        scrollTo("sessions.row.fs-1b8e05cc.working").tap()
        _ = waitFor("session.state.working")
        for tab in ["chat", "terminal", "diff", "pearl"] { _ = waitFor("session.tab.\(tab)", timeout: 30) }
        element("session.tab.terminal").tap()
        let screen = waitFor("session.terminal.screen")
        XCTAssertTrue(waitUntil(timeout: 30) { (screen.label).contains("claude · th-1b8e05-supervisor") }, "terminal pane never showed the mock screen: \(screen.label)")
        element("session.tab.pearl").tap()
        waitForText(containing: "th-1b8e05", timeout: 30)
        element("session.tab.diff").tap()
        _ = waitFor("diff.summary", timeout: 30)
    }

    /// The Diff tab (th-26f5b9, Client Spec §14) against the mock's fixture: the
    /// file list for the last turn, the Uncommitted base with noise collapsed, a
    /// budget stub paged in by `flow.diff{path}`, Stage → `staged` → Unstage, a
    /// confirmed Revert (Cancel first, and nothing leaves), a long-press comment
    /// sent as ONE `flow.diff.review` steer, and a review to an agent waiting on
    /// an approval refused with the engine's `blocked` reason shown verbatim.
    func testDiffReviewStageRevertAndBlocked() throws {
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you")
        let observer = try MockObserver(url: mockURL)
        defer { observer.close() }
        scrollTo("sessions.row.fs-3040dddd.working").tap()
        waitFor("session.tab.diff", timeout: 30).tap()

        // Last turn (an agent's default): just the two files the turn touched.
        _ = waitFor("diff.summary")
        XCTAssertTrue(waitFor("diff.base.turn", timeout: 30).isSelected, "an agent opens on its last turn")
        _ = waitFor("diff.file.crates/smooth-pearls/src/store.rs", timeout: 30)
        _ = waitFor("diff.file.crates/smooth-pearls/src/migrate.rs", timeout: 30)
        XCTAssertFalse(element("diff.file.Cargo.lock").exists, "the lockfile is not part of the turn")

        // Uncommitted: the lockfile collapsed as noise; the budget stub opens by paging.
        element("diff.base.uncommitted").tap()
        let lock = waitFor("diff.file.Cargo.lock")
        XCTAssertEqual(lock.value as? String, "collapsed", "noise starts collapsed")
        waitFor("diff.file.docs/Decisions/ADR-012-pearls-sqlite.md", timeout: 30).tap()
        _ = waitFor("diff.hunk.h-adr-1", timeout: 30) // fetched with flow.diff{path}
        element("diff.files.back").tap()

        // Stage → the hunk reads staged (after flow.diff.changed → refresh) → Unstage.
        waitFor("diff.file.crates/smooth-pearls/src/store.rs", timeout: 30).tap()
        waitFor("diff.hunk.h-store-open.stage", timeout: 30).tap()
        XCTAssertTrue(observer.wait(timeout: 30) { $0["type"] as? String == "flow.diff.changed" && $0["id"] as? String == "fs-3040dddd" }, "no flow.diff.changed after stage")
        _ = waitFor("diff.hunk.h-store-open.staged", timeout: 30)
        waitFor("diff.hunk.h-store-open.unstage", timeout: 30).tap()
        _ = waitFor("diff.hunk.h-store-open.stage", timeout: 30)

        // Revert confirms: Cancel keeps the hunk; confirming reverts it.
        waitFor("diff.hunk.h-store-close.revert", timeout: 30).tap()
        let cancel = app.buttons["Cancel"]
        XCTAssertTrue(cancel.waitForExistence(timeout: 30), "revert asks first")
        cancel.tap()
        XCTAssertTrue(element("diff.hunk.h-store-close").waitForExistence(timeout: 30))
        element("diff.hunk.h-store-close.revert").tap()
        let confirm = app.buttons["Revert hunk"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 30))
        confirm.tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("diff.hunk.h-store-close").exists }, "the reverted hunk never left the diff")
        waitForText(containing: "Reverted a hunk", timeout: 30)

        // Long-press a line → comment → Send review: one steer, and the pending list clears.
        waitFor("diff.line.h-store-open.2", timeout: 30).press(forDuration: 1.0)
        let field = waitFor("diff.comment.field", timeout: 30)
        field.tap()
        field.typeText("why WAL here?")
        waitFor("diff.comment.add", timeout: 30).tap()
        _ = waitFor("diff.comment", timeout: 30)
        waitFor("diff.review.send", timeout: 30).tap()
        XCTAssertTrue(observer.wait(timeout: 30) { frame in
            frame["type"] as? String == "flow.event" && frame["id"] as? String == "fs-3040dddd" && (frame["text"] as? String)?.contains("why WAL here?") == true
        }, "the review never reached the agent as a steer")
        waitForText(containing: "Review sent", timeout: 30)
        XCTAssertFalse(element("diff.review.send").exists, "a sent review clears the pending comments")

        // An agent waiting on an approval refuses a review — said verbatim, comments kept.
        app.navigationBars.buttons.firstMatch.tap()
        waitFor("sessions.row.fs-d3e842aa.needs_you", timeout: 30).tap()
        waitFor("session.tab.diff", timeout: 30).tap()
        waitFor("diff.file.crates/smooth-pearls/src/store.rs", timeout: 30).tap()
        waitFor("diff.file.comment", timeout: 30).tap()
        let general = waitFor("diff.comment.field", timeout: 30)
        general.tap()
        general.typeText("split this file")
        waitFor("diff.comment.add", timeout: 30).tap()
        waitFor("diff.review.send", timeout: 30).tap()
        let notice = waitFor("diff.notice", timeout: 30)
        XCTAssertTrue(waitUntil(timeout: 30) { notice.label.hasPrefix("blocked:") && notice.label.contains("answer its approval first") }, "blocked reason: \(notice.label)")
        XCTAssertTrue(element("diff.review.send").exists, "a refused review keeps its comments")
    }

    /// In and out of sessions quickly, the one that waits for an approval included. The
    /// app once locked up for good when a session was opened right after leaving another.
    func testInAndOutOfSessionsStaysResponsive() {
        let rows = ["sessions.row.fs-d3e842aa.needs_you", "sessions.row.fs-3041bbbb.limited"]
        for round in 0 ..< 10 {
            for tab in ["session.tab.diff", "session.tab.chat", "session.tab.terminal"] {
                waitFor(rows[round % 2], timeout: 10).tap()
                waitFor(tab, timeout: 10).tap()
                app.navigationBars.buttons.firstMatch.tap()
            }
        }
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you", timeout: 10)
    }

    /// The Terminal tab is a live libghostty surface (th-a33f6a, Client Spec §10
    /// "phones must render live flow.output in a real terminal"): opening it
    /// sends `flow.attach`, the mock answers with a full redraw as
    /// `flow.output`, and the surface flips to `live` with that text in its
    /// viewport (read back from libghostty, not the snapshot). An accessory-bar
    /// key leaves as `flow.input` — the mock echoes input as output, which a
    /// second socket observes.
    func testTerminalIsLiveGhosttySurfaceAndSendsKeys() throws {
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you")
        scrollTo("sessions.row.fs-1b8e05cc.working").tap()
        let observer = try MockObserver(url: mockURL)
        defer { observer.close() }
        waitFor("session.tab.terminal", timeout: 30).tap()
        let screen = waitFor("session.terminal.screen")
        XCTAssertTrue(waitUntil(timeout: 30) { screen.value as? String == "live" }, "the surface never went live (flow.attach → flow.output): \(String(describing: screen.value))")
        XCTAssertTrue(waitUntil(timeout: 30) { screen.label.contains("claude · th-1b8e05-supervisor") }, "libghostty's viewport never showed the redraw: \(screen.label)")
        XCTAssertTrue(waitUntil(timeout: 30) { self.isDrawn(screen) }, "the terminal has text, but nothing of it is on the screen")
        waitFor("session.terminal.key.ctrlC", timeout: 30).tap()
        let ctrlC = Data([0x03]).base64EncodedString()
        let seen = observer.wait(timeout: 30) { frame in
            frame["type"] as? String == "flow.output" && frame["id"] as? String == "fs-1b8e05cc" && frame["data_b64"] as? String == ctrlC
        }
        XCTAssertTrue(seen, "^C from the accessory bar never reached the mock as flow.input")
    }

    /// Whether anything but the background can be seen of it. Its label can't
    /// tell: that is read from the terminal's memory.
    private func isDrawn(_ screen: XCUIElement) -> Bool {
        guard let image = screen.screenshot().image.cgImage else { return false }
        let (w, h) = (image.width, image.height)
        var grey = [UInt8](repeating: 0, count: w * h)
        guard let context = CGContext(data: &grey, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                                      space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return false }
        context.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        // The frame around it is drawn by the app.
        let edge = 40
        guard w > 2 * edge, h > 2 * edge else { return false }
        let ground = Int(grey[h / 2 * w + w / 2])
        var inked = 0
        for y in edge ..< h - edge {
            for x in edge ..< w - edge where abs(Int(grey[y * w + x]) - ground) > 60 { inked += 1 }
        }
        return inked > 50
    }

    /// An agent's terminal goes by the same frames, also for one that runs in a
    /// window of its own.
    func testAnAgentsTerminalOpensAndTakesKeys() throws {
        // The agent it started is a line on its card.
        XCTAssertTrue(scrollTo("home.agent.uma").label.contains("Claude Code, Opus 5.6"))
        shoot("start-helpers")
        scrollTo("home.agent.ivy").tap()
        let observer = try MockObserver(url: mockURL)
        defer { observer.close() }
        waitFor("agent.tab.terminal", timeout: 30).tap()
        let screen = waitFor("session.terminal.screen")
        XCTAssertTrue(waitUntil(timeout: 30) { screen.label.contains("Watching ivy") }, "nothing arrived: \(screen.label)")
        XCTAssertTrue(waitUntil(timeout: 30) { self.isDrawn(screen) }, "the terminal has text, but nothing of it is on the screen")
        waitFor("session.terminal.key.ctrlC", timeout: 30).tap()
        let ctrlC = Data([0x03]).base64EncodedString()
        XCTAssertTrue(observer.wait(timeout: 30) { $0["id"] as? String == "agent:ivy" && $0["data_b64"] as? String == ctrlC }, "the key never arrived")
        // An agent is written to with autocorrect, which corrects before anything is sent.
        let line = waitFor("session.terminal.writer", timeout: 30)
        line.tap()
        // Text put in by a test isn't corrected, taps on the keys are.
        for key in ["T", "e", "h", "space"] {
            XCTAssertTrue(app.keys[key].firstMatch.waitForExistence(timeout: 30), "no \(key) on the keyboard")
            app.keys[key].firstMatch.tap()
        }
        XCTAssertTrue(waitUntil(timeout: 30) { (line.value as? String)?.lowercased() == "the " }, "not corrected: \(line.value ?? "nothing")")
        line.typeText("plan ")
        shoot("start-writer")
        waitFor("session.terminal.writer.send", timeout: 30).tap()
        XCTAssertTrue(observer.wait(timeout: 30) { frame in
            guard frame["id"] as? String == "agent:ivy", let b64 = frame["data_b64"] as? String, let data = Data(base64Encoded: b64) else { return false }
            return String(decoding: data, as: UTF8.self).contains(" plan ")
        }, "what was written never arrived")
        XCTAssertTrue(observer.wait(timeout: 30) { $0["id"] as? String == "agent:ivy" && $0["data_b64"] as? String == Data([0x0D]).base64EncodedString() }, "nor did Return")
        // Return right after a typo: it is corrected first, then sent.
        for key in ["T", "e", "h"] {
            XCTAssertTrue(app.keys[key].firstMatch.waitForExistence(timeout: 30), "no \(key) on the keyboard")
            app.keys[key].firstMatch.tap()
        }
        app.keyboards.buttons["Send"].firstMatch.tap()
        XCTAssertTrue(observer.wait(timeout: 30) { frame in
            guard frame["id"] as? String == "agent:ivy", let b64 = frame["data_b64"] as? String, let data = Data(base64Encoded: b64) else { return false }
            return String(decoding: data, as: UTF8.self).contains("The")
        }, "Return sent it uncorrected")
        // The key that puts the keyboard away is in sight without scrolling the others.
        let keyboard = waitFor("session.terminal.key.keyboard", timeout: 30)
        XCTAssertEqual(keyboard.label, "Hide keyboard")
        XCTAssertTrue(app.frame.contains(keyboard.frame), "out of sight at \(keyboard.frame)")
        shoot("terminal-keyboard-up")
        keyboard.tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.app.keyboards.firstMatch.exists }, "the keyboard stayed")
        XCTAssertTrue(waitUntil(timeout: 30) { keyboard.label == "Show keyboard" }, keyboard.label)
        shoot("terminal-keyboard-away")
        waitFor("session.terminal.writes", timeout: 30).tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !line.exists })
        waitFor("session.terminal.writes", timeout: 30).tap()
        waitFor("agent.tab.chat", timeout: 30).tap()
        _ = waitFor("agent.composer.field", timeout: 30)
    }

    /// A closed agent goes on where it left off, from its row and from its page,
    /// and a running one's terminal is one tap from Home.
    /// SMOODEV-4336: from the photo library of the simulator, which has a few pictures.
    func testAPhotoGoesToAnAgentAndIntoItsTerminal() throws {
        scrollTo("home.agent.ivy").tap()
        pickAPhoto("agent.composer.attach")
        shoot("attach-chat")
        waitFor("agent.composer.field").tap()
        element("agent.composer.field").typeText("Look at this")
        element("agent.composer.send").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("attached.item").exists }, "it went with the message")
        XCTAssertTrue(app.staticTexts["Look at this"].waitForExistence(timeout: 30))
        XCTAssertTrue(element("talk.file").label.hasPrefix("Photo"), "by its name, not by where it is")
        shoot("attach-sent")
        element("agent.tab.terminal").tap()
        // The connection is lost halfway, and the photo gets there all the same.
        let mac = try MockObserver(url: mockURL)
        mac.send(["channel": "flow", "type": "flow.mock.lose"])
        XCTAssertTrue(mac.wait(timeout: 30) { $0["type"] as? String == "flow.mock.lose.ok" })
        mac.close()
        pickAPhoto("session.terminal.attach")
        shoot("attach-terminal")
        XCTAssertEqual(element("session.terminal.writer.send").label, "Send")
        element("session.terminal.writer.send").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { !self.element("attached.item").exists })
    }

    private func pickAPhoto(_ button: String) {
        waitFor(button).tap()
        app.buttons["Photos"].tap()
        let first = app.images.matching(NSPredicate(format: "label BEGINSWITH 'Photo'")).firstMatch
        XCTAssertTrue(first.waitForExistence(timeout: 60), "the photo library opens")
        // Another app draws it, so it can only be tapped by its place, and one that has only
        // just come up doesn't always notice.
        let none = app.staticTexts["Select Photos"]
        for _ in 1 ... 3 {
            first.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
            if waitUntil(timeout: 10, { !none.exists }) { break }
        }
        // The checkmark has no name of its own.
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.905, dy: 0.165)).tap()
        // A slow machine takes a while to read the photo, and only then it shows.
        let item = waitFor("attached.item", timeout: 30)
        XCTAssertTrue(waitUntil(timeout: 30) { item.label.contains("On your Mac") }, item.label)
    }

    func testAClosedAgentIsResumedAndItsTerminalIsOneTapAway() throws {
        XCTAssertTrue(scrollTo("home.agent.max").label.contains("Closed 3h ago"))
        XCTAssertTrue(scrollTo("home.agent.max").label.contains("Codex, GPT-6.3 Astra"))
        shoot("home-closed")
        scrollTo("home.agent.max").tap()
        // Home has a Resume of its own, so only the way back says the page is open.
        let back = app.navigationBars.buttons.firstMatch
        XCTAssertTrue(back.waitForExistence(timeout: 30), "the agent's page did not open")
        waitFor("resume.max", timeout: 30)
        XCTAssertFalse(app.descendants(matching: .any)["agent.composer.field"].exists, "nobody would read a message")
        shoot("agent-closed")
        back.tap()
        scrollTo("resume.max").tap()
        scrollTo("home.terminal.max").tap()
        let screen = waitFor("session.terminal.screen")
        XCTAssertTrue(waitUntil(timeout: 30) { screen.label.contains("Watching max") }, "nothing arrived: \(screen.label)")
        shoot("agent-resumed")
    }

    /// SMOODEV-4341: what was said, what it did, a word back, a question, and stop.
    func testAnAgentIsTalkedToWithoutItsTerminal() throws {
        scrollTo("home.project.th-login1").tap()
        waitFor("project.crew.ada", timeout: 30).tap()
        let working = waitFor("talk.working", timeout: 30)
        XCTAssertTrue(waitUntil(timeout: 30) { working.isHittable }, "it opens at the end")
        shoot("talk")
        app.swipeDown()
        // What comes now doesn't take the page away from somebody who reads further up.
        XCTAssertTrue(waitFor("talk.end", timeout: 30).isHittable)
        shoot("talk-table")
        let first = app.staticTexts["Earlier question 11"]
        for _ in 1 ... 4 where !first.isHittable { app.swipeDown() }
        waitFor("talk.earlier", timeout: 30).tap()
        XCTAssertTrue(app.staticTexts["Earlier question 7"].waitForExistence(timeout: 30))
        XCTAssertTrue(waitUntil(timeout: 30) { first.isHittable }, "what was on the screen stays there")
        shoot("talk-earlier")
        waitFor("talk.end", timeout: 30).tap()
        let work = app.descendants(matching: .any).matching(identifier: "talk.work")
        work.element(boundBy: work.count - 1).tap()
        let steps = app.descendants(matching: .any).matching(identifier: "talk.step")
        XCTAssertTrue(waitUntil(timeout: 30) { steps.count == 2 }, "\(steps.count) steps")
        shoot("talk-steps")
        steps.element(boundBy: 1).tap()
        XCTAssertTrue(app.staticTexts["The file changed since it was read"].waitForExistence(timeout: 30))
        shoot("talk-step")
        waitFor("talk.step.done").tap()

        waitFor("agent.composer.stop", timeout: 30).tap()
        XCTAssertTrue(app.staticTexts["Stopped"].waitForExistence(timeout: 30))
        let field = waitFor("agent.composer.field")
        field.tap()
        field.typeText("Please run the tests")
        shoot("talk-writing")
        waitFor("agent.composer.send").tap()
        let yes = waitFor("talk.option.0", timeout: 30)
        XCTAssertFalse(element("agent.composer.send").isEnabled, "this one takes no words")
        XCTAssertTrue(waitUntil(timeout: 30) { self.element("talk.option.2").isHittable }, "the question is in sight, above the keyboard")
        shoot("talk-question")
        yes.tap()
        XCTAssertTrue(app.staticTexts["You chose Yes. Done."].waitForExistence(timeout: 30))
        _ = waitFor("talk.copy", timeout: 30)
        shoot("talk-answered")
        XCTAssertFalse(element("talk.option.0").exists)
    }

    func testAQuestionTakesTheWordsOfThePersonOrOpensTheTerminal() throws {
        scrollTo("board.ask.open.bob").tap()
        XCTAssertTrue(waitFor("talk.option.0", timeout: 30).label.contains("Shared by every server"))
        XCTAssertFalse(element("talk.end").exists)
        XCTAssertFalse(element("talk.option.2").exists, "that one is the composer")
        shoot("talk-own-words")
        let field = waitFor("agent.composer.field")
        field.tap()
        field.typeText("In the keychain")
        waitFor("agent.composer.send").tap()
        XCTAssertTrue(app.staticTexts["Answered: In the keychain"].waitForExistence(timeout: 30))
        app.navigationBars.buttons.firstMatch.tap()
        scrollTo("home.project.th-login1").tap()
        waitFor("project.crew.eve", timeout: 30).tap()
        waitFor("talk.terminal", timeout: 30).tap()
        _ = waitFor("session.terminal.screen")
    }

    /// An agent on no pearl still has the steps and the files it wrote.
    func testAnAgentWithoutAPearlShowsItsStepsAndDocs() throws {
        scrollTo("home.agent.ivy").tap()
        waitFor("agent.tab.task", timeout: 30).tap()
        XCTAssertTrue(app.staticTexts["Measure it"].waitForExistence(timeout: 30))
        shoot("agent-steps")
        waitFor("agent.tab.docs", timeout: 30).tap()
        XCTAssertTrue(app.staticTexts["findings.md"].waitForExistence(timeout: 30))
        shoot("agent-docs")
    }

    /// Fly to a pearl nobody is on, put an agent on it, and come back to the pearls.
    func testAPearlIsFoundInTheSpaceAndStarted() throws {
        scrollTo("home.pearls").tap()
        let search = app.textFields.firstMatch
        XCTAssertTrue(search.waitForExistence(timeout: 30))
        XCTAssertTrue(waitUntil(timeout: 30) { self.app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'smooth, '")).firstMatch.exists }, "no project has its name")
        shoot("pearls-far")
        search.tap()
        search.typeText("Quieter\n")
        let open = app.buttons["Open Quieter alerts"].firstMatch
        XCTAssertTrue(open.waitForExistence(timeout: 30))
        // The flight there takes 0.7 s.
        XCTAssertTrue(waitUntil(timeout: 30) { self.app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Quieter alerts, '")).firstMatch.exists }, "the pearl has no name")
        shoot("pearls-card")
        open.tap()
        waitFor("project.composer.field").tap()
        shoot("pearls-start")
        element("project.composer.field").typeText("go")
        waitFor("project.composer.send").tap()
        XCTAssertTrue(waitUntil(timeout: 30) { (self.element("project.composer.field").value as? String)?.contains("go") != true || self.element("project.composer.field").value as? String == "Anything it should know? Or just: go" })
        app.navigationBars.buttons.firstMatch.tap()
        XCTAssertTrue(open.waitForExistence(timeout: 30), "the pearls are where they were")
        app.buttons["Done"].firstMatch.tap()
        _ = waitFor("sessions.list")
    }

    /// One field finds an agent, a project and a pearl, and opens each.
    /// A folder has a page, and an agent starts in it.
    func testAFolderOpensAndAnAgentStartsThere() throws {
        scrollTo("home.folders").tap()
        scrollTo("home.folder.smooth").tap()
        _ = waitFor("folder.title", timeout: 30)
        XCTAssertTrue(app.staticTexts["Where things stand"].waitForExistence(timeout: 30))
        shoot("folder")
        scrollTo("folder.file.login-plan.md", on: "folder.page").tap()
        XCTAssertTrue(app.staticTexts["The profile can wait."].waitForExistence(timeout: 30))
        shoot("folder-markdown")
        app.buttons["Done"].firstMatch.tap()
        scrollTo("folder.file.before.html", on: "folder.page").tap()
        XCTAssertTrue(app.staticTexts["This file is 17 MB, too big to send to a phone. Open it on the Mac."].waitForExistence(timeout: 30))
        shoot("folder-files")
        scrollTo("folder.file.login-audit.pdf", on: "folder.page").tap()
        XCTAssertTrue(app.navigationBars["login-audit"].waitForExistence(timeout: 30) || app.navigationBars["login-audit.pdf"].exists, "the PDF is not on screen")
        shoot("folder-pdf")
        // Its label is iOS's: a word before 26, a cross since.
        app.buttons.matching(NSPredicate(format: "label IN {'Done', 'Close', 'close'}")).firstMatch.tap()
        element("folder.page").swipeDown()
        element("folder.page").swipeDown()
        waitFor("folder.start", timeout: 30).tap()
        XCTAssertTrue(waitFor("start.folder.smooth", timeout: 30).isSelected)
        shoot("start-in-folder")
        waitFor("start.said", timeout: 30).tap()
        element("start.said").typeText("tidy folder")
        waitFor("start.go", timeout: 30).tap()
        // The agent's own page, which says where it is.
        _ = waitFor("agent.composer.field", timeout: 30)
        XCTAssertTrue(app.staticTexts["tidy-folder"].firstMatch.waitForExistence(timeout: 30))
        shoot("started")
    }

    /// One sentence, a folder that isn't there yet, and a team.
    func testATeamStartsInANewFolder() throws {
        waitFor("home.start").tap()
        waitFor("start.said", timeout: 30).tap()
        element("start.said").typeText("Build a recipe scaler")
        waitFor("start.new", timeout: 30).tap()
        waitForText(containing: "/dev/recipe-scaler", timeout: 30)
        XCTAssertEqual(element("start.go").label, "Start in recipe-scaler")
        XCTAssertEqual(app.switches["start.trust"].firstMatch.value as? String, "1", "nothing is in it to distrust")
        app.swipeUp()
        shoot("start-new-folder")
        waitFor("start.change", timeout: 30).tap()
        let build = waitFor("start.who.build", timeout: 30)
        XCTAssertTrue(waitUntil(timeout: 30) { build.frame.maxY < self.element("start.go").frame.minY }, "the choices are in sight")
        shoot("start-choices")
        build.tap()
        XCTAssertTrue(waitUntil(timeout: 30) { self.element("start.who").label.contains("1 helper") })
        shoot("start-team")
        element("start.go").tap()
        _ = waitFor("project.composer.field", timeout: 30)
        app.navigationBars.buttons.firstMatch.tap()

        // What the Mac refuses is said on the sheet, and nothing that was typed is lost.
        waitFor("home.start").tap()
        waitFor("start.said", timeout: 30).tap()
        element("start.said").typeText("look")
        pickAPhoto("start.attach")
        shoot("attach-start")
        waitFor("start.clone", timeout: 30).tap()
        waitFor("start.clone.from", timeout: 30).tap()
        element("start.clone.from").typeText("nonsense")
        element("start.go").tap()
        waitForText(containing: "is not a repository", timeout: 30)
        XCTAssertEqual(element("start.said").value as? String, "look")
        XCTAssertTrue(element("attached.item").exists)
        shoot("start-refused")
    }

    func testSearchFindsEverything() throws {
        waitFor("home.search").tap()
        let field = waitFor("search.field")
        _ = waitFor("search.project.th-login1", timeout: 30)
        shoot("search-start")
        field.typeText("quieter")
        let pearl = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'search.pearl.'")).firstMatch
        XCTAssertTrue(pearl.waitForExistence(timeout: 30), "the pearl isn't found")
        XCTAssertFalse(element("search.project.th-login1").exists)
        shoot("search-pearl")
        pearl.tap()
        _ = waitFor("project.composer.field")
        app.navigationBars.buttons.firstMatch.tap()
        waitFor("search.clear").tap()
        waitFor("search.field").typeText("ivy")
        waitFor("search.agent.ivy", timeout: 30).tap()
        _ = waitFor("agent.composer.field")
    }

    private func shoot(_ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    /// Steering sends `flow.send`: the mock echoes the text as a user event card,
    /// flips the row to working, then replies as the agent.
    func testSteerSendsFlowSend() {
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you")
        waitFor("sessions.filter.working", timeout: 30).tap() // the row sits below the fold unfiltered
        waitFor("sessions.row.fs-3040dddd.working").tap()
        let field = waitFor("session.steer.field")
        field.tap()
        field.typeText("run the tests")
        waitFor("session.steer.send", timeout: 30).tap()
        waitForText(containing: "run the tests", timeout: 30)
        waitForText(containing: "On it — \"run the tests\"", timeout: 30)
    }

    /// A plain terminal needs no words, and opens on the Mac.
    func testATerminalStartsInAFolder() throws {
        let observer = try MockObserver(url: mockURL)
        defer { observer.close() }
        waitFor("home.start").tap()
        waitFor("start.shell", timeout: 30).tap()
        XCTAssertFalse(element("start.said").exists)
        waitFor("start.folder.smooth", timeout: 30).tap()
        element("start.go").tap()
        XCTAssertTrue(observer.wait(timeout: 30) { frame in
            let s = frame["session"] as? [String: Any]
            return s?["kind"] as? String == "shell" && s?["worktree"] as? String == "/Users/you/dev/smooai/smooth"
        }, "no terminal was opened in the folder")
    }

    private func waitUntil(timeout: TimeInterval, _ cond: () -> Bool) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if cond() { return true }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        }
        return cond()
    }
}

/// A second client on the mock: records every frame so a test can prove a
/// broadcast happened server-side.
final class MockObserver: @unchecked Sendable {
    private let task: URLSessionWebSocketTask
    private let lock = NSLock()
    private var frames: [[String: Any]] = []
    private var ended: String?

    init(url: String) throws {
        guard let u = URL(string: url) else { throw NSError(domain: "MockObserver", code: 1, userInfo: [NSLocalizedDescriptionKey: "bad url \(url)"]) }
        task = URLSession.shared.webSocketTask(with: u)
        task.resume()
        receive()
    }

    private func receive() {
        task.receive { [weak self] result in
            guard let self else { return }
            guard case let .success(msg) = result else {
                if case let .failure(error) = result { fail(error) }
                return
            }
            if case let .string(text) = msg, let data = text.data(using: .utf8), let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                lock.lock()
                frames.append(obj)
                lock.unlock()
            }
            receive()
        }
    }

    func wait(timeout: TimeInterval, _ match: ([String: Any]) -> Bool) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            lock.lock()
            let hit = frames.contains(where: match)
            let isOver = ended != nil
            lock.unlock()
            if hit { return true }
            if isOver { return false }
            RunLoop.current.run(until: Date().addingTimeInterval(0.2))
        }
        return false
    }

    /// Puts the mock back to its seed. A socket that fails stays failed, and a busy simulator
    /// drops one now and then, so each try has its own.
    static func reset(_ url: String) throws {
        var whys: [String] = []
        for _ in 1 ... 3 {
            let socket = try MockObserver(url: url)
            defer { socket.close() }
            socket.send(["channel": "flow", "type": "flow.mock.reset"])
            if socket.wait(timeout: 30, { $0["type"] as? String == "flow.mock.reset.ok" }) { return }
            whys.append(socket.why ?? "no answer")
        }
        throw NSError(domain: "MockObserver", code: 2, userInfo: [NSLocalizedDescriptionKey: "the mock never acknowledged flow.mock.reset: \(whys)"])
    }

    /// Why the socket ended, if it did.
    private var why: String? {
        lock.lock()
        defer { lock.unlock() }
        return ended
    }

    private func fail(_ error: Error) {
        lock.lock()
        ended = ended ?? error.localizedDescription
        lock.unlock()
    }

    /// Send one frame (the mock's test hook `flow.mock.reset`).
    func send(_ frame: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame), let text = String(data: data, encoding: .utf8) else { return }
        task.send(.string(text)) { [weak self] error in if let error { self?.fail(error) } }
    }

    func close() { task.cancel(with: .normalClosure, reason: nil) }
}
