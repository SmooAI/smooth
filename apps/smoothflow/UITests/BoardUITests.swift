import XCTest

/// SMOODEV-4303: a project's whole team, one agent of it, and back, against the
/// mock's project of three.
final class BoardUITests: FlowUITestCase {
    override func setUpWithError() throws {
        try super.setUpWithError()
        try startMock()
        try launchApp()
        XCTAssertTrue(element("board.project.th-login1").waitForExistence(timeout: 15), "the project is in the sidebar; tree: \(dump())")
    }

    private func element(_ id: String) -> XCUIElement { app.windows["SmoothFlow"].descendants(matching: .any).matching(identifier: id).firstMatch }

    /// The mock's page says where it is. A web view has no identifier of its own.
    private func isPage(_ place: String) -> Bool {
        app.windows["SmoothFlow"].staticTexts.allElementsBoundByIndex.contains { (($0.value as? String) ?? "").contains(place) || $0.label.contains(place) }
    }

    private var headers: [String] {
        app.windows["SmoothFlow"].descendants(matching: .any).matching(identifier: "pane.header").allElementsBoundByIndex
            .map { ($0.value as? String).flatMap { $0.isEmpty ? nil : $0 } ?? $0.label }
    }

    private func shows(_ names: [String]) -> Bool {
        let h = headers
        return h.count == names.count && zip(h, names).allSatisfy { $0.hasPrefix($1) }
    }

    func testTheWholeTeamThenOneThenTheTeamAgain() {
        element("board.project.th-login1").click()
        XCTAssertTrue(waitUntil { self.shows(["ada", "bob", "eve"]) }, "everybody on it: \(headers)")
        XCTAssertFalse(app.textFields["steer.field"].exists, "the steer bar is for sessions")

        element("board.agent.bob").click()
        XCTAssertTrue(waitUntil { self.shows(["bob"]) }, "bob alone: \(headers)")
        XCTAssertTrue(waitUntil { self.isPage("in=beside #agent=bob") }, "bob's page beside it; tree: \(dump())")

        element("board.project.th-login1").click()
        XCTAssertTrue(waitUntil { self.shows(["ada", "bob", "eve"]) }, "back to everybody: \(headers)")

        // Closing a pane hangs up on nobody, and asks nothing.
        app.typeKey("w", modifierFlags: .command)
        XCTAssertTrue(waitUntil { self.headers.count == 2 }, "\(headers)")
        element("board.project.th-login1").click()
        XCTAssertTrue(waitUntil { self.headers.count == 3 }, "opening the project brings it back: \(headers)")
    }

    func testZoomIsOneAgentOrTheTeam() {
        element("board.project.th-login1").click()
        XCTAssertTrue(waitUntil { self.headers.count == 3 }, "\(headers)")
        app.typeKey(XCUIKeyboardKey.return, modifierFlags: [.command, .shift])
        XCTAssertTrue(waitUntil { self.shows(["ada"]) }, "\(headers)")
        element("pane.only").click()
        XCTAssertTrue(waitUntil { self.headers.count == 3 }, "\(headers)")
    }

    func testTheOverviewAndASessionTakeTurns() {
        app.typeKey("0", modifierFlags: .command)
        XCTAssertTrue(waitUntil { self.isPage("in=page") }, dump())
        element("board.agent.ivy").click()
        XCTAssertTrue(waitUntil { self.element("pane.note").exists }, "ivy has no terminal here; tree: \(dump())")
        app.staticTexts["sidebar.title.fs-1b8e05bb"].click()
        XCTAssertTrue(waitUntil { self.label("pane.header").contains("th-1b8e05") }, "the session is back: \(headers)")
        XCTAssertTrue(app.textFields["steer.field"].exists)
    }
}
