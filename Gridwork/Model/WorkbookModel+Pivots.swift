import Foundation

// MARK: - Engine types (engine/src/pivots.rs)

/// A pivot table's place on its sheet, from the layout. `range` is 1-based.
struct PivotSpot: Decodable, Equatable, Identifiable {
    struct Bounds: Decodable, Equatable { let r1: Int, c1: Int, r2: Int, c2: Int }
    let id: Int
    let name: String
    let range: Bounds
    /// No fields yet: the range is where its placeholder goes.
    let empty: Bool

    /// Zero-based, as the grid counts.
    var cells: CellRange {
        CellRange(anchor: CellAddress(row: range.r1 - 1, col: range.c1 - 1), focus: CellAddress(row: range.r2 - 1, col: range.c2 - 1))
    }
}

enum PivotSummary: String, Codable, CaseIterable, Identifiable {
    case sum, count, average, max, min
    var id: String { rawValue }
    var title: String {
        switch self {
        case .sum: "Sum"
        case .count: "Count"
        case .average: "Average"
        case .max: "Max"
        case .min: "Min"
        }
    }
}

struct PivotValueField: Codable, Equatable, Hashable {
    var field: String
    var summary: PivotSummary
    /// Empty: "Sum of Sales".
    var name: String

    var caption: String { name.isEmpty ? "\(summary.title) of \(field)" : name }
    var json: [String: Any] { ["field": field, "summary": summary.rawValue, "name": name] }
}

/// Where a field sits in a pivot table.
enum PivotArea: String, CaseIterable, Identifiable {
    case filters = "Filters", columns = "Columns", rows = "Rows", values = "Values"
    var id: String { rawValue }
    var key: String { rawValue.lowercased() }
    var symbol: String {
        switch self {
        case .filters: "line.3.horizontal.decrease"
        case .columns: "rectangle.split.3x1"
        case .rows: "rectangle.split.1x2"
        case .values: "sum"
        }
    }
}

struct PivotDefinition: Decodable, Equatable {
    let id: Int
    let name: String
    let source: String
    let rows: [String]
    let columns: [String]
    let values: [PivotValueField]
    let filters: [String]
    let hidden: [String: [String]]
    let grand_row: Bool
    let grand_column: Bool
    let subtotals: Bool

    func fields(in area: PivotArea) -> [String] {
        switch area {
        case .rows: rows
        case .columns: columns
        case .filters: filters
        case .values: values.map(\.field)
        }
    }

    /// The area a field is in, other than values.
    func area(of field: String) -> PivotArea? {
        if rows.contains(field) { return .rows }
        if columns.contains(field) { return .columns }
        if filters.contains(field) { return .filters }
        return nil
    }

    func uses(_ field: String) -> Bool { area(of: field) != nil || values.contains { $0.field == field } }
}

struct PivotSourceField: Decodable, Equatable, Identifiable {
    let name: String
    let items: [String]
    let numeric: Bool
    var id: String { name }
}

struct PivotInfo: Decodable, Equatable {
    let pivot: PivotDefinition
    let fields: [PivotSourceField]
    let problem: String?
    /// The data, as "Sheet1!A1:D90" or a table's name.
    let source: String

    static let empty = PivotInfo(
        pivot: PivotDefinition(id: 0, name: "", source: "", rows: [], columns: [], values: [], filters: [], hidden: [:], grand_row: true, grand_column: true, subtotals: true),
        fields: [], problem: nil, source: "")
}

// MARK: - Model

extension WorkbookModel {
    /// The pivot table the active cell is in.
    var activePivot: PivotSpot? {
        layout.pivots.first { $0.cells.contains(activeCell) }
    }

    /// Makes a pivot table of the data around the selection on a new sheet, ready for fields.
    func createPivot() {
        let s = selection
        guard let made = performQuery("pivot_create", ["area": area(s)], as: CreatedPivot.self) else { return }
        selectSheet(made.sheet)
        select(CellAddress(row: 2, col: 0))
        inspectorTab = .pivot
        isInspectorOpen = true
        flash("Pick fields for the pivot table")
    }

    private struct CreatedPivot: Decodable { let id: Int, sheet: Int }

    func pivotInfo(_ id: Int) -> PivotInfo {
        if let cached = pivotInfoCache[id], cached.revision == revision { return cached.info }
        let info = (try? engine.query("pivot_info", ["id": id], as: PivotInfo.self)) ?? .empty
        pivotInfoCache[id] = (revision, info)
        return info
    }

