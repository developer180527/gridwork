import Foundation

/// A zero-based cell position. `name` gives the A1-style label.
struct CellAddress: Hashable, Comparable {
    var row: Int
    var col: Int

    init(row: Int, col: Int) {
        self.row = row
        self.col = col
    }

    /// Parses "B12" or "$B$12". Returns nil for anything else.
    init?(_ text: String) {
        let chars = Array(text.uppercased().filter { $0 != "$" })
        var i = 0
        var col = 0
        while i < chars.count, let a = chars[i].asciiValue, a >= 65, a <= 90 {
            col = col * 26 + Int(a - 64)
            i += 1
        }
        guard i > 0, i < chars.count, let row = Int(String(chars[i...])), row >= 1 else { return nil }
        self.init(row: row - 1, col: col - 1)
    }

    static func < (a: CellAddress, b: CellAddress) -> Bool {
        (a.row, a.col) < (b.row, b.col)
    }

    static func columnName(_ col: Int) -> String {
        var n = col + 1
        var s = ""
        while n > 0 {
            let m = (n - 1) % 26
            s = String(Character(UnicodeScalar(UInt8(65 + m)))) + s
            n = (n - 1) / 26
        }
        return s
    }

    var name: String { Self.columnName(col) + String(row + 1) }
}

/// A rectangular selection. `anchor` is the active cell; `focus` is the far corner.
struct CellRange: Equatable {
    var anchor: CellAddress
    var focus: CellAddress

    init(_ cell: CellAddress) {
        anchor = cell
        focus = cell
    }

    init(anchor: CellAddress, focus: CellAddress) {
        self.anchor = anchor
        self.focus = focus
    }

    var minRow: Int { min(anchor.row, focus.row) }
    var maxRow: Int { max(anchor.row, focus.row) }
    var minCol: Int { min(anchor.col, focus.col) }
    var maxCol: Int { max(anchor.col, focus.col) }
    var isSingleCell: Bool { anchor == focus }

    func contains(_ a: CellAddress) -> Bool {
        a.row >= minRow && a.row <= maxRow && a.col >= minCol && a.col <= maxCol
    }

    var cells: [CellAddress] {
        var out: [CellAddress] = []
        for r in minRow...maxRow {
            for c in minCol...maxCol { out.append(CellAddress(row: r, col: c)) }
        }
        return out
    }

    var name: String {
        isSingleCell
            ? anchor.name
            : CellAddress(row: minRow, col: minCol).name + ":" + CellAddress(row: maxRow, col: maxCol).name
    }
}
