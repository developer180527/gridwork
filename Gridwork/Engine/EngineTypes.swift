import Foundation

// Decoded replies of engine commands (engine/src/commands.rs, engine/src/render.rs).
// Row and column numbers in these types are the engine's, 1-based.

struct SheetInfo: Decodable, Equatable {
    let name: String
    /// "visible", "hidden" or "veryhidden".
    let state: String
    let id: Int
    /// "#RRGGBB", or "" for none.
    let color: String

    var isVisible: Bool { state == "visible" }
}

/// Sheet geometry. Sizes are in IronCalc pixels; `GridGeometry` converts to points.
struct SheetLayout: Decodable {
    struct RowSize: Decodable {
        let row: Int, height: Double, hidden: Bool
        init(from decoder: Decoder) throws {
            var c = try decoder.unkeyedContainer()
            row = try c.decode(Int.self)
            height = try c.decode(Double.self)
            hidden = try c.decode(Bool.self)
        }
    }

    struct ColumnSize: Decodable {
        let first: Int, last: Int, width: Double, hidden: Bool
        init(from decoder: Decoder) throws {
            var c = try decoder.unkeyedContainer()
            first = try c.decode(Int.self)
            last = try c.decode(Int.self)
            width = try c.decode(Double.self)
            hidden = try c.decode(Bool.self)
        }
    }

    struct Merge: Decodable {
        let row: Int, column: Int, width: Int, height: Int
        init(from decoder: Decoder) throws {
            var c = try decoder.unkeyedContainer()
            row = try c.decode(Int.self)
            column = try c.decode(Int.self)
            width = try c.decode(Int.self)
            height = try c.decode(Int.self)
        }

        /// The merged block as a zero-based range anchored at its top-left cell.
        var range: CellRange {
            CellRange(anchor: CellAddress(row: row - 1, col: column - 1),
                      focus: CellAddress(row: row + height - 2, col: column + width - 2))
        }
    }

    let frozen_rows: Int
    let frozen_columns: Int
    let grid_lines: Bool
    let default_row_height: Double
    let default_column_width: Double
    let default_font_size: Int
    let rows: [RowSize]
    let columns: [ColumnSize]
    let merged: [Merge]
    let max_row: Int
    let max_column: Int
    /// Tables and filter buttons on the sheet.
    let data: SheetData

    static let empty = SheetLayout()

    private init() {
        frozen_rows = 0; frozen_columns = 0; grid_lines = true
        default_row_height = 25; default_column_width = 90; default_font_size = 13
        rows = []; columns = []; merged = []; max_row = 0; max_column = 0
        data = SheetData(tables: [], filters: [])
    }
}

// MARK: Tables and filters (engine/src/tables.rs)

struct SheetData: Decodable, Equatable {
    var tables: [TableInfo]
    var filters: [FilterButtons]
}

/// A table on the sheet. `range` is [first row, first column, last row, last column], 1-based.
struct TableInfo: Decodable, Equatable, Identifiable {
    let name: String
    let range: [Int]
    let header: Bool
    let totals: Bool
    let style: String
    let banded_rows: Bool
    let banded_columns: Bool
    let first_column: Bool
    let last_column: Bool
    let buttons: Bool
    let columns: [String]

    var id: String { name }

    /// Zero-based, as the grid counts.
    var cells: CellRange {
        CellRange(anchor: CellAddress(row: range[0] - 1, col: range[1] - 1), focus: CellAddress(row: range[2] - 1, col: range[3] - 1))
    }
}

/// A row of filter buttons: a table's header or a filtered range's first row (1-based).
struct FilterButtons: Decodable, Equatable {
    let row: Int
    let c1: Int
    let c2: Int
    /// Columns with a filter set.
    let active: [Int]
    /// The rows the filter looks at.
    let rows: [Int]

    var dataRows: ClosedRange<Int> { (rows[0] - 1)...max(rows[0] - 1, rows[1] - 1) }
    var headerRow: Int { row - 1 }
    var columns: ClosedRange<Int> { (c1 - 1)...(c2 - 1) }
    func isActive(_ col: Int) -> Bool { active.contains(col + 1) }
}

/// How a column is filtered.
enum FilterCriteria: Codable, Equatable {
    case values([String], blanks: Bool)
    case condition(FilterCondition, second: FilterCondition?, and: Bool)
    /// From a file: a kind of filter Gridwork keeps but can't edit.
    case kept

    private enum Keys: String, CodingKey { case kind, values, blanks, first, second, and, xml }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .kind) {
        case "values":
            self = .values(try c.decode([String].self, forKey: .values), blanks: try c.decodeIfPresent(Bool.self, forKey: .blanks) ?? false)
        case "condition":
            self = .condition(try c.decode(FilterCondition.self, forKey: .first),
                              second: try c.decodeIfPresent(FilterCondition.self, forKey: .second),
                              and: try c.decodeIfPresent(Bool.self, forKey: .and) ?? false)
        default:
            self = .kept
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .values(let values, let blanks):
            try c.encode("values", forKey: .kind)
            try c.encode(values, forKey: .values)
            try c.encode(blanks, forKey: .blanks)
        case .condition(let first, let second, let and):
            try c.encode("condition", forKey: .kind)
            try c.encode(first, forKey: .first)
            try c.encodeIfPresent(second, forKey: .second)
            try c.encode(and, forKey: .and)
        case .kept:
            try c.encode("kept", forKey: .kind)
        }
    }

    /// As the engine's JSON arguments take it.
    var json: [String: Any] {
        guard let data = try? JSONEncoder().encode(self),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [:] }
        return object
    }
}

