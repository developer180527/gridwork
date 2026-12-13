import SwiftUI
import UIKit
import UniformTypeIdentifiers
import Observation

struct PaletteCommand: Identifiable {
    let name: String
    let group: String
    let shortcut: String
    let action: @MainActor () -> Void
    var id: String { "\(group)/\(name)" }
}

struct SelectionStats {
    var sum: Double = 0
    var count = 0
    var average: Double? { count > 0 ? sum / Double(count) : nil }
}

enum InspectorTab: String, CaseIterable, Identifiable {
    case cell = "Cell", chart = "Chart", pivot = "Pivot", sheet = "Sheet", workbook = "Workbook"
    var id: String { rawValue }
}

/// Number formats offered in the UI. Any other format code shows as "Custom".
enum NumberFormatPreset: String, CaseIterable, Identifiable {
    case general = "General"
    case number = "Number"
    case currency = "Currency"
    case percent = "Percent"
    case date = "Date"
    case time = "Time"
    case text = "Text"

    var id: String { rawValue }

    var code: String {
        switch self {
        case .general: "general"
        case .number: "#,##0.00"
        case .currency: "$#,##0.00"
        case .percent: "0.00%"
        case .date: "yyyy-mm-dd"
        case .time: "hh:mm:ss"
        case .text: "@"
        }
    }

    init?(code: String) {
        guard let p = Self.allCases.first(where: { $0.code.caseInsensitiveCompare(code) == .orderedSame }) else { return nil }
        self = p
    }
}

/// An open workbook: IronCalc holds the content, formatting, sheets and undo history;
/// this model holds what the UI needs around it (current sheet, selection, editing
/// state, panels) and turns UI actions into engine commands.
@MainActor
@Observable
final class WorkbookModel {
    @ObservationIgnored private(set) var engine: IronCalcEngine

    var title: String
    /// Set by the app to return to the home screen.
    @ObservationIgnored var onClose: (() -> Void)?
    /// Set by the app: writes a copy in another format; `thenOpen` switches to the copy.
    @ObservationIgnored var onSaveCopy: ((_ format: SpreadsheetFormat, _ thenOpen: Bool) -> Void)?
    /// Saves now, or offers a copy when the file isn't written over (sample, protected, .xls).
    @ObservationIgnored var onSave: (() -> Void)?

    // MARK: File

    /// What kind of file is open, which decides how (and whether) edits are saved.
    enum FileKind: Equatable {
        /// The built-in sample: never saved; "Save a Copy" keeps changes.
        case sample
        /// A file saved automatically as it is edited.
        case document(SpreadsheetFormat)
        /// An .xlsx with features Gridwork would lose by saving; never written over.
        case protected(features: [String])
        /// An Excel 97–2003 file: never written over; "Save as .xlsx" keeps changes.
        /// `leftOut` is what of it didn't come across.
        case legacy(leftOut: [String])
    }

    enum SaveState: Equatable { case saved, edited, failed(String) }

    var fileKind = FileKind.sample
    var saveState = SaveState.saved
    /// Edits that have nowhere to go: made to the sample or to a protected workbook.
    var hasUnsavedEdits = false
    var isBannerDismissed = false

    // MARK: Engine state, refreshed after every change

    /// Bumped whenever content, formatting or layout changes, so views redraw.
    private(set) var revision = 0
    private(set) var sheets: [SheetInfo] = []
    /// Index of the sheet on screen.
    private(set) var sheet = 0
    private(set) var layout = SheetLayout.empty
    private(set) var geometry = GridGeometry(layout: .empty, rowCount: 1, colCount: 1)
    private(set) var canUndo = false
    private(set) var canRedo = false
    /// Every function IronCalc knows, for formula completion.
    @ObservationIgnored private(set) var functionNames: [String] = []

    // MARK: UI state

    var selection = CellRange(CellAddress(row: 0, col: 0)) {
        // Choosing cells puts down a selected chart.
        didSet { if selection != oldValue, selectedChartID != nil { selectChart(nil) } }
    }
    /// Whether the selection is whole columns or rows (formatting then applies to the whole line).
    private(set) var selectionSpan = SelectionSpan.cells
    var draft: String?
    var isPaletteOpen = false
    var isInspectorOpen = true
    var inspectorTab = InspectorTab.cell
    var toast: String?
    /// The system edit menu is showing over the grid; the floating toolbar steps aside.
    var isEditMenuVisible = false
    /// The range marked by Cut, until it is pasted.
    private(set) var cutMark: CutMark?
    /// Sheet whose rename field is showing.
    var renamingSheet: Int?
    /// The sort dialog's request, while it is showing.
    var sortRequest: SortRequest?
    /// A column's filter menu, open over its button.
    var filterMenu: FilterMenuRequest?
    /// The Format as Table dialog.
    var tableRequest: TableRequest?
    /// Input a validation rule refused, until the user answers.
    var validationAlert: ValidationAlert?
    /// The data validation editor.
    var validationRequest: ValidationRequest?
    /// A list's dropdown, open beside its cell.
    var validationList: ValidationListRequest?
    /// Circle Invalid Data is on.
    var circlesInvalidData = false
    /// Cells whose values break their rule, while circles are on.
    var invalidCells: Set<CellAddress> = []
    /// The Find bar, while it is open.
    var finder: FindState? {
        didSet { findStateChanged() }
    }
    /// Matching cells, in search order.
    var findMatches: [FindMatch] = []
    var findTruncated = false
    /// Matches on the sheet on screen, highlighted on the grid.
    var findHighlights: Set<CellAddress> = []
    /// The sheet the matches were searched from, and with what.
    @ObservationIgnored var findStart = 0
    @ObservationIgnored var findSearchedKey = ""

    // MARK: Charts (engine/src/charts.rs; the sheet's are in `layout.charts`)

    var selectedChartID: Int?
    /// A chart the grid should scroll into view.
    var chartToReveal: Int?
    /// Chart data by chart, with the revision it was read at.
    @ObservationIgnored var chartDataCache: [Int: (revision: Int, data: ChartData)] = [:]
    @ObservationIgnored var pivotInfoCache: [Int: (revision: Int, info: PivotInfo)] = [:]

    /// Requests focus moves between the grid and the formula bar.
    private(set) var focusFormulaBarToken = 0
    var focusGridToken = 0

    /// The selection's frame in grid-view coordinates, reported by the grid for the floating toolbar.
    var selectionFrameInGrid: CGRect?
    var gridViewportSize: CGSize = .zero

    enum SelectionSpan { case cells, columns, rows }

    struct CutMark: Equatable {
        let sheet: Int
        let range: CellRange
    }

    @ObservationIgnored private var toastTask: Task<Void, Never>?
    @ObservationIgnored private var renderCache: [RenderBlock] = []
    @ObservationIgnored private var selections: [Int: CellRange] = [:]
    @ObservationIgnored private var cachedNamedStyles: [String]?

