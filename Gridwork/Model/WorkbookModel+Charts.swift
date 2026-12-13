import Foundation
import CoreGraphics
import SwiftUI

// MARK: - Charts (engine/src/charts.rs)

enum ChartKind: String, CaseIterable, Identifiable, Codable {
    case column, bar, line, area, pie, doughnut, scatter
    var id: String { rawValue }

    var title: String {
        switch self {
        case .column: "Column"
        case .bar: "Bar"
        case .line: "Line"
        case .area: "Area"
        case .pie: "Pie"
        case .doughnut: "Doughnut"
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
        case .doughnut: "circle.dashed"
        case .scatter: "chart.dots.scatter"
        }
    }

    var hasAxes: Bool { self != .pie && self != .doughnut }
    /// Series can sit side by side, stack, or stack to 100%.
    var stacks: Bool { self == .column || self == .bar || self == .line || self == .area }
}

enum ChartGrouping: String, CaseIterable, Identifiable, Codable {
    case standard, stacked, percent
    var id: String { rawValue }

    func title(for kind: ChartKind) -> String {
        switch self {
        case .standard: kind == .column || kind == .bar ? "Side by Side" : "Overlap"
        case .stacked: "Stacked"
        case .percent: "100%"
        }
    }
}

enum ChartLegend: String, CaseIterable, Identifiable, Codable {
    case none, right, bottom, top, left
    var id: String { rawValue }
    var title: String { self == .none ? "None" : rawValue.capitalized }
}

/// A chart corner: a cell (0-based) and an offset into it in EMU, as in the file.
struct ChartMarker: Codable, Equatable {
    var col: Int
    var row: Int
    var dx: Int
    var dy: Int

    var json: [String: Any] { ["col": col, "row": row, "dx": dx, "dy": dy] }
}

struct ChartSeriesSpec: Decodable, Equatable {
    let name_ref: String
    let name: String
    let categories: String
    let values: String
    let color: String?
}

/// A chart on the sheet, as the engine keeps it.
struct ChartSpec: Decodable, Equatable, Identifiable {
    let id: Int
    let kind: ChartKind
    let grouping: ChartGrouping
    let title: String
    let series: [ChartSeriesSpec]
    let legend: ChartLegend
    let x_title: String
    let y_title: String
    let labels: Bool
    let smooth: Bool
    let gridlines: Bool
    let from: ChartMarker
    let to: ChartMarker
    /// The block the series come from ("Sheet1!$A$1:$C$9"), if they still match one.
    let range: String
    let by_columns: Bool

    /// The data range as typed: no `$`, and no sheet name when it is this one's.
    func rangeText(onSheet name: String) -> String {
        guard !range.isEmpty else { return "" }
        let (sheet, cells) = ChartSpec.split(range)
        let plain = cells.replacingOccurrences(of: "$", with: "")
        guard let sheet, sheet.caseInsensitiveCompare(name) != .orderedSame else { return plain }
        return range.replacingOccurrences(of: "$", with: "")
    }

    /// "Sheet1!$A$1:$B$2" → ("Sheet1", "$A$1:$B$2"); quotes removed.
    static func split(_ ref: String) -> (String?, String) {
        guard let bang = ref.lastIndex(of: "!") else { return (nil, ref) }
        var name = String(ref[..<bang])
        if name.hasPrefix("'"), name.hasSuffix("'"), name.count >= 2 {
            name = String(name.dropFirst().dropLast()).replacingOccurrences(of: "''", with: "'")
        }
        return (name, String(ref[ref.index(after: bang)...]))
    }
}

/// What a chart shows, read from its cells.
struct ChartData: Decodable, Equatable {
    struct Series: Decodable, Equatable {
        let name: String
        let values: [Double?]
        let xs: [Double?]
        let num_fmt: String
        let color: String?
    }
    let categories: [String]
    let series: [Series]

    static let empty = ChartData(categories: [], series: [])
}

/// Colors for series without their own; the engine writes the same into files.
enum ChartPalette {
    static let hex = ["#4E79A7", "#F28E2B", "#E15759", "#76B7B2", "#59A14F", "#EDC948", "#B07AA1", "#FF9DA7", "#9C755F", "#BAB0AC"]

    static func color(_ i: Int) -> Color {
        Color(uiColor: UIColor(hex: hex[i % hex.count]) ?? .systemBlue)
    }

    static func color(_ i: Int, custom: String?) -> Color {
        if let custom, let c = UIColor(hex: custom) { return Color(uiColor: c) }
        return color(i)
    }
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
    /// EMU in one of Excel's pixels.
    private static let emuPerPixel: CGFloat = 9525

    var chartsOnSheet: [ChartSpec] { layout.charts }
    var selectedChart: ChartSpec? { selectedChartID.flatMap { id in layout.charts.first { $0.id == id } } }

    // MARK: Placing

    /// The chart's frame in sheet coordinates (points from the top-left of cell A1).
    func chartFrame(_ spec: ChartSpec) -> CGRect {
        let a = point(of: spec.from), b = point(of: spec.to)
        return CGRect(x: a.x, y: a.y, width: max(40, b.x - a.x), height: max(30, b.y - a.y))
    }

    private func point(of m: ChartMarker) -> CGPoint {
        let g = geometry
        let col = min(max(0, m.col), g.cols.count - 1), row = min(max(0, m.row), g.rows.count - 1)
        return CGPoint(x: g.cols.start(col) + CGFloat(m.dx) / Self.emuPerPixel * GridGeometry.columnScale,
                       y: g.rows.start(row) + CGFloat(m.dy) / Self.emuPerPixel * GridGeometry.rowScale)
    }

