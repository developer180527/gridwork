import XCTest

/// Features that come from IronCalc's UserModel: history, clipboard, rows, sheets,
/// formatting, freeze panes, conditional formatting and formula completion.
final class WorkbookFeatureTests: GridworkUITestCase {

    // MARK: Helpers

    /// Runs a command palette entry by its exact name.
    func run(_ command: String, file: StaticString = #filePath, line: UInt = #line) {
        app.buttons["editor.paletteButton"].press()
        let field = app.textFields["palette.field"]
        XCTAssertTrue(field.waitForExistence(timeout: 5), file: file, line: line)
        field.enter(command)
        let entry = app.buttons["palette.\(command)"]
        XCTAssertTrue(entry.waitForExistence(timeout: 5), "No palette command “\(command)”", file: file, line: line)
        entry.press()
        XCTAssertTrue(waitUntilGone(field), "Palette did not close", file: file, line: line)
    }

    func waitUntilGone(_ element: XCUIElement) -> Bool {
        let exp = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: element)
        return XCTWaiter().wait(for: [exp], timeout: 5) == .completed
    }

    func type(_ text: String, intoRow row: Int, col: Int) {
        tapCell(row: row, col: col)
        formulaField.press()
        formulaField.enter(text + "\n")
    }

    func expectCell(row: Int, col: Int, _ input: String, file: StaticString = #filePath, line: UInt = #line) {
        tapCell(row: row, col: col)
        waitFor(formulaField, file: file, line: line) { $0 == input || (input.isEmpty && $0.hasPrefix("Type a value")) }
    }

    var sheetTabs: XCUIElementQuery {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'sheet.tab.'"))
    }

    // MARK: Tests

    func testUndoAndRedoButtons() {
        openBlankSheet()
        let undo = app.buttons["editor.undo"], redo = app.buttons["editor.redo"]
        XCTAssertTrue(undo.waitForExistence(timeout: 5))
        XCTAssertFalse(undo.isEnabled, "A new workbook has nothing to undo")
        type("42", intoRow: 0, col: 0)
        expectCell(row: 0, col: 0, "42")
        undo.press()
        expectCell(row: 0, col: 0, "")
        XCTAssertTrue(redo.isEnabled)
        redo.press()
        expectCell(row: 0, col: 0, "42")
    }

    func testCopyAndPaste() {
        openSampleBudget()
        tapCell(row: 6, col: 1)                 // B7, 640
        run("Copy")
        tapCell(row: 14, col: 1)                // B15
        run("Paste")
        expectCell(row: 14, col: 1, "640")
    }

    func testInsertRowShiftsCellsAndFormulas() {
        openSampleBudget()
        tapCell(row: 6, col: 1)                 // B7, 640
        run("Insert row above")
        expectCell(row: 7, col: 1, "640")       // now B8
        expectCell(row: 6, col: 1, "")
        expectCell(row: 10, col: 1, "=SUM(B2:B9)") // the total moved down and grew
    }

    func testAddSheetAndSwitchBack() {
        openSampleBudget()
        XCTAssertTrue(app.descendants(matching: .any)["sheet.tab.Budget"].waitForExistence(timeout: 5))
        XCTAssertEqual(sheetTabs.count, 1)
        app.buttons["sheet.add"].press()
        let added = NSPredicate(format: "count == 2")
        XCTAssertEqual(XCTWaiter().wait(for: [XCTNSPredicateExpectation(predicate: added, object: sheetTabs)], timeout: 5), .completed)
        type("hello", intoRow: 0, col: 0)
        expectCell(row: 0, col: 0, "hello")
        app.descendants(matching: .any)["sheet.tab.Budget"].press()
        expectCell(row: 0, col: 0, "Category")
    }

    func testBoldFromInspectorIsUndoable() {
        openSampleBudget()
        tapCell(row: 3, col: 1)                 // B4, not bold
        let bold = app.buttons["inspector.bold"]
        XCTAssertTrue(bold.waitForExistence(timeout: 5))
        waitFor(bold) { $0 == "off" }
        bold.press()
        waitFor(bold) { $0 == "on" }
        app.buttons["editor.undo"].press()
        waitFor(bold) { $0 == "off" }
    }

    func testFreezePanesFromPalette() {
        openSampleBudget()
        app.buttons["Sheet"].firstMatch.press()
        let state = app.staticTexts["inspector.freezeState"]
        waitFor(state) { $0.contains("1 row") && $0.contains("1 column") }
        run("Unfreeze panes")
        waitFor(state) { $0 == "Nothing frozen" }
        tapCell(row: 2, col: 2)
        run("Freeze panes at selection")
        waitFor(state) { $0.contains("2 rows") && $0.contains("2 columns") }
    }

    func testConditionalFormattingRuleIsAdded() {
        openSampleBudget()
        app.buttons["Sheet"].firstMatch.press()
        let rules = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Delete rule'"))
        XCTAssertTrue(rules.firstMatch.waitForExistence(timeout: 5), "The sample has a negatives rule")
        let before = rules.count
        tapCell(row: 3, col: 1)
        run("Highlight: duplicate values")
        let more = NSPredicate(format: "count == \(before + 1)")
        XCTAssertEqual(XCTWaiter().wait(for: [XCTNSPredicateExpectation(predicate: more, object: rules)], timeout: 5), .completed)
    }

    func testFormulaCompletionOffersIronCalcFunctions() {
        openBlankSheet()
        tapCell(row: 0, col: 0)
        formulaField.press()
        formulaField.enter("=XLOO")
        let suggestion = app.buttons["completion.XLOOKUP"]
        XCTAssertTrue(suggestion.waitForExistence(timeout: 5), "XLOOKUP should be suggested")
        suggestion.press()
        waitFor(formulaField) { $0 == "=XLOOKUP(" }
    }
}