    enum Content {
        case sampleBudget
        case blank
        case rows([[String]])
        /// A workbook IronCalc has already loaded (e.g. from .xlsx).
        case workbook(IronCalcEngine)
    }

    /// The grid shows the used range plus room to grow.
    private static let minRows = 500, minCols = 26, maxCols = 16_384, maxRows = 1_048_576
    static let lastRow = 1_048_576, lastColumn = 16_384

    /// An empty workbook in the device's time zone.
    static func makeBlank() throws -> IronCalcEngine {
        let engine = try IronCalcEngine()
        try useDeviceTimeZone(engine)
        return engine
    }

    /// Fills a new engine with rows read from a CSV or TSV file.
    nonisolated static func prepareImported(_ engine: IronCalcEngine, rows: [[String]]) throws {
        try useDeviceTimeZone(engine)
        try seed(engine, rows: rows)
    }

    /// Swaps in a workbook re-read from disk (it changed elsewhere), keeping the view.
    func replaceEngine(_ new: IronCalcEngine) {
        new.onChange = engine.onChange
        engine.onChange = nil
        engine = new
        try? engine.run("reset_history")
        renderCache.removeAll()
        cachedNamedStyles = nil
        chartDataCache.removeAll()
        pivotInfoCache.removeAll()
        draft = nil
        refresh()
        if !sheets.indices.contains(sheet) { selectSheet(0) }
        flash("Updated with changes made elsewhere")
    }

    /// A short line under the title: where things stand with saving.
    var fileStatus: String {
        switch fileKind {
        case .sample:
            return hasUnsavedEdits ? "Sample · changes not saved" : "Sample"
        case .protected, .legacy:
            return hasUnsavedEdits ? "Changes not saved" : "Opened without saving"
        case .document(let format):
            let prefix = format.isText ? "\(format.name) · " : ""
            switch saveState {
            case .saved: return prefix + "Saved"
            case .edited: return prefix + "Edited"
            case .failed: return prefix + "Not saved"
            }
        }
    }

    init(title: String, content: Content) throws {
        self.title = title
        switch content {
        case .sampleBudget:
            engine = try IronCalcEngine()
            try Self.seedBudget(engine)
            selection = CellRange(CellAddress(row: 3, col: 4))
        case .blank:
            engine = try IronCalcEngine()
            try Self.useDeviceTimeZone(engine)
        case .rows(let rows):
            engine = try IronCalcEngine()
            try Self.useDeviceTimeZone(engine)
            try Self.seed(engine, rows: rows)
        case .workbook(let loaded):
            engine = loaded
        }
        try engine.run("reset_history")
        functionNames = (try? engine.query("functions", as: [String].self)) ?? []
        refresh()
    }

    // MARK: Reading

    var activeCell: CellAddress { selection.anchor }
    var activeInput: String { engine.input(sheet: sheet, at: activeCell) }
    var editingText: String { draft ?? activeInput }
    var rowCount: Int { geometry.rows.count }
    var colCount: Int { geometry.cols.count }
    var currentSheet: SheetInfo? { sheets.indices.contains(sheet) ? sheets[sheet] : nil }
    var visibleSheets: [(index: Int, info: SheetInfo)] {
        sheets.enumerated().filter { $0.element.isVisible }.map { ($0.offset, $0.element) }
    }
    var hiddenSheets: [(index: Int, info: SheetInfo)] {
        sheets.enumerated().filter { !$0.element.isVisible }.map { ($0.offset, $0.element) }
    }

    var referencedCells: Set<CellAddress> {
        FormulaReferences.cells(in: editingText)
    }

    /// Sum, average and count of the numbers in the selection (within the used range).
    var stats: SelectionStats {
        _ = revision
        var s = SelectionStats()
        let maxRow = min(selection.maxRow, layout.max_row - 1), maxCol = min(selection.maxCol, layout.max_column - 1)
        guard selection.minRow <= maxRow, selection.minCol <= maxCol else { return s }
        for r in selection.minRow...maxRow {
            for c in selection.minCol...maxCol {
                if let d = engine.value(sheet: sheet, at: CellAddress(row: r, col: c)).number {
                    s.sum += d
                    s.count += 1
                }
            }
        }
        return s
    }

    /// The active cell's style.
    var activeStyle: CellStyleInfo {
        _ = revision
        let a = activeCell
        return (try? engine.query("cell_style", ["sheet": sheet, "row": a.row + 1, "column": a.col + 1], as: CellStyleInfo.self)) ?? CellStyleInfo()
    }

    var activeNumberFormat: NumberFormatPreset? { NumberFormatPreset(code: activeStyle.num_fmt) }

    /// The block of merged cells containing `a`, if any.
    func mergedRange(containing a: CellAddress) -> CellRange? {
        layout.merged.lazy.map(\.range).first { $0.contains(a) }
    }

    /// Drawn contents covering the given rows and columns. Blocks are cached until the next change.
    func renderBlock(rows: ClosedRange<Int>, cols: ClosedRange<Int>) -> RenderBlock? {
        if let hit = renderCache.first(where: { $0.revision == revision && $0.sheet == sheet && $0.covers(rows: rows, cols: cols) }) {
            return hit
        }
        // Fetch with a margin, so small scrolls reuse the block.
        let r0 = max(0, rows.lowerBound - 40), r1 = rows.upperBound + 40
        let c0 = max(0, cols.lowerBound - 10), c1 = cols.upperBound + 10
        struct Reply: Decodable { let cells: [RenderCell]; let styles: [RenderStyle] }
        guard let reply = try? engine.query("render", ["sheet": sheet, "r0": r0 + 1, "c0": c0 + 1, "r1": r1 + 1, "c1": c1 + 1], as: Reply.self) else {
            return nil
        }
        var cells: [CellAddress: RenderCell] = [:]
        for cell in reply.cells { cells[CellAddress(row: cell.r - 1, col: cell.c - 1)] = cell }
        let block = RenderBlock(sheet: sheet, revision: revision, rows: r0...r1, cols: c0...c1, cells: cells, styles: reply.styles)
        renderCache.removeAll { $0.revision != revision || $0.sheet != sheet }
        if renderCache.count >= 4 { renderCache.removeFirst() }
        renderCache.append(block)
        return block
    }

    // MARK: Selection

    func select(_ a: CellAddress, extend: Bool = false) {
        let a = clamp(a)
        if extend {
            selection = expandedOverMerges(CellRange(anchor: selection.anchor, focus: a))
        } else if let merged = mergedRange(containing: a) {
            selection = CellRange(anchor: merged.anchor, focus: merged.focus)
        } else {
            selection = CellRange(a)
        }
        selectionSpan = .cells
        draft = nil
        growIfNeeded()
    }

