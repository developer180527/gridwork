import XCTest

final class EditorTests: GridworkUITestCase {

    func testSampleOpensWithActiveFormula() {
        openSampleBudget()
        waitFor(nameBox) { $0 == "E4" }
        waitFor(formulaField) { $0 == "=SUM(B4:D4)" }
    }

    func testTappingCellSelectsIt() {
        openSampleBudget()
        tapCell(row: 6, col: 1)
        waitFor(nameBox) { $0 == "B7" }
        waitFor(formulaField) { $0 == "640" }
    }

    func testEnteringFormulaComputes() {
        openBlankSheet()
        tapCell(row: 0, col: 0)
        formulaField.press()
        formulaField.enter("=2+3\n")
        waitFor(nameBox) { $0 == "A2" }
        tapCell(row: 0, col: 0)
        waitFor(statusSummary) { $0.contains("Sum 5") }
    }

    /// Uses functions the old stand-in engine never had, so this proves IronCalc is evaluating.
    func testIronCalcEvaluatesFunctions() {
        openBlankSheet()
        tapCell(row: 0, col: 0)
        formulaField.press()
        formulaField.enter("=ROUND(PI(),2)*100\n")
        waitFor(nameBox) { $0 == "A2" }
        tapCell(row: 0, col: 0)
        waitFor(formulaField) { $0 == "=ROUND(PI(),2)*100" }
        waitFor(statusSummary) { $0.contains("Sum 314") }
    }

    func testCommandPaletteFilters() {
        openSampleBudget()
        app.buttons["editor.paletteButton"].press()
        let field = app.textFields.matching(NSPredicate(format: "placeholderValue CONTAINS 'currency'")).firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.enter("bold")
        XCTAssertTrue(app.buttons.containing(NSPredicate(format: "label CONTAINS 'Bold'")).firstMatch.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons.containing(NSPredicate(format: "label CONTAINS 'Create pivot table'")).firstMatch.exists)
    }
}