struct FilterCondition: Codable, Equatable {
    enum Op: String, Codable, CaseIterable, Identifiable {
        case equal, not_equal, greater, greater_or_equal, less, less_or_equal, begins, ends, contains, not_contains
        var id: String { rawValue }
        var title: String {
            switch self {
            case .equal: "equals"
            case .not_equal: "does not equal"
            case .greater: "is greater than"
            case .greater_or_equal: "is at least"
            case .less: "is less than"
            case .less_or_equal: "is at most"
            case .begins: "begins with"
            case .ends: "ends with"
            case .contains: "contains"
            case .not_contains: "does not contain"
            }
        }
    }
    var op: Op
    var value: String
}

/// What a column's filter menu shows.
struct FilterMenuData: Decodable {
    struct Value: Decodable, Identifiable {
        let text: String
        let count: Int
        var id: String { text.lowercased() }
    }
    let name: String
    let values: [Value]
    let blanks: Int
    /// Mostly numbers: offer number conditions first.
    let numbers: Bool
    let criteria: FilterCriteria?
}

struct RenderBorder: Decodable, Equatable {
    /// "thin", "medium", "thick", "double", "dotted", …
    let s: String
    let c: String
}

/// A cell style as the grid draws it (short keys, as sent by render.rs).
struct RenderStyle: Decodable {
    let b: Bool?, i: Bool?, u: Bool?, x: Bool?
    let sz: Int
    let fc: String?, bg: String?
    let h: String?, v: String?
    let w: Bool?
    let bt: RenderBorder?, br: RenderBorder?, bb: RenderBorder?, bl: RenderBorder?
}

struct RenderCell: Decodable {
    struct Bar: Decodable {
        let v: Double, axis: Double, pc: String, nc: String, g: Bool
    }

    struct Icon: Decodable {
        let name: String?
        let c: String
    }

    enum Kind: Int, Decodable {
        case empty = 0, number, text, boolean, error
    }

    let r: Int, c: Int
    let t: String?
    let k: Kind
    let n: Double?
    let s: Int
    let tc: String?
    let l: Bool?
    let bar: Bar?
    let icon: Icon?
    let hide: Bool?

    var text: String { t ?? "" }
    var isLink: Bool { l ?? false }
}

/// The drawn contents of a block of cells.
struct RenderBlock {
    let sheet: Int
    let revision: Int
    let rows: ClosedRange<Int>
    let cols: ClosedRange<Int>
    let cells: [CellAddress: RenderCell]
    let styles: [RenderStyle]

    func covers(rows r: ClosedRange<Int>, cols c: ClosedRange<Int>) -> Bool {
        rows.contains(r.lowerBound) && rows.contains(r.upperBound) && cols.contains(c.lowerBound) && cols.contains(c.upperBound)
    }

    func style(of cell: RenderCell) -> RenderStyle? {
        styles.indices.contains(cell.s) ? styles[cell.s] : nil
    }
}

/// The active cell's style, for the inspector.
struct CellStyleInfo: Decodable, Equatable {
    var bold = false
    var italic = false
    var underline = false
    var strike = false
    var size = 13
    var font_color = ""
    var fill = ""
    var num_fmt = "general"
    var horizontal = "general"
    var vertical = "bottom"
    var wrap = false
}

struct ConditionalRule: Decodable, Identifiable {
    let index: Int
    let range: String
    let priority: Int
    let kind: String
    var id: Int { index }
}

struct DefinedName: Decodable, Identifiable {
    let name: String
    /// Sheet index for a sheet-local name; nil for a workbook-wide name.
    let scope: Int?
    let formula: String
    var id: String { "\(name)|\(scope.map(String.init) ?? "")" }
}

struct CellLink: Decodable, Equatable {
    /// "External" (a URL, mailto: or file) or "Internal" (a place in this workbook).
    let type: String
    let target: String?
    let location: String?
    let tooltip: String?

    var destination: String { target ?? location ?? "" }
}

struct EngineSettings: Decodable {
    let locale: String
    let timezone: String
    let language: String
    let locales: [String]
    let timezones: [String]
}

struct ThemeList: Decodable {
    let themes: [String]
    let current: String
}

struct CopyReply: Decodable {
    /// Opaque; handed back to `paste`.
    let clipboard: String
    /// Tab-separated values, for other apps.
    let text: String
}

/// What the formula grammar accepts at the cursor.
struct FormulaCompletion: Decodable {
    enum Expectation: Decodable {
        case range
        case functionName(prefix: String)
        case argument(function: String, index: Int)
        case other

        init(from decoder: Decoder) throws {
            if let s = try? decoder.singleValueContainer().decode(String.self) {
                self = s == "Range" ? .range : .other
                return
            }
            let c = try decoder.container(keyedBy: Key.self)
            if let prefix = try? c.decode(String.self, forKey: Key("FunctionName")) {
                self = .functionName(prefix: prefix)
            } else if var arg = try? c.nestedUnkeyedContainer(forKey: Key("Argument")) {
                self = .argument(function: try arg.decode(String.self), index: try arg.decode(Int.self))
            } else {
                self = .other
            }
        }
    }

    struct Key: CodingKey {
        let stringValue: String
        var intValue: Int? { nil }
        init(_ s: String) { stringValue = s }
        init?(stringValue: String) { self.stringValue = stringValue }
        init?(intValue: Int) { nil }
    }

    let expecting: [Expectation]
    /// Character offset where the word being completed starts.
    let replace_from: Int
}
