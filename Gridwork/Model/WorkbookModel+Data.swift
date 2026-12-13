import Foundation
import CoreGraphics

// MARK: - Sorting

/// What the sort dialog edits: the range, whether its first row is a header, and the levels.
struct SortRequest: Equatable {
    struct Level: Equatable, Identifiable {
        let id = UUID()
        var column: Int          // zero-based sheet column
        var ascending = true
    }

    var range: CellRange
    var header: Bool
    var levels: [Level]
}

struct RegionInfo: Decodable {
    struct Area: Decodable { let sheet: Int, row: Int, column: Int, width: Int, height: Int }
    let region: Area
    let header: Bool

    var range: CellRange {
        CellRange(anchor: CellAddress(row: region.row - 1, col: region.column - 1),
                  focus: CellAddress(row: region.row + region.height - 2, col: region.column + region.width - 2))
    }
}

extension WorkbookModel {
    /// The range a sort or chart acts on: the selection, or with a single cell or whole
    /// columns selected, the block of data around the active cell. Also whether the
    /// block's first row looks like a header.
    func dataBlock() -> (range: CellRange, header: Bool)? {
        let probe: CellAddress
        switch selectionSpan {
        case .columns:
            probe = CellAddress(row: 0, col: selection.minCol)
        case .rows, .cells:
            if !selection.isSingleCell && selectionSpan == .cells {
                let guess = (try? engine.query("region", ["sheet": sheet, "row": selection.minRow + 1, "column": selection.minCol + 1], as: RegionInfo.self))
                // Use the selection itself; borrow the header guess only when it starts where the block does.
                let header = guess.map { $0.range.minRow == selection.minRow && $0.header } ?? false
                return (selection, header)
            }
            probe = activeCell
        }
        guard let info = try? engine.query("region", ["sheet": sheet, "row": probe.row + 1, "column": probe.col + 1], as: RegionInfo.self) else { return nil }
        if info.range.isSingleCell, engine.input(sheet: sheet, at: probe).isEmpty { return nil }
        return (info.range, info.header)
    }

    /// Sorts the block around the selection by the active column. One undo reverses it.
    func quickSort(ascending: Bool) {
        guard let block = dataBlock() else { return flash("Select some data to sort") }
        let column = min(max(activeCell.col, block.range.minCol), block.range.maxCol)
        sort(SortRequest(range: block.range, header: block.header, levels: [.init(column: column, ascending: ascending)]))
    }

    /// Opens the sort dialog for the block around the selection.
    func showSortDialog() {
        guard let block = dataBlock() else { return flash("Select some data to sort") }
        let column = min(max(activeCell.col, block.range.minCol), block.range.maxCol)
        sortRequest = SortRequest(range: block.range, header: block.header, levels: [.init(column: column)])
    }

    func sort(_ request: SortRequest) {
        let keys = request.levels.map { ["column": $0.column + 1, "ascending": $0.ascending] as [String: Any] }
        // The selection stays where it was, so the view does not jump.
        guard perform("sort", ["area": area(request.range), "keys": keys, "header": request.header]) else { return }
        let names = request.levels.map { sortColumnTitle($0.column, in: request) }.joined(separator: ", then ")
        flash("Sorted by \(names)")
    }

    /// "Revenue" when the range has a header, otherwise "Column C".
    func sortColumnTitle(_ column: Int, in request: SortRequest) -> String {
        if request.header {
            let text = engine.input(sheet: sheet, at: CellAddress(row: request.range.minRow, col: column))
            if !text.isEmpty { return text }
        }
        return "Column \(CellAddress.columnName(column))"
    }
}

extension CellRange {
    var focusCorner: CellAddress { CellAddress(row: maxRow, col: maxCol) }
    var originCorner: CellAddress { CellAddress(row: minRow, col: minCol) }
}

// MARK: - Charts

enum ChartKind: String, CaseIterable, Identifiable, Codable {
    case column, bar, line, area, pie, scatter
    var id: String { rawValue }

    var title: String {
        switch self {
        case .column: "Column"
        case .bar: "Bar"
        case .line: "Line"
        case .area: "Area"
        case .pie: "Pie"
        case .scatter: "Scatter"
        }
    }

    var symbol: String {
        switch self {
        case .column: "chart.bar"
        case .bar: "chart.bar.xaxis"
        case .line: "chart.xyaxis.line"
        case .area: "chart.line.uptrend.xyaxis"
        case .pie: "chart.pie"
        case .scatter: "chart.dots.scatter"
        }
    }
}

/// A chart floating over a sheet. Its top-left corner is anchored to a cell, so it moves
/// with that cell when rows or columns are resized.
struct ChartSpec: Identifiable, Equatable {
    var id = UUID()
    var kind: ChartKind
    var title: String
    /// The sheet's IronCalc id, which stays put when sheets are reordered.
    var sheetID: Int
    /// The data, as an A1 range on that sheet ("A1:D8").
    var range: String
    /// Each column is a series (otherwise each row).
    var seriesInColumns = true
    var showLegend = true
    var anchor: CellAddress
    var offset: CGPoint = .zero
    var size = CGSize(width: 460, height: 290)
}