    func select(_ range: CellRange) {
        selection = expandedOverMerges(CellRange(anchor: clamp(range.anchor), focus: clamp(range.focus)))
        selectionSpan = .cells
        draft = nil
        growIfNeeded()
    }

    func move(rows dr: Int, cols dc: Int, extend: Bool) {
        if extend {
            let f = selection.focus
            let target = CellAddress(row: step(f.row, by: dr, axis: geometry.rows), col: step(f.col, by: dc, axis: geometry.cols))
            selection = expandedOverMerges(CellRange(anchor: selection.anchor, focus: clamp(target)))
            selectionSpan = .cells
            growIfNeeded()
            return
        }
        // Leave a merged block from its far edge.
        let block = mergedRange(containing: activeCell) ?? CellRange(activeCell)
        let row = dr > 0 ? block.maxRow : dr < 0 ? block.minRow : activeCell.row
        let col = dc > 0 ? block.maxCol : dc < 0 ? block.minCol : activeCell.col
        select(CellAddress(row: step(row, by: dr, axis: geometry.rows), col: step(col, by: dc, axis: geometry.cols)))
    }

    func selectColumn(_ col: Int, extend: Bool = false) {
        let first = extend ? selection.anchor.col : col
        selection = CellRange(anchor: CellAddress(row: 0, col: first), focus: CellAddress(row: rowCount - 1, col: col))
        selectionSpan = .columns
        draft = nil
    }

    func selectRow(_ row: Int, extend: Bool = false) {
        let first = extend ? selection.anchor.row : row
        selection = CellRange(anchor: CellAddress(row: first, col: 0), focus: CellAddress(row: row, col: colCount - 1))
        selectionSpan = .rows
        draft = nil
    }

    func selectAll() {
        selection = CellRange(anchor: CellAddress(row: 0, col: 0), focus: CellAddress(row: rowCount - 1, col: colCount - 1))
        selectionSpan = .cells
        draft = nil
    }

    // MARK: Editing

    /// Start editing because the user typed a character on the grid.
    func beginEditing(with text: String) {
        draft = text
        focusFormulaBarToken += 1
    }

    func beginEditingActiveCell() {
        draft = activeInput
        focusFormulaBarToken += 1
    }

    /// Enters the draft. `checked`: the user chose to keep input its rule refused.
    func commit(checked: Bool = false) {
        guard let d = draft else {
            focusGridToken += 1
            return
        }
        let a = activeCell
        if !checked, !acceptsInput(d, at: a) { return }
        draft = nil
        perform("set_input", ["sheet": sheet, "row": a.row + 1, "column": a.col + 1, "text": d])
        move(rows: 1, cols: 0, extend: false)
        focusGridToken += 1
    }

    /// Enters the draft as one array formula over the whole selection.
    func commitArrayFormula() {
        guard let d = draft, d.hasPrefix("=") else { return commit() }
        draft = nil
        if perform("array_formula", ["area": area(selection), "formula": d]) {
            flash("Array formula entered in \(selection.name)")
        }
        focusGridToken += 1
    }

    func cancelEdit() {
        draft = nil
        focusGridToken += 1
    }

    func clearSelection() {
        perform("clear", ["area": area(usedPart(of: selection)), "what": "contents"])
    }

    func clearFormatting() {
        perform("clear", ["area": styleArea, "what": "formatting"])
    }

    func undo() {
        draft = nil
        perform("undo")
    }

    func redo() {
        draft = nil
        perform("redo")
    }

    // MARK: Clipboard

    static let pasteboardType = "com.venugopal.gridwork.cells"

    func copy(cut: Bool = false) {
        do {
            let reply = try engine.query("copy", ["area": area(usedPart(of: selection))], as: CopyReply.self)
            UIPasteboard.general.setItems([[
                UTType.utf8PlainText.identifier: reply.text,
                Self.pasteboardType: Data(reply.clipboard.utf8),
            ]])
            cutMark = cut ? CutMark(sheet: sheet, range: selection) : nil
            revision += 1
        } catch {
            flash(error.localizedDescription)
        }
    }

    func paste() {
        let board = UIPasteboard.general
        if let data = board.data(forPasteboardType: Self.pasteboardType) {
            let cut = cutMark != nil
            cutMark = nil
            let args: [String: Any] = ["area": area(selection), "clipboard": String(decoding: data, as: UTF8.self), "cut": cut]
            if let range = performQuery("paste", args, as: [Int].self) { selectEngineRange(range) }
        } else if let text = board.string, !text.isEmpty {
            if let range = performQuery("paste_text", ["area": area(selection), "text": text], as: [Int].self) { selectEngineRange(range) }
        }
    }

    var canPaste: Bool {
        UIPasteboard.general.hasStrings || UIPasteboard.general.contains(pasteboardTypes: [Self.pasteboardType])
    }

    // MARK: Fill

    /// Copies the top row of the selection down through it (or continues a series).
    func fillDown() {
        let s = selection
        guard s.maxRow > s.minRow else { return flash("Select the cells to fill, starting with the source row") }
        let source = CellRange(anchor: CellAddress(row: s.minRow, col: s.minCol), focus: CellAddress(row: s.minRow, col: s.maxCol))
        perform("autofill_rows", ["area": area(source), "to_row": s.maxRow + 1])
    }

    func fillRight() {
        let s = selection
        guard s.maxCol > s.minCol else { return flash("Select the cells to fill, starting with the source column") }
        let source = CellRange(anchor: CellAddress(row: s.minRow, col: s.minCol), focus: CellAddress(row: s.maxRow, col: s.minCol))
        perform("autofill_columns", ["area": area(source), "to_column": s.maxCol + 1])
    }

    /// Extends the selection's contents to `target` with the fill handle: down/up or right/left,
    /// whichever direction the target is further in.
    func autofill(to target: CellAddress) {
        let s = selection
        let rowsOut = target.row > s.maxRow ? target.row - s.maxRow : target.row < s.minRow ? s.minRow - target.row : 0
        let colsOut = target.col > s.maxCol ? target.col - s.maxCol : target.col < s.minCol ? s.minCol - target.col : 0
        guard rowsOut > 0 || colsOut > 0 else { return }
        if rowsOut >= colsOut {
            guard perform("autofill_rows", ["area": area(s), "to_row": target.row + 1]) else { return }
            selection = CellRange(anchor: CellAddress(row: min(s.minRow, target.row), col: s.minCol),
                                  focus: CellAddress(row: max(s.maxRow, target.row), col: s.maxCol))
        } else {
            guard perform("autofill_columns", ["area": area(s), "to_column": target.col + 1]) else { return }
            selection = CellRange(anchor: CellAddress(row: s.minRow, col: min(s.minCol, target.col)),
                                  focus: CellAddress(row: s.maxRow, col: max(s.maxCol, target.col)))
        }
    }

