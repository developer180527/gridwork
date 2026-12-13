import XCTest

/// Find and Replace (engine/src/find.rs), on the sample budget.
final class FindReplaceTests: GridworkUITestCase {

    func element(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }

    func testFindStepsThroughMatchesAndReplaces() {
        openSampleBudget()
        run("Find and replace", search: "find and")
        let query = element("find.query")
        XCTAssertTrue(query.waitForExistence(timeout: 5), "The Find bar opens")
        query.press()
        query.enter("4200")
        let status = element("find.status")
        waitFor(status) { $0 == "3 found" }

        // Return goes to the first match, then the next.
        query.enter("\n")
        waitFor(nameBox) { $0 == "B2" }
        waitFor(status) { $0 == "1 of 3" }
        element("find.next").press()
        waitFor(nameBox) { $0 == "C2" }

        // Replace changes this one and moves on; All changes the rest.
        let replacement = element("find.replacement")
        replacement.press()
        replacement.enter("4300")
        element("find.replace").press()
        waitFor(nameBox) { $0 == "D2" }
        waitFor(status) { $0 == "2 of 2" }
        element("find.replaceAll").press()
        waitFor(status) { $0 == "No matches" }

        element("find.done").press()
        XCTAssertTrue(waitUntilGone(query), "Done closes the bar")
        expectCell(row: 1, col: 1, "4300")
        expectCell(row: 1, col: 2, "4300")
        expectCell(row: 1, col: 3, "4300")
        expectCell(row: 1, col: 4, "=SUM(B2:D2)")
    }

    func testFormulasAndMatchCase() {
        openSampleBudget()
        run("Find", search: "find")
        let query = element("find.query")
        XCTAssertTrue(query.waitForExistence(timeout: 5))
        query.press()
        query.enter("sum(")
        let status = element("find.status")
        // Values never show "SUM(".
        waitFor(status) { $0 == "No matches" }
        element("find.options").press()
        #if targetEnvironment(macCatalyst)
        app.menuItems["Look In"].firstMatch.hover()
        let formulas = app.menuItems["Formulas"].firstMatch
        #else
        app.buttons["Look In"].firstMatch.press()
        let formulas = app.buttons["Formulas"].firstMatch
        #endif
        XCTAssertTrue(formulas.waitForExistence(timeout: 5))
        formulas.press()
        // E2:E8, row 10's six totals.
        waitFor(status) { $0 == "13 found" || $0.hasSuffix(" of 13") }
    }
}