    private func marker(at p: CGPoint) -> ChartMarker {
        let g = geometry
        let col = g.cols.index(at: max(0, p.x)), row = g.rows.index(at: max(0, p.y))
        let dx = (p.x - g.cols.start(col)) / GridGeometry.columnScale * Self.emuPerPixel
        let dy = (p.y - g.rows.start(row)) / GridGeometry.rowScale * Self.emuPerPixel
        return ChartMarker(col: col, row: row, dx: max(0, Int(dx.rounded())), dy: max(0, Int(dy.rounded())))
    }

    private func corners(_ frame: CGRect) -> [String: Any] {
        ["from": marker(at: frame.origin).json, "to": marker(at: CGPoint(x: frame.maxX, y: frame.maxY)).json]
    }

    /// Moves and sizes a chart to a frame in sheet coordinates. One undo step.
    func setChartFrame(_ id: Int, _ frame: CGRect) {
        let g = geometry
        var f = frame
        // Charts sit in the scrolling part of the sheet, never under frozen rows or columns.
        f.origin = CGPoint(x: max(g.frozenWidth, f.minX), y: max(g.frozenHeight, f.minY))
        f.size = CGSize(width: max(160, frame.width), height: max(120, frame.height))
        var args = corners(f)
        args["id"] = id
        perform("chart_place", args)
    }

    // MARK: Making and changing

    /// Charts the block around the selection, placed to its right.
    func insertChart(_ kind: ChartKind) {
        guard let block = dataBlock() else { return flash("Select the data to chart") }
        let r = block.range
        let g = geometry
        let anchor = CellAddress(row: max(r.minRow, g.frozenRows), col: max(min(r.maxCol + 1, g.cols.count - 1), g.frozenCols))
        let size = kind.hasAxes ? CGSize(width: 480, height: 300) : CGSize(width: 400, height: 300)
        let frame = CGRect(origin: CGPoint(x: g.cols.start(anchor.col) + 16, y: g.rows.start(anchor.row)), size: size)
        var args = corners(frame)
        args["area"] = area(r)
        args["kind"] = kind.rawValue
        guard let id = performQuery("chart_create", args, as: Int.self) else { return }
        selectChart(id)
        chartToReveal = id
        flash("\(kind.title) chart of \(r.name)")
    }

    func selectChart(_ id: Int?) {
        selectedChartID = id
        if id != nil {
            draft = nil
            inspectorTab = .chart
        } else if inspectorTab == .chart {
            inspectorTab = .cell
        }
    }

    /// Changes a chart: keys as in engine/src/charts.rs `Changes`. One undo step.
    @discardableResult
    func updateChart(_ id: Int, _ changes: [String: Any]) -> Bool {
        chartDataCache[id] = nil
        return perform("chart_update", ["id": id, "changes": changes])
    }

    func deleteChart(_ id: Int) {
        if selectedChartID == id { selectChart(nil) }
        chartDataCache[id] = nil
        perform("chart_delete", ["id": id])
    }

    func duplicateChart(_ id: Int) {
        guard let copy = performQuery("chart_duplicate", ["id": id], as: Int.self) else { return }
        selectChart(copy)
        chartToReveal = copy
    }

    /// Puts a selected chart down when it is gone (another sheet, undone, deleted).
    func dropMissingChartSelection() {
        if let id = selectedChartID, !layout.charts.contains(where: { $0.id == id }) { selectChart(nil) }
    }

    // MARK: Reading

    /// The chart's data as the user would type it: "A1:G8", or its first series' values.
    func chartRangeLabel(_ spec: ChartSpec) -> String {
        let here = sheets[safe: sheet]?.name ?? ""
        if !spec.range.isEmpty { return spec.rangeText(onSheet: here) }
        guard let first = spec.series.first?.values else { return "" }
        let (name, cells) = ChartSpec.split(first)
        let plain = cells.replacingOccurrences(of: "$", with: "")
        return name == nil || name!.caseInsensitiveCompare(here) == .orderedSame ? plain : "\(name!)!\(plain)"
    }

    func chartData(_ spec: ChartSpec) -> ChartData {
        if let cached = chartDataCache[spec.id], cached.revision == revision { return cached.data }
        let data = (try? engine.query("chart_values", ["id": spec.id], as: ChartData.self)) ?? .empty
        chartDataCache[spec.id] = (revision, data)
        return data
    }

    /// The cells the selected chart reads, outlined on the grid.
    var chartRangeHighlight: CellRange? {
        guard let spec = selectedChart else { return nil }
        let here = sheets[safe: sheet]?.name ?? ""
        var refs = spec.series.flatMap { [$0.name_ref, $0.categories, $0.values] }.filter { !$0.isEmpty && !$0.hasPrefix("{") }
        if !spec.range.isEmpty { refs = [spec.range] }
        var box: CellRange?
        for ref in refs {
            let (name, cells) = ChartSpec.split(ref)
            guard name == nil || name!.caseInsensitiveCompare(here) == .orderedSame, let r = CellRange(a1: cells) else { continue }
            box = box.map { CellRange(anchor: CellAddress(row: min($0.minRow, r.minRow), col: min($0.minCol, r.minCol)),
                                      focus: CellAddress(row: max($0.maxRow, r.maxRow), col: max($0.maxCol, r.maxCol))) } ?? r
        }
        return box
    }
}