    /// Where the fill handle would extend the selection to, for the drag preview.
    func autofillPreview(to target: CellAddress) -> CellRange {
        let s = selection
        let rowsOut = target.row > s.maxRow ? target.row - s.maxRow : target.row < s.minRow ? s.minRow - target.row : 0
        let colsOut = target.col > s.maxCol ? target.col - s.maxCol : target.col < s.minCol ? s.minCol - target.col : 0
        if rowsOut == 0 && colsOut == 0 { return s }
        if rowsOut >= colsOut {
            return CellRange(anchor: CellAddress(row: min(s.minRow, target.row), col: s.minCol),
                             focus: CellAddress(row: max(s.maxRow, target.row), col: s.maxCol))
        }
        return CellRange(anchor: CellAddress(row: s.minRow, col: min(s.minCol, target.col)),
                         focus: CellAddress(row: s.maxRow, col: max(s.maxCol, target.col)))
    }

    func autoSum() {
        let r = selection
        let target = r.maxRow + 1
        var cells: [[Any]] = []
        for c in r.minCol...min(r.maxCol, r.minCol + 200) {
            let a = CellAddress(row: target, col: c)
            guard engine.input(sheet: sheet, at: a).isEmpty else { continue }
            let L = CellAddress.columnName(c)
            cells.append([target + 1, c + 1, "=SUM(\(L)\(r.minRow + 1):\(L)\(r.maxRow + 1))"])
        }
        if !cells.isEmpty { perform("set_inputs", ["sheet": sheet, "cells": cells]) }
        selection = CellRange(anchor: CellAddress(row: target, col: r.minCol), focus: CellAddress(row: target, col: r.maxCol))
        flash(cells.isEmpty ? "Cells below already have values" : "Added \(cells.count) SUM formula\(cells.count == 1 ? "" : "s") below")
    }

    // MARK: Rows and columns

    func insertRows(above: Bool) {
        let s = selection, count = s.maxRow - s.minRow + 1
        guard perform("insert_rows", ["sheet": sheet, "row": (above ? s.minRow : s.maxRow + 1) + 1, "count": count]) else { return }
        if !above { shiftSelection(rows: count, cols: 0) }
    }

    func insertColumns(left: Bool) {
        let s = selection, count = s.maxCol - s.minCol + 1
        guard perform("insert_columns", ["sheet": sheet, "column": (left ? s.minCol : s.maxCol + 1) + 1, "count": count]) else { return }
        if !left { shiftSelection(rows: 0, cols: count) }
    }

    func deleteRows() {
        let s = selection
        perform("delete_rows", ["sheet": sheet, "row": s.minRow + 1, "count": s.maxRow - s.minRow + 1])
        select(CellAddress(row: s.minRow, col: activeCell.col))
    }

    func deleteColumns() {
        let s = selection
        perform("delete_columns", ["sheet": sheet, "column": s.minCol + 1, "count": s.maxCol - s.minCol + 1])
        select(CellAddress(row: activeCell.row, col: s.minCol))
    }

    func moveRows(by delta: Int) {
        let s = selection
        guard s.minRow + delta >= 0 else { return }
        if perform("move_rows", ["sheet": sheet, "row": s.minRow + 1, "count": s.maxRow - s.minRow + 1, "delta": delta]) {
            shiftSelection(rows: delta, cols: 0)
        }
    }

    func moveColumns(by delta: Int) {
        let s = selection
        guard s.minCol + delta >= 0 else { return }
        if perform("move_columns", ["sheet": sheet, "column": s.minCol + 1, "count": s.maxCol - s.minCol + 1, "delta": delta]) {
            shiftSelection(rows: 0, cols: delta)
        }
    }

    func setRowsHidden(_ hidden: Bool) {
        let s = selection
        perform("hide_rows", ["sheet": sheet, "start": s.minRow + 1, "end": s.maxRow + 1, "hidden": hidden])
    }

    func setColumnsHidden(_ hidden: Bool) {
        let s = selection
        perform("hide_columns", ["sheet": sheet, "start": s.minCol + 1, "end": s.maxCol + 1, "hidden": hidden])
    }

    /// Unhides the rows or columns just outside or inside the selection.
    func unhideAround() {
        let s = selection
        let rows = max(0, s.minRow - 1)...min(rowCount - 1, s.maxRow + 1)
        let cols = max(0, s.minCol - 1)...min(colCount - 1, s.maxCol + 1)
        let anyRow = rows.contains { geometry.rows.isHidden($0) }
        let anyCol = cols.contains { geometry.cols.isHidden($0) }
        if anyRow { perform("hide_rows", ["sheet": sheet, "start": rows.lowerBound + 1, "end": rows.upperBound + 1, "hidden": false]) }
        if anyCol { perform("hide_columns", ["sheet": sheet, "start": cols.lowerBound + 1, "end": cols.upperBound + 1, "hidden": false]) }
        if !anyRow && !anyCol { flash("Nothing hidden next to the selection") }
    }

    /// Sets the width of columns `cols` (points).
    func setColumnWidth(_ points: CGFloat, columns cols: ClosedRange<Int>) {
        perform("column_widths", ["sheet": sheet, "start": cols.lowerBound + 1, "end": cols.upperBound + 1,
                                  "width": Double(max(4, points) / GridGeometry.columnScale)])
    }

    func setRowHeight(_ points: CGFloat, rows: ClosedRange<Int>) {
        perform("row_heights", ["sheet": sheet, "start": rows.lowerBound + 1, "end": rows.upperBound + 1,
                                "height": Double(max(4, points) / GridGeometry.rowScale)])
    }

    /// Live feedback while dragging a header edge; the engine is updated when the drag ends.
    func previewColumnWidth(_ points: CGFloat, column: Int) {
        geometry.cols.setSize(column, max(4, points))
    }

    func previewRowHeight(_ points: CGFloat, row: Int) {
        geometry.rows.setSize(row, max(4, points))
    }

    /// The selected columns if `col` is one of them, otherwise just `col`.
    func columnsForResize(_ col: Int) -> ClosedRange<Int> {
        selectionSpan == .columns && col >= selection.minCol && col <= selection.maxCol ? selection.minCol...selection.maxCol : col...col
    }

    func rowsForResize(_ row: Int) -> ClosedRange<Int> {
        selectionSpan == .rows && row >= selection.minRow && row <= selection.maxRow ? selection.minRow...selection.maxRow : row...row
    }

    func resetSizes() {
        let s = selection
        setColumnWidth(CGFloat(layout.default_column_width) * GridGeometry.columnScale, columns: s.minCol...s.maxCol)
        setRowHeight(CGFloat(layout.default_row_height) * GridGeometry.rowScale, rows: s.minRow...s.maxRow)
    }

