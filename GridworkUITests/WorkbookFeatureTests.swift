import XCTest

/// Features that come from IronCalc's UserModel: history, clipboard, rows, sheets,
/// formatting, freeze panes, conditional formatting and formula completion.
final class WorkbookFeatureTests: GridworkUITestCase {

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

    // MARK: Sorting

    func testSortDescendingKeepsHeaderAndUndoes() {
        openSampleBudget()
        tapCell(row: 4, col: 4)                 // E5, in Q1 total
        run("Sort descending")
        expectCell(row: 0, col: 0, "Category")  // the header stays
        expectCell(row: 1, col: 0, "Salaries")  // largest Q1 total first
        expectCell(row: 1, col: 4, "=SUM(B2:D2)") // the formula moved with its row
        expectCell(row: 7, col: 0, "Utilities")
        app.buttons["editor.undo"].press()
        expectCell(row: 1, col: 0, "Rent")
    }

    func testCustomSortDialog() {
        openSampleBudget()
        tapCell(row: 2, col: 0)                 // A3
        run("Custom sort…", search: "custom sort")
        let confirm = app.buttons["sort.confirm"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 5))
        confirm.press()
        XCTAssertTrue(waitUntilGone(confirm))
        expectCell(row: 1, col: 0, "Equipment") // A→Z by Category
        expectCell(row: 7, col: 0, "Utilities")
    }

    // MARK: Charts

    func testInsertChangeAndDeleteChart() {
        openSampleBudget()
        tapCell(row: 3, col: 0)                 // A4, inside the table
        run("Insert column chart")
        let summary = app.staticTexts["chart.summary"]
        XCTAssertTrue(summary.waitForExistence(timeout: 5), "The chart inspector should open")
        waitFor(summary) { $0 == "6 series · 7 categories" }
        let range = app.textFields["chart.range"]
        waitFor(range) { $0 == "A1:G8" }

        app.buttons["chart.kind.pie"].press()
        XCTAssertTrue(app.buttons["chart.kind.pie"].isSelected)

        // The chart follows its cells.
        tapCell(row: 10, col: 0)                // A11: column A stays put and is clear of the chart
        XCTAssertTrue(waitUntilGone(summary))
        app.buttons["Sheet"].firstMatch.press()
        let delete = app.buttons["Delete chart of A1:G8"]
        XCTAssertTrue(delete.waitForExistence(timeout: 5))
        delete.press()
        XCTAssertTrue(waitUntilGone(delete))
    }

    func testChartEditsAreUndoable() {
        openSampleBudget()
        tapCell(row: 3, col: 0)
        run("Insert bar chart")
        let summary = app.staticTexts["chart.summary"]
        XCTAssertTrue(summary.waitForExistence(timeout: 5))

        // Stacked, with a title typed in once.
        let stacked = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Stacked' AND elementType != %d", XCUIElement.ElementType.staticText.rawValue)).firstMatch
        XCTAssertTrue(stacked.waitForExistence(timeout: 5))
        stacked.press()
        let title = app.textFields["chart.title"]
        title.press()
        title.enter("Spend by month\n")
        app.buttons["Sheet"].firstMatch.press()
        let row = app.buttons.matching(NSPredicate(format: "label CONTAINS 'Spend by month'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 5), "The chart list shows the new title")

        // Undo takes back the title, then the arrangement, then the chart.
        let undo = app.buttons["editor.undo"]
        undo.press()
        XCTAssertTrue(waitUntilGone(row), "Undo removes the title")
        undo.press()
        undo.press()
        XCTAssertTrue(waitUntilGone(app.buttons["Delete chart of A1:G8"]), "Undo removes the chart")
        app.buttons["editor.redo"].press()
        XCTAssertTrue(app.buttons["Delete chart of A1:G8"].waitForExistence(timeout: 5), "Redo brings it back")
    }
}
