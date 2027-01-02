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

    private func element(_ id: String) -> XCUIElement { app.buttons[id].firstMatch }

    private func says(_ text: String) -> Bool {
        app.staticTexts.matching(NSPredicate(format: "value CONTAINS %@ OR label CONTAINS %@", text, text)).firstMatch.exists
    }

    private var headers: [String] {
        app.staticTexts.matching(identifier: "pane.header").allElementsBoundByIndex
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
        // The tab of the test before this one is remembered.
        element("panel.tab.Chat").click()
        XCTAssertTrue(waitUntil { self.says("Where should the keys be cached?") }, "bob's question beside it; tree: \(dump())")
        element("talk.option.0").click()
        XCTAssertTrue(waitUntil { self.says("Done.") }, "it goes on once answered; tree: \(dump())")

        element("board.project.th-login1").click()
        XCTAssertTrue(waitUntil { self.shows(["ada", "bob", "eve"]) }, "back to everybody: \(headers)")

        // Closing a pane hangs up on nobody, and asks nothing.
        app.typeKey("w", modifierFlags: .command)
        XCTAssertTrue(waitUntil { self.headers.count == 2 }, "\(headers)")
        element("board.project.th-login1").click()
        XCTAssertTrue(waitUntil { self.headers.count == 3 }, "opening the project brings it back: \(headers)")
    }

    func testThePearlsOpenAndDoneGoesBack() {
        element("board.pearls").click()
        let search = app.textFields.matching(NSPredicate(format: "placeholderValue BEGINSWITH 'Find a pearl'")).firstMatch
        XCTAssertTrue(search.waitForExistence(timeout: 10), dump())
        // A pearl nobody is on has a card of its own.
        search.click()
        search.typeText("Quieter\r")
        let open = app.buttons.matching(NSPredicate(format: "label == 'Open Quieter alerts'")).firstMatch
        XCTAssertTrue(open.waitForExistence(timeout: 10), dump())
        open.click()
        XCTAssertTrue(element("pearl.done").waitForExistence(timeout: 10), dump())
        element("pearl.done").click()
        app.buttons["Done"].firstMatch.click()
        XCTAssertTrue(app.staticTexts["home.title"].waitForExistence(timeout: 10), dump())
    }

    func testAProjectIsRenamedWhereItIsListed() {
        element("board.project.th-login1").rightClick()
        app.menuItems["Rename…"].click()
        // A system alert drops the identifiers of what is in it.
        let field = app.sheets.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 10), dump())
        field.click()
        app.typeKey("a", modifierFlags: .command)
        field.typeText("Quick login")
        app.sheets.buttons["Rename"].firstMatch.click()
        XCTAssertTrue(waitUntil { self.app.staticTexts["Quick login"].exists || self.element("board.project.th-login1").label.contains("Quick login") }, dump())
    }

    func testAProjectLeadsToItsFoldersPage() {
        element("board.project.th-login1").click()
        element("panel.folder").click()
        XCTAssertTrue(waitUntil { self.app.staticTexts["folder.title"].exists && self.app.staticTexts["Where things stand"].exists }, dump())
        element("folder.file.protocol.md").click()
        XCTAssertTrue(waitUntil { self.app.staticTexts.containing(NSPredicate(format: "value CONTAINS 'protocol' OR label CONTAINS 'protocol'")).count > 1 }, dump())
        element("folder.start").click()
        XCTAssertTrue(waitUntil { self.app.staticTexts["start.title"].exists }, dump())
    }

    func testSomethingNewStartsFromOneSentence() {
        element("board.start").click()
        XCTAssertTrue(waitUntil { self.app.staticTexts["start.title"].exists }, dump())
        let go = app.buttons["start.go"].firstMatch
        XCTAssertFalse(go.isEnabled, dump())
        let said = app.textViews["start.said"].firstMatch
        said.click()
        said.typeText("Build a recipe scaler")
        XCTAssertTrue(waitUntil { go.isEnabled }, dump())
        app.typeKey(XCUIKeyboardKey.return, modifierFlags: .command)
        XCTAssertTrue(waitUntil { !self.app.staticTexts["start.title"].exists && self.element("board.project.th-login1").label.contains("Build a recipe scaler") }, dump())
    }

    func testAMessageGoesToTheLeader() {
        element("board.project.th-login1").click()
        // The panel opens on the tab that was looked at last.
        element("panel.tab.Messages").click()
        let box = app.textFields["composer.text"].firstMatch
        XCTAssertTrue(box.waitForExistence(timeout: 10), dump())
        box.click()
        box.typeText("Start with the cache")
        // Something else on screen in between: what was typed is still there.
        element("board.home").click()
        element("board.project.th-login1").click()
        XCTAssertTrue(waitUntil { box.value as? String == "Start with the cache" }, dump())
        box.click()
        app.typeKey(XCUIKeyboardKey.return, modifierFlags: [])
        XCTAssertTrue(waitUntil { self.says("to ada") && box.value as? String != "Start with the cache" }, dump())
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
        XCTAssertTrue(waitUntil { self.app.staticTexts["home.title"].exists }, dump())
        element("board.agent.ivy").click()
        XCTAssertTrue(waitUntil { self.label("pane.header").contains("ivy") }, dump())
        XCTAssertFalse(app.staticTexts["pane.note"].exists, "ivy runs in another window, and is watched from here; tree: \(dump())")
        clickSession("fs-1b8e05bb")
        XCTAssertTrue(waitUntil { self.label("pane.header").contains("th-1b8e05") }, "the session is back: \(headers)")
        XCTAssertTrue(app.textFields["steer.field"].exists)
    }
}