/// Series read from the sheet for a chart.
struct ChartData: Decodable, Equatable {
    struct Series: Decodable, Equatable {
        let name: String
        let values: [Double?]
        let num_fmt: String
    }
    let categories: [String]
    let series: [Series]

    static let empty = ChartData(categories: [], series: [])
}

extension CellRange {
    /// Parses "B2:D9" or "B2".
    init?(a1 text: String) {
        let parts = text.uppercased().replacingOccurrences(of: "$", with: "").split(separator: ":").map(String.init)
        guard let first = parts.first, let a = CellAddress(first) else { return nil }
        if parts.count == 2, let b = CellAddress(parts[1]) {
            self.init(anchor: a, focus: b)
        } else if parts.count == 1 {
            self.init(a)
        } else {
            return nil
        }
    }
}

extension WorkbookModel {
    var currentSheetID: Int { sheets[safe: sheet]?.id ?? -1 }
    var chartsOnSheet: [ChartSpec] { charts.filter { $0.sheetID == currentSheetID } }
    var selectedChart: ChartSpec? { selectedChartID.flatMap { id in charts.first { $0.id == id } } }

    /// Charts the block around the selection, placed to its right.
    func insertChart(_ kind: ChartKind) {
        guard let block = dataBlock() else { return flash("Select the data to chart") }
        let r = block.range
        let g = geometry
        // To the right of the data, level with its top; past the visible columns if needed.
        // Charts sit in the scrolling part of the sheet, never under frozen rows or columns.
        let anchor = CellAddress(row: max(r.minRow, g.frozenRows), col: max(min(r.maxCol + 1, g.cols.count - 1), g.frozenCols))
        var spec = ChartSpec(kind: kind, title: sheets[safe: sheet]?.name ?? "Chart",
                             sheetID: currentSheetID, range: r.name, anchor: anchor, offset: CGPoint(x: 16, y: 0))
        // Wide data reads better as one series per row.
        if r.maxCol - r.minCol > 2 * (r.maxRow - r.minRow) + 1 { spec.seriesInColumns = false }
        if kind == .pie { spec.size = CGSize(width: 360, height: 300) }
        charts.append(spec)
        selectChart(spec.id)
        chartToReveal = spec.id
        flash("\(kind.title) chart of \(r.name)")
    }

    func selectChart(_ id: UUID?) {
        selectedChartID = id
        if id != nil {
            draft = nil
            inspectorTab = .chart
        } else if inspectorTab == .chart {
            inspectorTab = .cell
        }
    }

    func updateChart(_ id: UUID, _ change: (inout ChartSpec) -> Void) {
        guard let i = charts.firstIndex(where: { $0.id == id }) else { return }
        change(&charts[i])
        chartDataCache[id] = nil
    }

    func deleteChart(_ id: UUID) {
        charts.removeAll { $0.id == id }
        chartDataCache[id] = nil
        if selectedChartID == id { selectChart(nil) }
    }

    /// The chart's frame in sheet coordinates (points from the top-left of cell A1).
    func chartFrame(_ spec: ChartSpec) -> CGRect {
        let g = geometry
        let col = min(spec.anchor.col, g.cols.count - 1), row = min(spec.anchor.row, g.rows.count - 1)
        return CGRect(x: g.cols.start(col) + spec.offset.x, y: g.rows.start(row) + spec.offset.y,
                      width: spec.size.width, height: spec.size.height)
    }

    /// Moves and sizes a chart to a frame in sheet coordinates, re-anchoring it to the cell under its corner.
    func setChartFrame(_ id: UUID, _ frame: CGRect) {
        let g = geometry
        let x = max(g.frozenWidth, frame.minX), y = max(g.frozenHeight, frame.minY)
        let col = g.cols.index(at: x), row = g.rows.index(at: y)
        updateChart(id) {
            $0.anchor = CellAddress(row: row, col: col)
            $0.offset = CGPoint(x: x - g.cols.start(col), y: y - g.rows.start(row))
            $0.size = CGSize(width: max(160, frame.width), height: max(120, frame.height))
        }
    }

    /// Drops charts whose sheet was deleted.
    func pruneCharts() {
        let ids = Set(sheets.map(\.id))
        charts.removeAll { !ids.contains($0.sheetID) }
        if let id = selectedChartID, !charts.contains(where: { $0.id == id }) { selectChart(nil) }
    }

    func chartData(_ spec: ChartSpec) -> ChartData {
        if let cached = chartDataCache[spec.id], cached.revision == revision { return cached.data }
        guard let r = CellRange(a1: spec.range), let index = sheets.firstIndex(where: { $0.id == spec.sheetID }) else { return .empty }
        var args = area(r)
        args["sheet"] = index
        let data = (try? engine.query("chart_data", ["area": args, "by_columns": spec.seriesInColumns], as: ChartData.self)) ?? .empty
        chartDataCache[spec.id] = (revision, data)
        return data
    }

    /// The cells the selected chart reads, outlined on the grid.
    var chartRangeHighlight: CellRange? {
        guard let spec = selectedChart, spec.sheetID == currentSheetID else { return nil }
        return CellRange(a1: spec.range)
    }
}
