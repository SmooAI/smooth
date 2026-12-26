import XCTest

/// The README / docs screenshots in `apps/smoothflow-mobile/screenshots/` (SMOODEV-4191).
/// Drives the app against the mock flow server's seed fleet, like `SmoothFlowUITests`, and
/// writes one PNG per screen into `SCREENSHOT_DIR`, which `scripts/capture-screenshots.sh`
/// passes as `TEST_RUNNER_SCREENSHOT_DIR`. Without it (or without `SMOOTHFLOW_MOCK_URL`)
/// the test skips, so the CI UI-test run costs nothing extra.
///
/// Output names are `ios-<screen>.png`, the names the docs link to.
@MainActor
final class SmoothFlowScreenshotTests: XCTestCase {
    func testCaptureScreenshots() throws {
        let env = ProcessInfo.processInfo.environment
        guard let dir = env["SCREENSHOT_DIR"], !dir.isEmpty else {
            throw XCTSkip("SCREENSHOT_DIR not set — screenshots are produced by scripts/capture-screenshots.sh")
        }
        guard let url = env["SMOOTHFLOW_MOCK_URL"], !url.isEmpty else {
            throw XCTSkip("SMOOTHFLOW_MOCK_URL not set — scripts/capture-screenshots.sh starts the mock")
        }
        continueAfterFailure = false
        let outputDir = URL(fileURLWithPath: dir, isDirectory: true)
        try FileManager.default.createDirectory(at: outputDir, withIntermediateDirectories: true)

        // Back to the seed, so the frames don't depend on what ran before.
        let reset = try MockObserver(url: url)
        reset.send(["channel": "flow", "type": "flow.mock.reset"])
        let wasReset = reset.wait(timeout: 10) { $0["type"] as? String == "flow.mock.reset.ok" }
        reset.close()
        XCTAssertTrue(wasReset, "the mock never acknowledged flow.mock.reset")

        let app = XCUIApplication()
        app.launchEnvironment["SMOOTHFLOW_MOCK_URL"] = url
        app.launchEnvironment["SMOOTHFLOW_UI_TEST"] = "1"
        app.launch()
        defer { app.terminate() }

        func element(_ identifier: String) -> XCUIElement {
            app.descendants(matching: .any).matching(identifier: identifier).firstMatch
        }
        func waitFor(_ identifier: String, timeout: TimeInterval = 15) -> XCUIElement {
            let el = element(identifier)
            XCTAssertTrue(el.waitForExistence(timeout: timeout), "no element `\(identifier)` within \(timeout)s")
            return el
        }
        func snap(_ name: String) throws {
            // Let the push transition and the spinners' first frames settle.
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 1.5))
            try XCUIScreen.main.screenshot().pngRepresentation.write(to: outputDir.appendingPathComponent("ios-\(name).png"))
        }

        let connection = waitFor("sessions.connection")
        let connected = expectation(for: NSPredicate(format: "label CONTAINS %@", "· connected"), evaluatedWith: connection)
        wait(for: [connected], timeout: 15)
        _ = waitFor("sessions.row.fs-d3e842aa.needs_you")
        _ = waitFor("sessions.row.fs-3041bbbb.limited", timeout: 5)
        try snap("sessions")

        element("sessions.row.fs-d3e842aa.needs_you").tap()
        _ = waitFor("session.state.needs_you")
        _ = waitFor("session.tab.chat", timeout: 5)
        XCTAssertTrue(app.staticTexts["Allow this command?"].waitForExistence(timeout: 10), "the approval card should render")
        try snap("session")
    }

    /// Opens every screen the way a person would, in both looks, and leaves a picture of
    /// each in `TOUR_DIR`. It fails when a way in is missing. For design work, not the docs.
    func testTour() throws {
        let env = ProcessInfo.processInfo.environment
        guard let dir = env["TOUR_DIR"], let url = env["SMOOTHFLOW_MOCK_URL"] else { throw XCTSkip("TOUR_DIR not set") }
        let out = URL(fileURLWithPath: dir, isDirectory: true)
        try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        defer { XCUIDevice.shared.appearance = .light }
        for (look, appearance) in [("light", XCUIDevice.Appearance.light), ("dark", .dark)] {
            XCUIDevice.shared.appearance = appearance
            let app = XCUIApplication()
            app.launchEnvironment = ["SMOOTHFLOW_MOCK_URL": url, "SMOOTHFLOW_UI_TEST": "1"]
            func snap(_ name: String) throws {
                RunLoop.current.run(until: Date(timeIntervalSinceNow: 1.2))
                try XCUIScreen.main.screenshot().pngRepresentation.write(to: out.appendingPathComponent("\(name)-\(look).png"))
            }
            func el(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
            func tap(_ id: String) {
                let e = el(id)
                XCTAssertTrue(e.waitForExistence(timeout: 10), "\(look): no `\(id)`")
                for _ in 0 ..< 6 where e.exists && !e.isHittable { app.swipeUp(velocity: .slow) }
                if e.isHittable { e.tap() } else { XCTFail("\(look): can't reach `\(id)`") }
            }
            func back() { app.navigationBars.buttons.firstMatch.tap() }

            app.launch()
            XCTAssertTrue(el("sessions.row.fs-d3e842aa.needs_you").waitForExistence(timeout: 15))
            try snap("01-home")
            app.swipeUp()
            try snap("02-home-below")
            app.swipeDown()
            app.swipeDown()
            tap("home.start")
            try snap("03-new")
            app.buttons["Cancel"].firstMatch.tap()
            XCTAssertFalse(el("bigsmooth.dot").exists, "Big Smooth's dot shows only once he can answer")
            tap("home.project.th-login1")
            try snap("05-project-chat")
            for tab in ["team", "tasks", "docs"] where el("project.tab.\(tab)").exists {
                tap("project.tab.\(tab)")
                try snap("06-project-\(tab)")
            }
            back()
            tap("sessions.row.fs-d3e842aa.needs_you")
            try snap("07-session-chat")
            for tab in ["terminal", "diff", "pearl"] {
                tap("session.tab.\(tab)")
                try snap("08-session-\(tab)")
            }
            back()
            app.swipeDown()
            app.swipeDown()
            tap("sessions.connection")
            try snap("09-connect")
            app.terminate()

            app.launchEnvironment["SMOOTHFLOW_SHOW_SETUP"] = "1"
            app.launch()
            XCTAssertTrue(el("setup.skip").waitForExistence(timeout: 10))
            try snap("10-setup-notifications")
            tap("setup.skip")
            try snap("11-setup-connect")
            app.terminate()
        }
    }
}