    // MARK: View

    /// Freezes the rows above and the columns left of the active cell.
    func freezeAtSelection() {
        freeze(rows: activeCell.row, columns: activeCell.col)
    }

    func freeze(rows: Int, columns: Int) {
        perform("freeze", ["sheet": sheet, "rows": rows, "columns": columns])
    }

    func toggleGridLines() {
        perform("grid_lines", ["sheet": sheet, "show": !layout.grid_lines])
    }

    // MARK: Merging

    /// `mode` is "merge", "center", "across" or "down".
    func merge(_ mode: String) {
        guard !selection.isSingleCell else { return flash("Select two or more cells to merge") }
        perform("merge", ["area": area(selection), "mode": mode])
    }

    func unmerge() {
        perform("unmerge", ["area": area(selection)])
    }

    // MARK: Sheets

    func selectSheet(_ index: Int) {
        guard sheets.indices.contains(index), index != sheet else { return }
        selections[sheet] = selection
        draft = nil
        cutMark = nil
        sheet = index
        selection = selections[index] ?? CellRange(CellAddress(row: 0, col: 0))
        selectionSpan = .cells
        refresh()
    }

    func addSheet() {
        if let index = performQuery("new_sheet", as: Int.self) { selectSheet(index) }
    }

    func duplicateSheet(_ index: Int) {
        if let copy = performQuery("duplicate_sheet", ["sheet": index], as: Int.self) { selectSheet(copy) }
    }

    func deleteSheet(_ index: Int) {
        guard visibleSheets.count > 1 || !(sheets[safe: index]?.isVisible ?? false) else {
            return flash("A workbook needs at least one visible sheet")
        }
        let name = sheets[safe: index]?.name ?? "Sheet"
        if perform("delete_sheet", ["sheet": index]) {
            if sheet >= index && sheet > 0 { sheet -= 1 }
            showNearestVisibleSheet()
            flash("Deleted “\(name)”. Undo to bring it back.")
        }
    }

