import Foundation
import CoreGraphics

// MARK: - Filters and tables (engine/src/tables.rs)

/// The filter menu of one column, shown over its button.
struct FilterMenuRequest: Identifiable, Equatable {
    /// Zero-based header cell.
    let cell: CellAddress
    /// The button's frame in the grid.
    let anchor: CGRect
    var id: String { "\(cell.row):\(cell.col)" }
}

/// What the Format as Table dialog edits.
struct TableRequest: Equatable, Identifiable {
    var range: CellRange
    var header: Bool
    var style: String
    var id: String { range.name }
}

/// Excel's built-in table styles offered in the gallery.
enum TableStyles {
    static let light = (1...7).map { "TableStyleLight\($0)" } + (8...14).map { "TableStyleLight\($0)" }
    static let medium = (1...7).map { "TableStyleMedium\($0)" } + (22...28).map { "TableStyleMedium\($0)" }
    static let dark = (1...11).map { "TableStyleDark\($0)" }
    static let all = [("Light", light), ("Medium", medium), ("Dark", dark)]

    /// "Light 9", from "TableStyleLight9".
    static func title(_ style: String) -> String {
        let rest = style.replacingOccurrences(of: "TableStyle", with: "")
        guard let i = rest.firstIndex(where: \.isNumber) else { return rest }
        return "\(rest[..<i]) \(rest[i...])"
    }
}

extension WorkbookModel {
    private func cellArgs(_ a: CellAddress) -> [String: Any] {
        ["sheet": sheet, "row": a.row + 1, "column": a.col + 1]
    }

    /// The table holding the active cell.
    var activeTable: TableInfo? {
        layout.data.tables.first { $0.cells.contains(activeCell) }
    }

    /// The filter buttons whose range holds a cell.
    func filterButtons(containing a: CellAddress) -> FilterButtons? {
        layout.data.filters.first { $0.columns.contains(a.col) && (a.row == $0.headerRow || $0.dataRows.contains(a.row)) }
    }

    /// Whether the data around the active cell has filter buttons.
    var hasFilterHere: Bool { filterButtons(containing: activeCell) != nil }

    // MARK: Filters

    /// Turns filter buttons on or off for the data (or table) around the active cell.
    func toggleFilter() {
        let on = hasFilterHere
        guard perform("filter_toggle", cellArgs(activeCell)) else { return }
        flash(on ? "Filter removed" : "Tap a ▾ button in the header row to filter")
    }

    func openFilterMenu(_ cell: CellAddress, anchor: CGRect) {
        filterMenu = FilterMenuRequest(cell: cell, anchor: anchor)
    }

    func filterMenuData(_ cell: CellAddress) -> FilterMenuData? {
        try? engine.query("filter_values", cellArgs(cell), as: FilterMenuData.self)
    }

    /// Filters a column (nil clears it).
    func setFilter(_ cell: CellAddress, _ criteria: FilterCriteria?) {
        var args = cellArgs(cell)
        args["criteria"] = criteria.map { $0.json } ?? NSNull()
        perform("filter_set", args)
    }

    func clearFilters(_ cell: CellAddress) {
        if perform("filter_clear", cellArgs(cell)) { flash("Showing all rows") }
    }

    /// Filters again, for rows whose values changed since.
    func reapplyFilter() {
        guard let f = filterButtons(containing: activeCell) else { return flash("No filter here") }
        perform("filter_reapply", cellArgs(CellAddress(row: f.headerRow, col: activeCell.col)))
    }

    func sortFiltered(_ cell: CellAddress, ascending: Bool) {
        var args = cellArgs(cell)
        args["ascending"] = ascending
        perform("filter_sort", args)
    }

    /// "12 of 40 rows", while a filter hides some.
    var filterStatus: String? {
        guard let f = filterButtons(containing: activeCell), !f.active.isEmpty else { return nil }
        let rows = f.dataRows
        let shown = rows.filter { !geometry.rows.isHidden($0) }.count
        return "\(shown) of \(rows.count) rows"
    }

    // MARK: Tables

    /// Opens Format as Table for the data around the selection.
    func showTableDialog(style: String? = nil) {
        if let t = activeTable {
            isInspectorOpen = true
            inspectorTab = .cell
            if let style { updateTable(t.name, ["style": style]) }
            return
        }
        guard let block = dataBlock() else { return flash("Select some data to make a table") }
        tableRequest = TableRequest(range: block.range, header: block.header, style: style ?? "TableStyleMedium2")
    }

    func createTable(_ request: TableRequest) {
        let args: [String: Any] = ["area": area(request.range), "header": request.header, "style": request.style]
        guard let name = performQuery("table_create", args, as: String.self) else { return }
        flash("Made \(name)")
    }

    /// Changes a table: name, style, banded_rows, banded_columns, first_column,
    /// last_column, buttons, totals.
    func updateTable(_ name: String, _ changes: [String: Any]) {
        perform("table_update", ["name": name, "changes": changes])
    }

    func convertTableToRange(_ name: String) {
        if perform("table_convert", ["name": name]) { flash("\(name) is now a plain range") }
    }

    /// Makes the table cover the selection (keeping its header row).
    func resizeTable(_ name: String, to range: CellRange) {
        if perform("table_resize", ["name": name, "area": area(range)]) { flash("\(name) is now \(range.name)") }
    }
}
