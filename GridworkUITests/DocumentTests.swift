import XCTest

/// Saving: new spreadsheets are real files that autosave and reopen; the sample asks
/// before throwing edits away. Runs in its own Documents folder (see DocumentLocations).
final class DocumentTests: GridworkUITestCase {

    var title: XCUIElement { app.staticTexts["editor.title"] }
    var fileStatus: XCUIElement { app.staticTexts["editor.fileStatus"] }

    func typeIntoA1(_ text: String) {
        tapCell(row: 0, col: 0)
        formulaField.press()
        formulaField.enter(text + "\n")
        waitFor(nameBox) { $0 == "A2" }
    }

    func testNewSpreadsheetIsSavedAndReopens() {
        openBlankSheet()
        waitFor(title) { $0 == "Untitled" }
        waitFor(fileStatus) { $0 == "Saved" }
        typeIntoA1("42")
        waitFor(fileStatus) { $0 == "Edited" || $0 == "Saved" }

        // Closing saves.
        homeButton.press()
        let recent = recent("Untitled")
        XCTAssertTrue(recent.waitForExistence(timeout: 10), "The new file should be in recents")
        recent.press()
        XCTAssertTrue(grid.waitForExistence(timeout: 10))
        waitFor(title) { $0 == "Untitled" }
        tapCell(row: 0, col: 0)
        waitFor(formulaField) { $0 == "42" }
    }

    func testEachNewSpreadsheetGetsItsOwnFile() {
        openBlankSheet()
        waitFor(title) { $0 == "Untitled" }
        homeButton.press()
        openBlankSheet()
        waitFor(title) { $0 == "Untitled 2" }
    }

    func testSampleAsksBeforeDiscardingChanges() {
        openSampleBudget()
        XCTAssertTrue(app.descendants(matching: .any)["editor.banner"].waitForExistence(timeout: 5),
                      "The sample says it isn't saved")
        waitFor(fileStatus) { $0 == "Sample" }
        typeIntoA1("Changed")
        waitFor(fileStatus) { $0 == "Sample · changes not saved" }

        homeButton.press()
        let discard = app.buttons["Discard Changes"]
        XCTAssertTrue(discard.waitForExistence(timeout: 5), "Closing should ask first")
        discard.press()
        XCTAssertTrue(newButton.waitForExistence(timeout: 5), "Back on the home screen")
    }
}
