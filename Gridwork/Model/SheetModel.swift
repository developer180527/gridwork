import SwiftUI
import Observation

enum NumberFormat: String, CaseIterable, Identifiable {
    case general = "General"
    case currency = "Currency"
    case percent = "Percent"
    var id: String { rawValue }
}

struct PaletteCommand: Identifiable {
    let name: String
    let group: String
    let shortcut: String
    let action: @MainActor () -> Void
    var id: String { name }
}

struct SelectionStats {
    var sum: Double = 0
    var count = 0
    var average: Double? { count > 0 ? sum / Double(count) : nil }
}

/// One sheet's state: content (through the engine), formatting, selection and UI flags.
@MainActor
@Observable
final class SheetModel {
    let rowCount: Int
    let colCount = 26

    @ObservationIgnored let engine: SpreadsheetEngine = SwiftFormulaEngine()

    var title: String
    /// Format for numbers with no explicit format. The budget sample uses currency.
    @ObservationIgnored private let defaultNumberFormat: NumberFormat
    /// Set by the app to return to the home screen.
    @ObservationIgnored var onClose: (() -> Void)?
    /// Bumped whenever content or formatting changes, so the grid knows to redraw.
    private(set) var revision = 0
    private(set) var bold: Set<CellAddress> = []
    private(set) var formats: [CellAddress: NumberFormat] = [:]

    var selection = CellRange(CellAddress(row: 3, col: 4))
    var draft: String?
    var isPaletteOpen = false
    var isInspectorOpen = true
    var highlightNegatives = true
    var toast: String?

    /// Requests focus moves between the grid and the formula bar.
    private(set) var focusFormulaBarToken = 0
    private(set) var focusGridToken = 0

    /// The selection's frame in grid-view coordinates, reported by the grid for the floating toolbar.
    var selectionFrameInGrid: CGRect?
    var gridViewportSize: CGSize = .zero

    @ObservationIgnored private var toastTask: Task<Void, Never>?

    enum Content {
        case sampleBudget
        case blank
        case rows([[String]])
    }

    init(title: String, content: Content) {
        self.title = title
        switch content {
        case .sampleBudget:
            rowCount = 500
            defaultNumberFormat = .currency
            seed()
        case .blank:
            rowCount = 500
            defaultNumberFormat = .general
            selection = CellRange(CellAddress(row: 0, col: 0))
        case .rows(let rows):
            rowCount = max(500, rows.count + 100)
            defaultNumberFormat = .general
            selection = CellRange(CellAddress(row: 0, col: 0))
            for (r, row) in rows.enumerated() {
                for (c, text) in row.prefix(colCount).enumerated() where !text.isEmpty {
                    engine.setInput(text, at: CellAddress(row: r, col: c))
                }
            }
            for c in 0..<min(colCount, rows.first?.count ?? 0) { bold.insert(CellAddress(row: 0, col: c)) }
        }
    }

    // MARK: Reading

    var activeCell: CellAddress { selection.anchor }
    var activeInput: String { engine.input(at: activeCell) }
    var editingText: String { draft ?? activeInput }

    func format(at a: CellAddress) -> NumberFormat {
        formats[a] ?? (a.col > 0 ? defaultNumberFormat : .general)
    }

    func displayText(at a: CellAddress) -> String {
        ValueFormatter.string(engine.value(at: a), format: format(at: a))
    }

    var referencedCells: Set<CellAddress> {
        SwiftFormulaEngine.references(in: editingText)
    }

    var stats: SelectionStats {
        var s = SelectionStats()
        for a in selection.cells {
            if let d = engine.value(at: a).number {
                s.sum += d
                s.count += 1
            }
        }
        return s
    }

    /// Format used for the status bar and inspector figures.
    var statsFormat: NumberFormat {
        format(at: activeCell) == .percent ? .general : format(at: activeCell)
    }

    var selectionIsBold: Bool { selection.cells.allSatisfy { bold.contains($0) } }

    // MARK: Selection and editing

    func select(_ a: CellAddress, extend: Bool = false) {
        let a = clamp(a)
        selection = extend ? CellRange(anchor: selection.anchor, focus: a) : CellRange(a)
        draft = nil
    }

    func move(rows dr: Int, cols dc: Int, extend: Bool) {
        if extend {
            let f = selection.focus
            selection = CellRange(anchor: selection.anchor, focus: clamp(CellAddress(row: f.row + dr, col: f.col + dc)))
        } else {
            let a = selection.anchor
            select(CellAddress(row: a.row + dr, col: a.col + dc))
        }
    }

    func selectColumn(_ col: Int) {
        selection = CellRange(anchor: CellAddress(row: 0, col: col), focus: CellAddress(row: rowCount - 1, col: col))
        draft = nil
    }

    func selectRow(_ row: Int) {
        selection = CellRange(anchor: CellAddress(row: row, col: 0), focus: CellAddress(row: row, col: colCount - 1))
        draft = nil
    }

    /// Start editing because the user typed a character on the grid.
    func beginEditing(with text: String) {
        draft = text
        focusFormulaBarToken += 1
    }

    func commit() {
        guard let d = draft else {
            focusGridToken += 1
            return
        }
        engine.setInput(d, at: activeCell)
        draft = nil
        revision += 1
        move(rows: 1, cols: 0, extend: false)
        focusGridToken += 1
    }

    func cancelEdit() {
        draft = nil
        focusGridToken += 1
    }

