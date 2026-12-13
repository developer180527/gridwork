import XCTest

/// Data validation (engine/src/validation.rs), on empty cells under the sample budget.
final class DataValidationTests: GridworkUITestCase {

    func element(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }

    /// Chooses an option of a menu-style picker in the rule editor.
    func choose(_ option: String, in picker: String) {
        element(picker).press()
        #if targetEnvironment(macCatalyst)
        let item = app.menuItems[option].firstMatch
        #else
        let item = app.buttons[option].firstMatch
        #endif
        XCTAssertTrue(item.waitForExistence(timeout: 5), "No option \(option)")
        item.press()
    }

    func fill(_ id: String, _ text: String) {
        let field = element(id)
        XCTAssertTrue(field.waitForExistence(timeout: 5), "No field \(id)")
        field.press()
        field.enter(text)
    }

    /// Taps a list's dropdown button, just right of a cell.
    func tapListButton(row: Int, col: Int) {
        let x = 48 + CGFloat(col + 1) * 118 + 12
        let y = 30 + CGFloat(row) * 32 + 16
        grid.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y)).press()
    }

    func testListDropdownMessageAndStopAlert() {
        openSampleBudget()
        tapCell(row: 13, col: 1)                      // B14, below the data
        run("Data validation…", search: "data validation")
        fill("validation.value1", "Yes, No")
        fill("validation.promptTitle", "Approved?")
        element("validation.apply").press()

        tapCell(row: 13, col: 1)
        XCTAssertTrue(element("validation.promptNote").waitForExistence(timeout: 5), "The input message shows")
        tapListButton(row: 13, col: 1)
        let yes = element("validation.item.Yes")
        XCTAssertTrue(yes.waitForExistence(timeout: 5), "The list opens")
        yes.press()
        expectCell(row: 13, col: 1, "Yes")

        // Anything else is refused.
        formulaField.press()
        formulaField.enter("Maybe\n")
        let cancel = app.buttons["Cancel"].firstMatch
        XCTAssertTrue(app.buttons["Retry"].firstMatch.waitForExistence(timeout: 5), "A stop alert offers Retry")
        cancel.press()
        expectCell(row: 13, col: 1, "Yes")
    }

    func testWarningLetsTheValueStay() {
        openSampleBudget()
        tapCell(row: 13, col: 2)                      // C14
        run("Data validation…", search: "data validation")
        choose("Whole number", in: "validation.kind")
        fill("validation.value1", "1")
        fill("validation.value2", "10")
        // The alert section is further down the form.
        let warning = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Warning' AND elementType != %d", XCUIElement.ElementType.staticText.rawValue)).firstMatch
        for _ in 0..<5 where !(warning.exists && warning.isHittable) {
            #if targetEnvironment(macCatalyst)
            element("validation.prompt").scroll(byDeltaX: 0, deltaY: -200)
            #else
            element("validation.prompt").swipeUp()
            #endif
        }
        warning.press()
        element("validation.apply").press()

        let summary = element("inspector.validationSummary")
        XCTAssertTrue(summary.waitForExistence(timeout: 5))
        waitFor(summary) { $0.contains("Whole number between 1 and 10") }

        formulaField.press()
        formulaField.enter("50\n")
        let keep = app.buttons["Keep It"].firstMatch
        XCTAssertTrue(keep.waitForExistence(timeout: 5), "A warning asks before keeping the value")
        keep.press()
        expectCell(row: 13, col: 2, "50")
    }
}