    /// Changes a pivot table and writes it again: keys as in pivots.rs `Changes`. One undo step.
    @discardableResult
    func updatePivot(_ id: Int, _ changes: [String: Any]) -> Bool {
        pivotInfoCache[id] = nil
        return perform("pivot_update", ["id": id, "changes": changes])
    }

    /// Puts a field in an area (taking it out of the others, except values), at the end.
    func addPivotField(_ id: Int, _ field: String, to area: PivotArea) {
        let p = pivotInfo(id).pivot
        var rows = p.rows.filter { $0 != field }, columns = p.columns.filter { $0 != field }, filters = p.filters.filter { $0 != field }
        var values = p.values
        switch area {
        case .rows: rows.append(field)
        case .columns: columns.append(field)
        case .filters: filters.append(field)
        case .values:
            let numeric = pivotInfo(id).fields.first { $0.name == field }?.numeric ?? true
            values.append(PivotValueField(field: field, summary: numeric ? .sum : .count, name: ""))
        }
        updatePivot(id, ["rows": rows, "columns": columns, "filters": filters, "values": values.map(\.json)])
    }

    /// Takes a field out of an area (for values, the one at `index`).
    func removePivotField(_ id: Int, _ field: String, from area: PivotArea, index: Int? = nil) {
        let p = pivotInfo(id).pivot
        switch area {
        case .rows: updatePivot(id, ["rows": p.rows.filter { $0 != field }])
        case .columns: updatePivot(id, ["columns": p.columns.filter { $0 != field }])
        case .filters: updatePivot(id, ["filters": p.filters.filter { $0 != field }])
        case .values:
            var values = p.values
            if let index, values.indices.contains(index) { values.remove(at: index) } else { values.removeAll { $0.field == field } }
            updatePivot(id, ["values": values.map(\.json)])
        }
    }

    /// Adds a field where it fits: numbers to values, the rest to rows. Checked off, it leaves.
    func togglePivotField(_ id: Int, _ field: PivotSourceField) {
        let p = pivotInfo(id).pivot
        if p.uses(field.name) {
            var changes: [String: Any] = [:]
            if p.rows.contains(field.name) { changes["rows"] = p.rows.filter { $0 != field.name } }
            if p.columns.contains(field.name) { changes["columns"] = p.columns.filter { $0 != field.name } }
            if p.filters.contains(field.name) { changes["filters"] = p.filters.filter { $0 != field.name } }
            if p.values.contains(where: { $0.field == field.name }) { changes["values"] = p.values.filter { $0.field != field.name }.map(\.json) }
            updatePivot(id, changes)
        } else {
            addPivotField(id, field.name, to: field.numeric ? .values : .rows)
        }
    }

    /// Moves a field up or down within its area.
    func movePivotField(_ id: Int, in area: PivotArea, from: Int, by delta: Int) {
        let p = pivotInfo(id).pivot
        let to = from + delta
        switch area {
        case .values:
            var v = p.values
            guard v.indices.contains(from), v.indices.contains(to) else { return }
            v.swapAt(from, to)
            updatePivot(id, ["values": v.map(\.json)])
        default:
            var list = p.fields(in: area)
            guard list.indices.contains(from), list.indices.contains(to) else { return }
            list.swapAt(from, to)
            updatePivot(id, [area.key: list])
        }
    }

    func setPivotSummary(_ id: Int, index: Int, _ summary: PivotSummary) {
        var v = pivotInfo(id).pivot.values
        guard v.indices.contains(index) else { return }
        v[index].summary = summary
        v[index].name = ""
        updatePivot(id, ["values": v.map(\.json)])
    }

    /// Shows only the items given of a field.
    func setPivotHidden(_ id: Int, field: String, hidden: [String]) {
        var all = pivotInfo(id).pivot.hidden
        all[field] = hidden.isEmpty ? nil : hidden
        updatePivot(id, ["hidden": all])
    }

    func refreshPivots(_ id: Int? = nil) {
        var args: [String: Any] = [:]
        if let id { args["id"] = id }
        pivotInfoCache.removeAll()
        guard let result = performQuery("pivot_refresh", args, as: RefreshResult.self) else { return }
        if result.problems.isEmpty {
            flash(id == nil ? "Pivot tables refreshed" : "Pivot table refreshed")
        } else {
            flash(result.problems.joined(separator: "\n"))
        }
    }

    private struct RefreshResult: Decodable { let problems: [String] }

    func deletePivot(_ id: Int) {
        pivotInfoCache[id] = nil
        if perform("pivot_delete", ["id": id]), inspectorTab == .pivot { inspectorTab = .cell }
    }
}
