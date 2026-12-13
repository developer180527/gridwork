import XCTest

/// Base class for all UI tests. Launches the app with a fresh recents list, and
/// offers helpers for the parts of the UI tests keep reaching for.
///
/// Adding a test: put it in the file for its screen (HomeScreenTests, EditorTests, …),
/// or start a new `<Feature>Tests.swift` subclass of this class. Find elements by the
/// `accessibilityIdentifier`s set in the app ("home.*", "editor.*", "recent.<name>").
class GridworkUITestCase: XCTestCase {
    var app: XCUIApplication!

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments += ["-UITestReset"]
        app.launch()
    }

    override func tearDownWithError() throws {
        app = nil
    }

    // MARK: Home

    var newButton: XCUIElement { app.buttons["home.new"] }
    var openButton: XCUIElement { app.buttons["home.open"] }
    func recent(_ name: String) -> XCUIElement { app.descendants(matching: .any)["recent.\(name)"] }

    // MARK: Editor

    var grid: XCUIElement { app.descendants(matching: .any)["editor.grid"].firstMatch }
    var nameBox: XCUIElement { app.staticTexts["editor.nameBox"] }
    var formulaField: XCUIElement { app.textFields["editor.formulaField"] }
    var statusSummary: XCUIElement { app.staticTexts["editor.statusSummary"] }
    var homeButton: XCUIElement { app.buttons["editor.home"] }

    /// Taps a cell by its zero-based row and column, using the grid's fixed metrics.
    func tapCell(row: Int, col: Int) {
        let x = 48 + CGFloat(col) * 118 + 59
        let y = 30 + CGFloat(row) * 32 + 16
        grid.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: x, dy: y)).press()
    }

    func openSampleBudget() {
        let sample = app.buttons["home.template.budget"]
        XCTAssertTrue(sample.waitForExistence(timeout: 5))
        sample.press()
        XCTAssertTrue(grid.waitForExistence(timeout: 5), "Editor did not open")
    }

    func openBlankSheet() {
        XCTAssertTrue(newButton.waitForExistence(timeout: 5))
        newButton.press()
        XCTAssertTrue(grid.waitForExistence(timeout: 5), "Editor did not open")
    }

    // MARK: Palette and cells

    /// Runs a command palette entry by its exact name.
    func run(_ command: String, search: String? = nil, file: StaticString = #filePath, line: UInt = #line) {
        app.buttons["editor.paletteButton"].press()
        let field = app.textFields["palette.field"]
        XCTAssertTrue(field.waitForExistence(timeout: 5), file: file, line: line)
        field.enter(search ?? command)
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

    /// Waits until an element's label (or value) satisfies a condition.
    func waitFor(_ element: XCUIElement, timeout: TimeInterval = 5,
                 file: StaticString = #filePath, line: UInt = #line,
                 _ condition: @escaping (String) -> Bool) {
        let predicate = NSPredicate { obj, _ in
            guard let e = obj as? XCUIElement, e.exists else { return false }
            return condition(e.label) || condition((e.value as? String) ?? "")
        }
        let exp = XCTNSPredicateExpectation(predicate: predicate, object: element)
        let result = XCTWaiter().wait(for: [exp], timeout: timeout)
        let seen = element.exists ? "label “\(element.label)”, value “\((element.value as? String) ?? "")”" : "element missing"
        XCTAssertEqual(result, .completed, "Condition not met for \(element): \(seen)", file: file, line: line)
    }
}

extension XCUIElement {
    /// Tap on iPad/iPhone, click on the Mac. Under Mac Catalyst `tap()` is accepted but
    /// does nothing, so every test interaction goes through this.
    func press() {
        #if targetEnvironment(macCatalyst)
        click()
        #else
        tap()
        #endif
    }
}

extension XCUIElement {
    /// Types into a focused field. Under Mac Catalyst, `typeText` drops letters in a field
    /// that was focused by a click (digits and symbols arrive), so there each character
    /// goes as its own key press. Real typing is unaffected.
    func enter(_ text: String) {
        #if targetEnvironment(macCatalyst)
        for ch in text {
            if ch == "\n" {
                typeKey(XCUIKeyboardKey.return, modifierFlags: [])
            } else {
                typeKey(String(ch), modifierFlags: [])
            }
        }
        #else
        typeText(text)
        #endif
    }
}

extension XCUICoordinate {
    func press() {
        #if targetEnvironment(macCatalyst)
        click()
        #else
        tap()
        #endif
    }
}
