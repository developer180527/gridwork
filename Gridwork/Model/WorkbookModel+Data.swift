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
