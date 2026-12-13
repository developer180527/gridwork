import XCTest

final class HomeScreenTests: GridworkUITestCase {

    func testSidebarShowsNewAndOpen() {
        XCTAssertTrue(newButton.waitForExistence(timeout: 5))
        XCTAssertTrue(newButton.isHittable)
        XCTAssertTrue(openButton.exists)
        XCTAssertTrue(openButton.isHittable)
    }

    func testRecentsShowsSampleOnFirstLaunch() {
        XCTAssertTrue(recent("Q1 Budget").waitForExistence(timeout: 5))
    }

    func testOpenButtonPresentsFilePicker() {
        XCTAssertTrue(openButton.waitForExistence(timeout: 5))
        openButton.press()
        // The system document picker shows a Cancel button; the home screen has none.
        let cancel = app.buttons["Cancel"]
        XCTAssertTrue(cancel.waitForExistence(timeout: 10), "File picker did not appear")
        cancel.press()
        XCTAssertTrue(openButton.waitForExistence(timeout: 5))
        XCTAssertTrue(openButton.isHittable, "Home screen did not return after cancelling the picker")
    }

    func testNewSpreadsheetOpensBlankEditorAndReturnsHome() {
        openBlankSheet()
        XCTAssertEqual(app.staticTexts["editor.title"].label, "Untitled")
        waitFor(nameBox) { $0 == "A1" }
        homeButton.press()
        XCTAssertTrue(newButton.waitForExistence(timeout: 5))
    }

    func testTappingRecentOpensIt() {
        let card = recent("Q1 Budget")
        XCTAssertTrue(card.waitForExistence(timeout: 5))
        card.press()
        XCTAssertTrue(grid.waitForExistence(timeout: 5))
        XCTAssertEqual(app.staticTexts["editor.title"].label, "Q1 Budget")
    }

    func testSearchFiltersRecents() {
        XCTAssertTrue(recent("Q1 Budget").waitForExistence(timeout: 5))
        let search = app.textFields["home.search"]
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        search.press()
        search.enter("zzzz")
        waitFor(search) { $0 == "zzzz" }
        XCTAssertTrue(recent("Q1 Budget").waitForNonExistence(timeout: 5))
        app.buttons["home.search.clear"].press()
        XCTAssertTrue(recent("Q1 Budget").waitForExistence(timeout: 5))
    }
}
