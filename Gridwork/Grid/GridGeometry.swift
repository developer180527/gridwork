import CoreGraphics

/// Positions along one axis of the grid (rows or columns), with per-line sizes.
/// Hidden lines have size 0.
struct Axis: Equatable {
    /// `offsets[i]` is where line `i` starts; the last entry is the total length.
    private(set) var offsets: [CGFloat]

    init(count: Int, defaultSize: CGFloat, sizes: [Int: CGFloat] = [:]) {
        var offsets = [CGFloat](repeating: 0, count: count + 1)
        var x: CGFloat = 0
        for i in 0..<count {
            offsets[i] = x
            x += sizes[i] ?? defaultSize
        }
        offsets[count] = x
        self.offsets = offsets
    }

    var count: Int { offsets.count - 1 }
    var total: CGFloat { offsets.last ?? 0 }

    func start(_ i: Int) -> CGFloat { offsets[min(max(i, 0), count)] }
    func end(_ i: Int) -> CGFloat { start(i + 1) }
    func size(_ i: Int) -> CGFloat { i >= 0 && i < count ? offsets[i + 1] - offsets[i] : 0 }
    func isHidden(_ i: Int) -> Bool { size(i) == 0 }

    /// The visible line at a position (positions past the end give the last line).
    func index(at position: CGFloat) -> Int {
        guard count > 0 else { return 0 }
        var lo = 0, hi = count - 1
        while lo < hi {
            let mid = (lo + hi + 1) / 2
            if offsets[mid] <= position { lo = mid } else { hi = mid - 1 }
        }
        return lo
    }

    /// Changes one line's size, shifting everything after it.
    mutating func setSize(_ i: Int, _ size: CGFloat) {
        guard i >= 0, i < count else { return }
        let delta = size - self.size(i)
        for j in (i + 1)...count { offsets[j] += delta }
    }
}

/// The grid's shape: row and column axes in points, and the frozen panes.
struct GridGeometry: Equatable {
    /// IronCalc's default 90 × 25 pixel cell draws as 118 × 32 points.
    static let columnScale: CGFloat = 118.0 / 90.0
    static let rowScale: CGFloat = 32.0 / 25.0

    var rows: Axis
    var cols: Axis
    var frozenRows: Int
    var frozenCols: Int

    /// Height of the frozen rows and width of the frozen columns, in points.
    var frozenHeight: CGFloat { rows.start(frozenRows) }
    var frozenWidth: CGFloat { cols.start(frozenCols) }

    init(layout: SheetLayout, rowCount: Int, colCount: Int) {
        var rowSizes: [Int: CGFloat] = [:]
        for r in layout.rows where r.row - 1 < rowCount {
            rowSizes[r.row - 1] = r.hidden ? 0 : CGFloat(r.height) * Self.rowScale
        }
        var colSizes: [Int: CGFloat] = [:]
        for c in layout.columns where c.first - 1 < colCount {
            for col in (c.first - 1)...min(c.last - 1, colCount - 1) {
                colSizes[col] = c.hidden ? 0 : CGFloat(c.width) * Self.columnScale
            }
        }
        rows = Axis(count: rowCount, defaultSize: CGFloat(layout.default_row_height) * Self.rowScale, sizes: rowSizes)
        cols = Axis(count: colCount, defaultSize: CGFloat(layout.default_column_width) * Self.columnScale, sizes: colSizes)
        frozenRows = min(layout.frozen_rows, rowCount)
        frozenCols = min(layout.frozen_columns, colCount)
    }
}
