import XCTest

/// Formula suggestions narrow toward the function meant, and the Save button and command.
final class FormulaSuggestionTests: GridworkUITestCase {
    private var suggestions: XCUIElementQuery {
        app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'completion.'"))
    }

    private func expectTopSuggestion(_ name: String, file: StaticString = #filePath, line: UInt = #line) {
        let top = suggestions.firstMatch
        waitFor(top, file: file, line: line) { _ in top.identifier == "completion.\(name)" }
    }

    func testTheLikelyFunctionComesFirstAsLettersAreTyped() {
        openBlankSheet()
        tapCell(row: 0, col: 0)
        formulaField.press()
        formulaField.enter("=S")
        expectTopSuggestion("SUM")
        formulaField.enter("UMI")
        expectTopSuggestion("SUMIF")
        formulaField.enter("FS")
        expectTopSuggestion("SUMIFS")
        formulaField.typeKey(XCUIKeyboardKey.tab, modifierFlags: [])
        waitFor(formulaField) { $0 == "=SUMIFS(" }
    }

    func testLettersInOrderFindAFunction() {
        openBlankSheet()
        tapCell(row: 0, col: 0)
        formulaField.press()
        formulaField.enter("=VLK")
        expectTopSuggestion("VLOOKUP")
    }

    func testSaveButtonAndCommandSaveTheFile() {
        openBlankSheet()
        let status = app.staticTexts["editor.fileStatus"]
        type("42", intoRow: 0, col: 0)
        app.buttons["editor.save"].press()
        waitFor(status) { $0 == "Saved" }

        type("43", intoRow: 1, col: 0)
        run("Save")
        waitFor(status) { $0 == "Saved" }
    }
}