    func renameSheet(_ index: Int, to name: String) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != sheets[safe: index]?.name else { return }
        perform("rename_sheet", ["sheet": index, "name": name])
    }

    func moveSheet(_ index: Int, by delta: Int) {
        let to = index + delta
        guard sheets.indices.contains(to) else { return }
        if perform("move_sheet", ["sheet": index, "to": to]), index == sheet { sheet = to; refresh() }
    }

    func setSheetHidden(_ index: Int, _ hidden: Bool) {
        if hidden && visibleSheets.count <= 1 { return flash("A workbook needs at least one visible sheet") }
        guard perform("hide_sheet", ["sheet": index, "hidden": hidden]) else { return }
        if hidden && index == sheet { showNearestVisibleSheet() }
        if !hidden { selectSheet(index) }
    }

    func setSheetColor(_ index: Int, _ hex: String) {
        perform("sheet_color", ["sheet": index, "color": hex])
    }

    // MARK: Formatting

    func setStyle(_ path: String, _ value: String) {
        perform("style", ["area": styleArea, "path": path, "value": value])
    }

    func toggleBold() { setStyle("font.b", activeStyle.bold ? "false" : "true") }
    func toggleItalic() { setStyle("font.i", activeStyle.italic ? "false" : "true") }
    func toggleUnderline() { setStyle("font.u", activeStyle.underline ? "false" : "true") }
    func toggleStrikethrough() { setStyle("font.strike", activeStyle.strike ? "false" : "true") }
    func toggleWrap() { setStyle("alignment.wrap_text", activeStyle.wrap ? "false" : "true") }

    func setFontSize(_ size: Int) { setStyle("font.size", String(max(1, min(size, 409)))) }
    func setFontColor(_ hex: String) { setStyle("font.color", hex) }
    func setFillColor(_ hex: String) { setStyle("fill.color", hex) }
    /// "general" (by value type), "left", "center", "right", …
    func setHorizontalAlignment(_ value: String) { setStyle("alignment.horizontal", value) }
    /// "top", "center" or "bottom".
    func setVerticalAlignment(_ value: String) { setStyle("alignment.vertical", value) }
    func setNumberFormat(_ preset: NumberFormatPreset) { setStyle("num_fmt", preset.code) }
    func setNumberFormat(code: String) { setStyle("num_fmt", code) }

    /// `type`: "All", "Outer", "Inner", "Top", "Bottom", "Left", "Right", "None".
    func setBorder(_ type: String, style: String = "thin", color: String = "#000000") {
        perform("border", ["area": area(selection), "border": ["item": ["style": style, "color": color], "type": type]])
    }

    var namedStyles: [String] {
        if let cachedNamedStyles { return cachedNamedStyles }
        let names = (try? engine.query("named_styles", as: [String].self)) ?? []
        cachedNamedStyles = names
        return names
    }

    func applyNamedStyle(_ name: String) {
        perform("apply_named_style", ["area": styleArea, "name": name])
    }

    var themes: ThemeList? {
        _ = revision
        return try? engine.query("themes", as: ThemeList.self)
    }

    func setTheme(_ name: String) {
        perform("set_theme", ["name": name])
    }

    // MARK: Conditional formatting

    var conditionalRules: [ConditionalRule] {
        _ = revision
        return (try? engine.query("cf_list", ["sheet": sheet], as: [ConditionalRule].self)) ?? []
    }

    func addRule(_ preset: RulePreset, value: String = "") {
        guard let rule = preset.rule(value: value) else { return flash("Enter a value for “\(preset.title)”") }
        if perform("cf_add", ["sheet": sheet, "range": usedPart(of: selection).name, "rule": rule]) {
            flash("Added “\(preset.title)” to \(usedPart(of: selection).name)")
        }
    }

    func deleteRule(_ rule: ConditionalRule) {
        perform("cf_delete", ["sheet": sheet, "index": rule.index])
    }

    // MARK: Defined names

    var definedNames: [DefinedName] {
        _ = revision
        return (try? engine.query("names", as: [DefinedName].self)) ?? []
    }

    /// Names the selection, workbook-wide.
    func nameSelection(_ name: String) {
        let name = name.trimmingCharacters(in: .whitespaces)
        guard !name.isEmpty, let sheetName = currentSheet?.name else { return }
        let s = selection
        let first = "$\(CellAddress.columnName(s.minCol))$\(s.minRow + 1)"
        let last = "$\(CellAddress.columnName(s.maxCol))$\(s.maxRow + 1)"
        let ref = s.isSingleCell ? first : "\(first):\(last)"
        if perform("name_new", ["name": name, "scope": NSNull(), "formula": "\(Self.quoted(sheetName))!\(ref)"]) {
            flash("“\(name)” now refers to \(s.name)")
        }
    }

    func deleteName(_ name: DefinedName) {
        perform("name_delete", ["name": name.name, "scope": name.scope.map { $0 as Any } ?? NSNull()])
    }

    /// Selects what a name refers to, when it is a plain range.
    func goTo(_ name: DefinedName) {
        goTo(reference: name.formula)
    }

    /// Selects a reference such as `Sheet2!$B$3:$C$9`, `'My sheet'!A1` or `B4`.
    @discardableResult
    func goTo(reference: String) -> Bool {
        var text = reference.trimmingCharacters(in: .whitespaces)
        if text.hasPrefix("=") { text.removeFirst() }
        var target = sheet
        if let bang = text.lastIndex(of: "!") {
            var name = String(text[..<bang])
            if name.hasPrefix("'"), name.hasSuffix("'"), name.count >= 2 {
                name = String(name.dropFirst().dropLast()).replacingOccurrences(of: "''", with: "'")
            }
            guard let index = sheets.firstIndex(where: { $0.name.caseInsensitiveCompare(name) == .orderedSame }) else { return false }
            target = index
            text = String(text[text.index(after: bang)...])
        }
        let parts = text.split(separator: ":").map(String.init)
        guard let first = parts.first.flatMap(CellAddress.init) else { return false }
        let last = parts.count > 1 ? CellAddress(parts[1]) ?? first : first
        if sheets[safe: target]?.isVisible == false { return false }
        selectSheet(target)
        select(CellRange(anchor: first, focus: last))
        return true
    }

    // MARK: Links

    var activeLink: CellLink? {
        _ = revision
        let a = activeCell
        return try? engine.query("link", ["sheet": sheet, "row": a.row + 1, "column": a.col + 1], as: CellLink?.self) ?? nil
    }

    /// Links the active cell to a URL (anything with a scheme) or to a place in the workbook.
    func setLink(_ destination: String) {
        let destination = destination.trimmingCharacters(in: .whitespaces)
        guard !destination.isEmpty else { return removeLink() }
        let a = activeCell
        let external = destination.contains("://") || destination.lowercased().hasPrefix("mailto:")
        let link: [String: Any] = external
            ? ["type": "External", "target": destination, "tooltip": NSNull()]
            : ["type": "Internal", "location": destination, "tooltip": NSNull()]
        // An empty cell shows the destination as its text.
        let label: Any = activeInput.isEmpty ? destination : NSNull()
        perform("set_link", ["sheet": sheet, "row": a.row + 1, "column": a.col + 1, "link": link, "label": label])
    }

    func removeLink() {
        let a = activeCell
        perform("delete_link", ["sheet": sheet, "row": a.row + 1, "column": a.col + 1])
    }

    func openLink() {
        guard let link = activeLink else { return }
        if link.type == "External", let url = URL(string: link.destination) {
            UIApplication.shared.open(url)
        } else if !goTo(reference: link.destination) {
            flash("Can’t find “\(link.destination)” in this workbook")
        }
    }

    // MARK: Locale and time zone

    var settings: EngineSettings? {
        _ = revision
        return try? engine.query("settings", as: EngineSettings.self)
    }

    func setLocale(_ locale: String) {
        perform("set_locale", ["locale": locale])
    }

    func setTimeZone(_ timezone: String) {
        perform("set_timezone", ["timezone": timezone])
    }

    // MARK: Formula completion

    struct Completion {
        /// Where the word being completed starts (characters into the draft).
        var replaceFrom: Int
        var functions: [String]
        /// The function whose argument is being typed, and which argument (0-based).
        var argument: (function: String, index: Int)?
    }

    /// Suggestions for a formula being typed, with the cursor at its end.
    func completion(for text: String) -> Completion? {
        guard text.hasPrefix("=") else { return nil }
        let a = activeCell
        guard let context = try? engine.query("complete", ["sheet": sheet, "row": a.row + 1, "column": a.col + 1,
                                                           "formula": text, "cursor": text.count], as: FormulaCompletion.self) else { return nil }
        var result = Completion(replaceFrom: context.replace_from, functions: [], argument: nil)
        for e in context.expecting {
            switch e {
            case .functionName(let prefix) where !prefix.isEmpty:
                let p = prefix.uppercased()
                result.functions = FunctionRanking.rank(p, in: functionNames)
            case .argument(let function, let index):
                result.argument = (function, index)
            default:
                break
            }
        }
        return result.functions.isEmpty && result.argument == nil ? nil : result
    }

    /// Replaces the word being typed with `function(`.
    func acceptCompletion(_ function: String, replaceFrom: Int) {
        let text = editingText
        let head = text.prefix(max(0, min(replaceFrom, text.count)))
        draft = head + function + "("
        FunctionRanking.recordUse(function)
    }

    // MARK: Messages

    func flash(_ message: String) {
        toast = message
        toastTask?.cancel()
        toastTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(2.4))
            guard !Task.isCancelled else { return }
            self?.toast = nil
        }
    }

    func planned(_ feature: String) {
        flash("\(feature) — planned for a later build")
    }

    // MARK: Engine plumbing

    /// Runs a change, then refreshes. Shows the engine's message if it refuses.
    @discardableResult
    func perform(_ op: String, _ args: [String: Any] = [:]) -> Bool {
        do {
            try engine.run(op, args)
            refresh()
            return true
        } catch {
            refresh()
            flash(error.localizedDescription)
            return false
        }
    }

    func performQuery<T: Decodable>(_ op: String, _ args: [String: Any] = [:], as type: T.Type) -> T? {
        do {
            let result = try engine.query(op, args, as: type)
            refresh()
            return result
        } catch {
            refresh()
            flash(error.localizedDescription)
            return nil
        }
    }

    /// A zero-based range as an engine area on the current sheet.
    func area(_ r: CellRange) -> [String: Any] {
        ["sheet": sheet, "row": r.minRow + 1, "column": r.minCol + 1, "width": r.maxCol - r.minCol + 1, "height": r.maxRow - r.minRow + 1]
    }

    /// The selection as the area formatting applies to: whole columns or rows when those are selected.
    var styleArea: [String: Any] {
        let s = selection
        switch selectionSpan {
        case .columns:
            return ["sheet": sheet, "row": 1, "column": s.minCol + 1, "width": s.maxCol - s.minCol + 1, "height": Self.lastRow]
        case .rows:
            return ["sheet": sheet, "row": s.minRow + 1, "column": 1, "width": Self.lastColumn, "height": s.maxRow - s.minRow + 1]
        case .cells:
            return area(s)
        }
    }

    func refresh() {
        if let list = try? engine.query("sheets", as: [SheetInfo].self) { sheets = list }
        if !sheets.indices.contains(sheet) { sheet = max(0, sheets.count - 1) }
        if let l = try? engine.query("layout", ["sheet": sheet], as: SheetLayout.self) { layout = l }
        dropMissingChartSelection()
        if inspectorTab == .pivot && activePivot == nil { inspectorTab = .cell }
        rebuildGeometry()
        canUndo = engine.canUndo
        canRedo = engine.canRedo
        renderCache.removeAll()
        updateInvalidCells()
        if finder != nil { updateFind() }
        revision += 1
    }

    private func rebuildGeometry() {
        // Room for the charts, too.
        let chartRow = layout.charts.map(\.to.row).max() ?? 0, chartCol = layout.charts.map(\.to.col).max() ?? 0
        let rows = min(Self.maxRows, max(Self.minRows, layout.max_row + 100, selection.maxRow + 50, layout.frozen_rows + 50, chartRow + 20))
        let cols = min(Self.maxCols, max(Self.minCols, layout.max_column + 5, selection.maxCol + 10, layout.frozen_columns + 10, chartCol + 3))
        geometry = GridGeometry(layout: layout, rowCount: rows, colCount: cols)
    }

    private func growIfNeeded() {
        if selection.maxRow >= rowCount - 20 || selection.maxCol >= colCount - 3 { rebuildGeometry() }
    }

    private func showNearestVisibleSheet() {
        if let i = visibleSheets.min(by: { abs($0.index - sheet) < abs($1.index - sheet) })?.index, i != sheet {
            let previous = sheet
            sheet = i
            selection = selections[i] ?? CellRange(CellAddress(row: 0, col: 0))
            if previous != i { refresh() }
        } else {
            refresh()
        }
    }

    private func clamp(_ a: CellAddress) -> CellAddress {
        CellAddress(row: min(max(a.row, 0), Self.maxRows - 1), col: min(max(a.col, 0), Self.maxCols - 1))
    }

    /// Moves `index` by `delta` lines, skipping hidden ones.
    private func step(_ index: Int, by delta: Int, axis: Axis) -> Int {
        guard delta != 0 else { return index }
        var i = index
        var remaining = abs(delta)
        while remaining > 0 {
            var next = i + delta.signum()
            while next >= 0, next < axis.count, axis.isHidden(next) { next += delta.signum() }
            guard next >= 0 else { break }
            i = next
            remaining -= 1
        }
        return i
    }

    /// Grows a range until it covers every merged block it touches.
    private func expandedOverMerges(_ r: CellRange) -> CellRange {
        guard !layout.merged.isEmpty else { return r }
        var minRow = r.minRow, maxRow = r.maxRow, minCol = r.minCol, maxCol = r.maxCol
        var changed = true
        while changed {
            changed = false
            for m in layout.merged.map(\.range) where m.maxRow >= minRow && m.minRow <= maxRow && m.maxCol >= minCol && m.minCol <= maxCol {
                if m.minRow < minRow { minRow = m.minRow; changed = true }
                if m.maxRow > maxRow { maxRow = m.maxRow; changed = true }
                if m.minCol < minCol { minCol = m.minCol; changed = true }
                if m.maxCol > maxCol { maxCol = m.maxCol; changed = true }
            }
        }
        let anchorBlock = mergedRange(containing: r.anchor)
        let anchor = anchorBlock?.anchor ?? r.anchor
        // Keep the anchor where the user started; put the focus on the far corner.
        let focus = CellAddress(row: anchor.row == minRow ? maxRow : minRow, col: anchor.col == minCol ? maxCol : minCol)
        return CellRange(anchor: anchor, focus: focus)
    }

    /// The part of a range inside the used area (whole-column selections stay cheap).
    private func usedPart(of r: CellRange) -> CellRange {
        let maxRow = max(r.minRow, min(r.maxRow, max(layout.max_row - 1, r.minRow)))
        let maxCol = max(r.minCol, min(r.maxCol, max(layout.max_column - 1, r.minCol)))
        return CellRange(anchor: CellAddress(row: r.minRow, col: r.minCol), focus: CellAddress(row: maxRow, col: maxCol))
    }

    private func shiftSelection(rows dr: Int, cols dc: Int) {
        let s = selection
        selection = CellRange(anchor: CellAddress(row: s.anchor.row + dr, col: s.anchor.col + dc),
                              focus: CellAddress(row: s.focus.row + dr, col: s.focus.col + dc))
    }

    /// Selects an engine range `[row, column, last_row, last_column]` (1-based).
    private func selectEngineRange(_ r: [Int]) {
        guard r.count == 4 else { return }
        select(CellRange(anchor: CellAddress(row: r[0] - 1, col: r[1] - 1), focus: CellAddress(row: r[2] - 1, col: r[3] - 1)))
    }

    static func quoted(_ sheetName: String) -> String {
        let plain = sheetName.allSatisfy { $0.isLetter || $0.isNumber || $0 == "_" } && !(sheetName.first?.isNumber ?? true)
        return plain ? sheetName : "'\(sheetName.replacingOccurrences(of: "'", with: "''"))'"
    }

    // MARK: Starting content

    nonisolated static func useDeviceTimeZone(_ engine: IronCalcEngine) throws {
        let id = TimeZone.current.identifier
        if let settings = try? engine.query("settings", as: EngineSettings.self), settings.timezones.contains(id) {
            try engine.run("set_timezone", ["timezone": id])
        }
    }

    nonisolated static func seed(_ engine: IronCalcEngine, rows: [[String]]) throws {
        let width = min(maxCols, rows.map(\.count).max() ?? 0)
        var cells: [[Any]] = []
        for (r, row) in rows.enumerated() {
            for (c, text) in row.prefix(width).enumerated() where !text.isEmpty {
                cells.append([r + 1, c + 1, text])
            }
        }
        try engine.run("set_inputs", ["sheet": 0, "cells": cells])
        if width > 0 {
            try engine.run("style", ["area": ["sheet": 0, "row": 1, "column": 1, "width": width, "height": 1], "path": "font.b", "value": "true"])
        }
    }

    private static func seedBudget(_ engine: IronCalcEngine) throws {
        var cells: [[Any]] = []
        let header = ["Category", "Jan", "Feb", "Mar", "Q1 total", "Budget", "Variance"]
        for (c, h) in header.enumerated() { cells.append([1, c + 1, h]) }
        let data: [(String, [Int], Int)] = [
            ("Rent", [4200, 4200, 4200], 12600),
            ("Salaries", [38500, 38500, 41000], 117000),
            ("Software", [2140, 2380, 2295], 6600),
            ("Marketing", [5600, 7900, 6400], 18000),
            ("Travel", [1850, 3200, 950], 6000),
            ("Utilities", [640, 610, 585], 1800),
            ("Equipment", [3200, 0, 1450], 4000),
        ]
        for (i, d) in data.enumerated() {
            let n = i + 2
            cells.append([n, 1, d.0])
            for (j, v) in d.1.enumerated() { cells.append([n, j + 2, String(v)]) }
            cells.append([n, 5, "=SUM(B\(n):D\(n))"])
            cells.append([n, 6, String(d.2)])
            cells.append([n, 7, "=F\(n)-E\(n)"])
        }
        cells.append([10, 1, "Total"])
        for c in 2...7 {
            let L = CellAddress.columnName(c - 1)
            cells.append([10, c, "=SUM(\(L)2:\(L)8)"])
        }
        cells.append([12, 1, "Largest overspend"])
        cells.append([12, 2, "=MIN(G2:G8)"])
        try engine.run("set_inputs", ["sheet": 0, "cells": cells])

        func area(_ row: Int, _ col: Int, _ width: Int, _ height: Int) -> [String: Any] {
            ["sheet": 0, "row": row, "column": col, "width": width, "height": height]
        }
        try engine.run("style", ["area": area(1, 1, 7, 1), "path": "font.b", "value": "true"])
        try engine.run("style", ["area": area(10, 1, 7, 1), "path": "font.b", "value": "true"])
        try engine.run("style", ["area": area(2, 2, 6, 9), "path": "num_fmt", "value": "$#,##0"])
        try engine.run("style", ["area": area(12, 2, 1, 1), "path": "num_fmt", "value": "$#,##0"])
        try engine.run("border", ["area": area(1, 1, 7, 1), "border": ["item": ["style": "thin", "color": "#000000"], "type": "Bottom"]])
        try engine.run("border", ["area": area(10, 1, 7, 1), "border": ["item": ["style": "thin", "color": "#000000"], "type": "Top"]])
        if let negatives = RulePreset.negatives.rule(value: "") {
            try engine.run("cf_add", ["sheet": 0, "range": "G2:G10", "rule": negatives])
            try engine.run("cf_add", ["sheet": 0, "range": "B12", "rule": negatives])
        }
        try engine.run("freeze", ["sheet": 0, "rows": 1, "columns": 1])
        try engine.run("rename_sheet", ["sheet": 0, "name": "Budget"])
    }
}

