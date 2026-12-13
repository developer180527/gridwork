import XCTest

final class LegacyFileTests: GridworkUITestCase {
    /// Opens an Excel 97–2003 workbook: its cells and formulas come across, it can be
    /// edited, and the banner offers to save it as .xlsx.
    func testOpensAnXlsWorkbook() throws {
        let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../engine/tests/corpus/features.xls").standardized
        app.terminate()
        app.launchEnvironment["UITestOpenName"] = "Inventory.xls"
        app.launchEnvironment["UITestOpenData"] = try Data(contentsOf: file).base64EncodedString()
        app.launch()

        let banner = app.descendants(matching: .any)["editor.banner"]
        XCTAssertTrue(banner.waitForExistence(timeout: 10), "The workbook should open with a banner")
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'Excel 97–2003'")).firstMatch.exists)
        XCTAssertEqual(app.buttons["banner.action"].label, "Save as .xlsx…")

        // (Column A is wider and row 15 taller in this file, so the checks stay above and left of them.)
        expectCell(row: 0, col: 0, "Item")
        expectCell(row: 2, col: 0, "Paper")
        expectCell(row: 13, col: 0, "0.125")

        // Edits work; the file itself is left alone.
        type("=A3&\"!\"", intoRow: 10, col: 0)
        expectCell(row: 10, col: 0, "=A3&\"!\"")
        XCTAssertTrue(app.staticTexts["Changes not saved"].waitForExistence(timeout: 5))
    }
}
