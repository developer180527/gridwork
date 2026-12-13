import XCTest

final class PivotTableTests: GridworkUITestCase {
    /// Builds a report from the sample budget on a new sheet, changes it, undoes, filters and deletes it.
    func testBuildChangeFilterAndDeletePivotTable() {
        openSampleBudget()
        tapCell(row: 3, col: 0)                       // A4, inside the data
        run("Create pivot table")
        let category = app.buttons["pivot.field.Category"]
        XCTAssertTrue(category.waitForExistence(timeout: 5), "The pivot inspector should open")

        // Ticking a text field puts it in Rows; a number field goes to Values.
        category.press()
        app.buttons["pivot.field.Jan"].press()
        expectCell(row: 2, col: 0, "Category")
        expectCell(row: 2, col: 1, "Sum of Jan")
        expectCell(row: 3, col: 0, "Equipment")       // sorted
        expectCell(row: 3, col: 1, "3200")
        expectCell(row: 10, col: 0, "Grand Total")
        expectCell(row: 10, col: 1, "56130")

        // Summarize by average, then undo it.
        // A menu button on iPad, a pop-up button on the Mac.
        let value = app.descendants(matching: .any)["pivot.value.0"]
        XCTAssertTrue(value.waitForExistence(timeout: 5))
        value.press()
        // A menu item on the Mac, a button on iPad.
        let item = app.menuItems["Average"]
        let average = item.waitForExistence(timeout: 2) ? item : app.buttons["Average"].firstMatch
        XCTAssertTrue(average.waitForExistence(timeout: 5))
        average.press()
        expectCell(row: 2, col: 1, "Average of Jan")
        app.buttons["editor.undo"].press()
        expectCell(row: 2, col: 1, "Sum of Jan")

        // Leave out Rent.
        app.buttons["pivot.items.Category"].press()
        let rent = app.buttons["pivot.item.Rent"]
        XCTAssertTrue(rent.waitForExistence(timeout: 5))
        rent.press()
        app.buttons["pivot.items.done"].press()
        expectCell(row: 5, col: 0, "Salaries")
        expectCell(row: 9, col: 1, "51930")

        // Deleting takes the report away.
        app.buttons["pivot.delete"].press()
        expectCell(row: 2, col: 0, "")
    }
}
