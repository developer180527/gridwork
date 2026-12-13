import CoreGraphics

enum GridMetrics {
    static let rowHeaderWidth: CGFloat = 48
    static let colHeaderHeight: CGFloat = 30
}

/// Where things are on screen for one scroll position. The grid has up to four panes:
/// the scrolling cells, the frozen rows (top), the frozen columns (left) and their
/// corner. Frozen lines don't move with the scroll offset.
///
/// All rects and points here are in viewport coordinates (0,0 = top-left of the grid view).
struct GridViewport {
    let geometry: GridGeometry
    let offset: CGPoint
    let size: CGSize

    struct Pane {
        let rows: ClosedRange<Int>
        let cols: ClosedRange<Int>
        let clip: CGRect
    }

    var hx: CGFloat { GridMetrics.rowHeaderWidth }
    var hy: CGFloat { GridMetrics.colHeaderHeight }
    /// Left edge of the scrolling columns.
    var scrollLeft: CGFloat { hx + geometry.frozenWidth }
    /// Top edge of the scrolling rows.
    var scrollTop: CGFloat { hy + geometry.frozenHeight }

    func x(_ col: Int) -> CGFloat {
        hx + geometry.cols.start(col) - (col < geometry.frozenCols ? 0 : offset.x)
    }

    func y(_ row: Int) -> CGFloat {
        hy + geometry.rows.start(row) - (row < geometry.frozenRows ? 0 : offset.y)
    }

    func rect(_ a: CellAddress) -> CGRect {
        CGRect(x: x(a.col), y: y(a.row), width: geometry.cols.size(a.col), height: geometry.rows.size(a.row))
    }

    /// The range's rect, assuming it lies within one pane.
    func rect(_ r: CellRange) -> CGRect {
        let tl = CGPoint(x: x(r.minCol), y: y(r.minRow))
        let br = CGPoint(x: x(r.maxCol) + geometry.cols.size(r.maxCol), y: y(r.maxRow) + geometry.rows.size(r.maxRow))
        return CGRect(x: tl.x, y: tl.y, width: br.x - tl.x, height: br.y - tl.y)
    }

    func col(atX px: CGFloat) -> Int {
        if px < scrollLeft { return geometry.cols.index(at: px - hx) }
        return max(geometry.frozenCols, geometry.cols.index(at: px - hx + offset.x))
    }

    func row(atY py: CGFloat) -> Int {
        if py < scrollTop { return geometry.rows.index(at: py - hy) }
        return max(geometry.frozenRows, geometry.rows.index(at: py - hy + offset.y))
    }

    /// The cell under a point; nil over the headers.
    func cell(at p: CGPoint) -> CellAddress? {
        guard p.x >= hx, p.y >= hy, geometry.rows.count > 0, geometry.cols.count > 0 else { return nil }
        return CellAddress(row: row(atY: p.y), col: col(atX: p.x))
    }

    /// Like `cell(at:)` but clamps points over the headers or outside onto the nearest cell (for drags).
    func nearestCell(to p: CGPoint) -> CellAddress {
        CellAddress(row: row(atY: max(p.y, hy)), col: col(atX: max(p.x, hx)))
    }

    var scrollRows: ClosedRange<Int>? {
        let first = max(geometry.frozenRows, geometry.rows.index(at: scrollTop - hy + offset.y))
        let last = geometry.rows.index(at: size.height - hy + offset.y)
        return first <= last && geometry.frozenRows < geometry.rows.count ? first...last : nil
    }

    var scrollCols: ClosedRange<Int>? {
        let first = max(geometry.frozenCols, geometry.cols.index(at: scrollLeft - hx + offset.x))
        let last = geometry.cols.index(at: size.width - hx + offset.x)
        return first <= last && geometry.frozenCols < geometry.cols.count ? first...last : nil
    }

    var frozenRowRange: ClosedRange<Int>? { geometry.frozenRows > 0 ? 0...(geometry.frozenRows - 1) : nil }
    var frozenColRange: ClosedRange<Int>? { geometry.frozenCols > 0 ? 0...(geometry.frozenCols - 1) : nil }

    /// Rows and columns on screen, frozen first.
    var visibleRows: [ClosedRange<Int>] { [frozenRowRange, scrollRows].compactMap { $0 } }
    var visibleCols: [ClosedRange<Int>] { [frozenColRange, scrollCols].compactMap { $0 } }

    /// Panes in drawing order: scrolling cells first, the frozen corner last.
    var panes: [Pane] {
        var out: [Pane] = []
        let right = size.width, bottom = size.height
        if let r = scrollRows, let c = scrollCols {
            out.append(Pane(rows: r, cols: c, clip: CGRect(x: scrollLeft, y: scrollTop, width: right - scrollLeft, height: bottom - scrollTop)))
        }
        if let r = frozenRowRange, let c = scrollCols {
            out.append(Pane(rows: r, cols: c, clip: CGRect(x: scrollLeft, y: hy, width: right - scrollLeft, height: scrollTop - hy)))
        }
        if let r = scrollRows, let c = frozenColRange {
            out.append(Pane(rows: r, cols: c, clip: CGRect(x: hx, y: scrollTop, width: scrollLeft - hx, height: bottom - scrollTop)))
        }
        if let r = frozenRowRange, let c = frozenColRange {
            out.append(Pane(rows: r, cols: c, clip: CGRect(x: hx, y: hy, width: scrollLeft - hx, height: scrollTop - hy)))
        }
        return out
    }

    /// A header edge near a point: dragging it resizes that column or row.
    enum Edge: Equatable { case column(Int), row(Int) }

    func headerEdge(at p: CGPoint, tolerance: CGFloat = 6) -> Edge? {
        if p.y < hy, p.x > hx {
            let c = col(atX: p.x)
            if x(c) + geometry.cols.size(c) - p.x < tolerance { return .column(c) }
            if p.x - x(c) < tolerance, c > 0 {
                var prev = c - 1
                while prev > 0, geometry.cols.isHidden(prev) { prev -= 1 }
                return .column(prev)
            }
        } else if p.x < hx, p.y > hy {
            let r = row(atY: p.y)
            if y(r) + geometry.rows.size(r) - p.y < tolerance { return .row(r) }
            if p.y - y(r) < tolerance, r > 0 {
                var prev = r - 1
                while prev > 0, geometry.rows.isHidden(prev) { prev -= 1 }
                return .row(prev)
            }
        }
        return nil
    }

    /// The fill handle: a small square on the selection's bottom-right corner.
    func fillHandleRect(for selection: CellRange) -> CGRect {
        let r = rect(CellAddress(row: selection.maxRow, col: selection.maxCol))
        return CGRect(x: r.maxX - 4, y: r.maxY - 4, width: 8, height: 8)
    }
}

extension GridViewport {
    /// The filter button in a header cell: a small square at its right edge.
    func filterButtonRect(_ cell: CellAddress) -> CGRect {
        let r = rect(cell)
        let side = max(0, min(22, r.height - 6, r.width - 6))
        return CGRect(x: r.maxX - side - 3, y: r.midY - side / 2, width: side, height: side)
    }
}

extension GridViewport {
    /// A list's dropdown button: just right of its cell, as tall as the cell.
    func listButtonRect(_ cell: CellAddress) -> CGRect {
        let r = rect(cell)
        let h = min(max(r.height, 20), 30)
        return CGRect(x: r.maxX + 1, y: r.minY, width: 22, height: h)
    }
}