/// Conditional formatting rules offered in the UI, as IronCalc rule inputs.
enum RulePreset: String, CaseIterable, Identifiable {
    case negatives, greaterThan, lessThan, equalTo, textContains, aboveAverage, top10, duplicates, blanks
    case dataBar, colorScale2, colorScale3, arrows

    var id: String { rawValue }

    var title: String {
        switch self {
        case .negatives: "Negative numbers in red"
        case .greaterThan: "Greater than…"
        case .lessThan: "Less than…"
        case .equalTo: "Equal to…"
        case .textContains: "Text contains…"
        case .aboveAverage: "Above average"
        case .top10: "Top 10 items"
        case .duplicates: "Duplicate values"
        case .blanks: "Blank cells"
        case .dataBar: "Data bars"
        case .colorScale2: "Color scale (white to green)"
        case .colorScale3: "Color scale (red, yellow, green)"
        case .arrows: "Arrows (3 icons)"
        }
    }

    /// Whether the rule needs a value from the user.
    var needsValue: Bool { [.greaterThan, .lessThan, .equalTo, .textContains].contains(self) }

    /// Excel's "Light red fill with dark red text".
    private static let highlight: [String: Any] = ["font": ["color": "#9C0006"], "fill": ["color": "#FFC7CE"]]

    func rule(value: String) -> [String: Any]? {
        let value = value.trimmingCharacters(in: .whitespaces)
        if needsValue && value.isEmpty { return nil }
        let quotedValue = Double(value) != nil || value.hasPrefix("=") ? value.replacingOccurrences(of: "=", with: "") : "\"\(value)\""
        switch self {
        case .negatives:
            return cellIs("LessThan", "0", format: ["font": ["color": "#C00000"]])
        case .greaterThan:
            return cellIs("GreaterThan", quotedValue, format: Self.highlight)
        case .lessThan:
            return cellIs("LessThan", quotedValue, format: Self.highlight)
        case .equalTo:
            return cellIs("Equal", quotedValue, format: Self.highlight)
        case .textContains:
            return ["type": "Text", "operator": "Contains", "value": value, "format": Self.highlight, "stop_if_true": false]
        case .aboveAverage:
            return ["type": "AboveAverage", "format": Self.highlight, "stop_if_true": false]
        case .top10:
            return ["type": "Top10", "rank": 10, "percent": false, "format": Self.highlight, "stop_if_true": false]
        case .duplicates:
            return ["type": "DuplicateValues", "format": Self.highlight, "stop_if_true": false]
        case .blanks:
            return ["type": "Blanks", "format": ["fill": ["color": "#FFF2CC"]], "stop_if_true": false]
        case .dataBar:
            return ["type": "DataBar", "min": NSNull(), "max": NSNull(), "positive_color": "#638EC6",
                    "negative_color": "#FF0000", "is_gradient": false, "show_value": true]
        case .colorScale2:
            return ["type": "ColorScale", "thresholds": [
                ["cfvo": "Min", "color": "#FFFFFF"], ["cfvo": "Max", "color": "#63BE7B"]]]
        case .colorScale3:
            return ["type": "ColorScale", "thresholds": [
                ["cfvo": "Min", "color": "#F8696B"], ["cfvo": ["Percentile": 50], "color": "#FFEB84"], ["cfvo": "Max", "color": "#63BE7B"]]]
        case .arrows:
            return ["type": "IconSet", "show_value": true, "thresholds": [
                ["icon": "ArrowDown", "cfvo": ["Percent": 0], "color": "#F8696B", "is_strict": false],
                ["icon": "ArrowRight", "cfvo": ["Percent": 33], "color": "#FFB628", "is_strict": false],
                ["icon": "ArrowUp", "cfvo": ["Percent": 67], "color": "#63BE7B", "is_strict": false]]]
        }
    }

    private func cellIs(_ op: String, _ formula: String, format: [String: Any]) -> [String: Any] {
        ["type": "CellIs", "operator": op, "formula": formula, "formula2": NSNull(), "format": format, "stop_if_true": false]
    }
}

extension Array {
    subscript(safe i: Int) -> Element? { indices.contains(i) ? self[i] : nil }
}

/// Formats summary figures (status bar, inspector) the way the active cell is formatted.
enum ValueFormatter {
    private static let grouped: NumberFormatter = {
        let f = NumberFormatter()
        f.numberStyle = .decimal
        f.locale = Locale(identifier: "en_US")
        f.maximumFractionDigits = 2
        return f
    }()

    static func string(_ d: Double, formatCode: String) -> String {
        let body = grouped.string(from: NSNumber(value: abs(d))) ?? String(abs(d))
        if formatCode.contains("$") { return (d < 0 ? "−$" : "$") + body }
        return (d < 0 ? "−" : "") + body
    }
}