    func clearSelection() {
        for a in selection.cells { engine.setInput("", at: a) }
        draft = nil
        revision += 1
    }

    // MARK: Commands

    func setFormat(_ f: NumberFormat) {
        for a in selection.cells { formats[a] = f }
        revision += 1
    }

    func toggleBold() {
        let on = !selectionIsBold
        for a in selection.cells {
            if on { bold.insert(a) } else { bold.remove(a) }
        }
        revision += 1
    }

    func autoSum() {
        let r = selection
        let target = r.maxRow + 1
        guard target < rowCount else { return flash("No room below the selection") }
        var added = 0
        for c in r.minCol...r.maxCol {
            let a = CellAddress(row: target, col: c)
            guard engine.input(at: a).isEmpty else { continue }
            let L = CellAddress.columnName(c)
            engine.setInput("=SUM(\(L)\(r.minRow + 1):\(L)\(r.maxRow + 1))", at: a)
            added += 1
        }
        selection = CellRange(anchor: CellAddress(row: target, col: r.minCol), focus: CellAddress(row: target, col: r.maxCol))
        revision += 1
        flash(added > 0 ? "Added \(added) SUM formula\(added == 1 ? "" : "s") below" : "Cells below already have values")
    }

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

    var commands: [PaletteCommand] {
        [
            PaletteCommand(name: "AutoSum selection", group: "Formulas", shortcut: "⌥=") { self.autoSum() },
            PaletteCommand(name: "Format as currency", group: "Format", shortcut: "⇧⌘4") { self.setFormat(.currency) },
            PaletteCommand(name: "Format as percent", group: "Format", shortcut: "⇧⌘5") { self.setFormat(.percent) },
            PaletteCommand(name: "Format as general number", group: "Format", shortcut: "⇧⌘0") { self.setFormat(.general) },
            PaletteCommand(name: "Bold", group: "Format", shortcut: "⌘B") { self.toggleBold() },
            PaletteCommand(name: "Highlight negative numbers", group: "Rules", shortcut: "") { self.highlightNegatives.toggle(); self.revision += 1 },
            PaletteCommand(name: "Toggle inspector", group: "View", shortcut: "⌥⌘I") { self.isInspectorOpen.toggle() },
            PaletteCommand(name: "Clear contents", group: "Edit", shortcut: "⌫") { self.clearSelection() },
            PaletteCommand(name: "Insert chart", group: "Insert", shortcut: "") { self.planned("Charts") },
            PaletteCommand(name: "Create pivot table", group: "Insert", shortcut: "") { self.planned("Pivot tables") },
            PaletteCommand(name: "Freeze top row", group: "View", shortcut: "") { self.planned("Freeze panes") },
            PaletteCommand(name: "Sort ascending", group: "Data", shortcut: "") { self.planned("Sorting") },
        ]
    }

    // MARK: Private

    private func clamp(_ a: CellAddress) -> CellAddress {
        CellAddress(row: min(max(a.row, 0), rowCount - 1), col: min(max(a.col, 0), colCount - 1))
    }

    private func seed() {
        let header = ["Category", "Jan", "Feb", "Mar", "Q1 total", "Budget", "Variance"]
        for (c, h) in header.enumerated() { engine.setInput(h, at: CellAddress(row: 0, col: c)) }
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
            let r = i + 1, n = r + 1
            engine.setInput(d.0, at: CellAddress(row: r, col: 0))
            for (j, v) in d.1.enumerated() { engine.setInput(String(v), at: CellAddress(row: r, col: j + 1)) }
            engine.setInput("=SUM(B\(n):D\(n))", at: CellAddress(row: r, col: 4))
            engine.setInput(String(d.2), at: CellAddress(row: r, col: 5))
            engine.setInput("=F\(n)-E\(n)", at: CellAddress(row: r, col: 6))
        }
        engine.setInput("Total", at: CellAddress(row: 9, col: 0))
        for c in 1...6 {
            let L = CellAddress.columnName(c)
            engine.setInput("=SUM(\(L)2:\(L)8)", at: CellAddress(row: 9, col: c))
        }
        engine.setInput("Largest overspend", at: CellAddress(row: 11, col: 0))
        engine.setInput("=MIN(G2:G8)", at: CellAddress(row: 11, col: 1))
        for c in 0..<7 {
            bold.insert(CellAddress(row: 0, col: c))
            bold.insert(CellAddress(row: 9, col: c))
        }
    }
}

enum ValueFormatter {
    private static let grouped: NumberFormatter = {
        let f = NumberFormatter()
        f.numberStyle = .decimal
        f.locale = Locale(identifier: "en_US")
        f.maximumFractionDigits = 2
        return f
    }()

    private static let whole: NumberFormatter = {
        let f = NumberFormatter()
        f.numberStyle = .decimal
        f.locale = Locale(identifier: "en_US")
        f.maximumFractionDigits = 0
        return f
    }()

    static func string(_ v: CellValue, format: NumberFormat) -> String {
        switch v {
        case .empty: return ""
        case .text(let s): return s
        case .error(let e): return e
        case .number(let d): return string(d, format: format)
        }
    }

    static func string(_ d: Double, format: NumberFormat) -> String {
        switch format {
        case .general:
            return grouped.string(from: NSNumber(value: d)) ?? String(d)
        case .currency:
            let body = whole.string(from: NSNumber(value: abs(d))) ?? String(abs(d))
            return (d < 0 ? "−$" : "$") + body
        case .percent:
            return String(format: "%.1f%%", d * 100)
        }
    }
}
