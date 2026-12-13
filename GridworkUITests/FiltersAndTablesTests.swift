import XCTest

/// Filters and tables (engine/src/tables.rs), on the sample budget: Category, Jan, Feb,
/// Mar, … in A1:G8, a header row and seven categories.
final class FiltersAndTablesTests: GridworkUITestCase {

    var filterStatus: XCUIElement { app.descendants(matching: .any)["editor.filterStatus"].firstMatch }

    /// Taps the filter button in a header cell (zero-based column), using the grid's metrics.
    func tapFilterButton(row: Int = 0, col: Int) {
        let x = 48 + CGFloat(col + 1) * 118 - 14
        let y = 30 + CGFloat(row) * 32 + 16
        grid.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y)).press()
    }

    func element(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }

    func testFilterByValuesHidesRowsAndUndoesInOneStep() {
        openSampleBudget()
        tapCell(row: 2, col: 1)
        run("Filter")
        tapFilterButton(col: 0)
        XCTAssertTrue(element("filter.menu").waitForExistence(timeout: 5), "The filter menu should open")
        element("filter.selectAll").press()
        element("filter.value.Rent").press()
        element("filter.value.Travel").press()
        element("filter.apply").press()
        waitFor(filterStatus) { $0 == "2 of 7 rows" }
        expectCell(row: 2, col: 0, "Travel")         // rows 3–5 are hidden, so the third row on screen is row 6

        app.buttons["editor.undo"].press()
        XCTAssertTrue(waitUntilGone(filterStatus), "One undo shows every row again")
        expectCell(row: 2, col: 0, "Salaries")
    }

    func testFilterByCondition() {
        openSampleBudget()
        tapCell(row: 1, col: 1)
        run("Filter")
        tapFilterButton(col: 1)                       // Jan
        XCTAssertTrue(element("filter.menu").waitForExistence(timeout: 5))
        app.buttons["Condition"].firstMatch.press()
        let value = element("filter.condition.first")
        value.press()
        value.enter("5000")
        element("filter.apply").press()
        waitFor(filterStatus) { $0 == "2 of 7 rows" }   // Salaries and Marketing are over 5,000 in January
    }

    func testFormatAsTableThenTotalsAndConvert() {
        openSampleBudget()
        tapCell(row: 2, col: 1)
        run("Format as table…", search: "format as table")
        let create = element("table.create")
        XCTAssertTrue(create.waitForExistence(timeout: 5), "The Format as Table dialog should open")
        create.press()

        let name = app.textFields["table.name"]
        XCTAssertTrue(name.waitForExistence(timeout: 5), "The inspector shows the table")
        waitFor(name) { $0 == "Table1" }

        // The header row has filter buttons straight away.
        tapFilterButton(col: 0)
        XCTAssertTrue(element("filter.menu").waitForExistence(timeout: 5))
        element("filter.sortDescending").press()
        expectCell(row: 1, col: 0, "Utilities")

        // A total row goes under the data (row 9 is empty in the sample).
        tapCell(row: 2, col: 1)
        let totals = element("table.totals")
        XCTAssertTrue(totals.waitForExistence(timeout: 5))
        totals.press()
        expectCell(row: 8, col: 0, "Total")

        tapCell(row: 2, col: 1)
        element("table.convert").press()
        XCTAssertTrue(waitUntilGone(name), "A converted table is plain cells")
    }
}
