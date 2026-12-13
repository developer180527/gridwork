import Foundation

enum CellValue: Equatable {
    case empty
    case number(Double)
    case text(String)
    case error(String)

    var number: Double? {
        if case .number(let d) = self { return d }
        return nil
    }
}

struct FormulaError: Error {
    let code: String
}

/// Finds the cells a formula refers to, to outline them while editing.
/// This is a UI aid only; evaluation is IronCalc's job.
enum FormulaReferences {
    static func cells(in formula: String) -> Set<CellAddress> {
        guard formula.hasPrefix("="), let tokens = try? tokenize(String(formula.dropFirst())) else { return [] }
        var out: Set<CellAddress> = []
        var i = 0
        while i < tokens.count {
            if case .cell(let a) = tokens[i] {
                if i + 2 < tokens.count, tokens[i + 1] == .colon, case .cell(let b) = tokens[i + 2] {
                    // Cap huge ranges (whole columns) so highlighting stays cheap.
                    let range = CellRange(anchor: a, focus: b)
                    if (range.maxRow - range.minRow + 1) * (range.maxCol - range.minCol + 1) <= 5_000 {
                        out.formUnion(range.cells)
                    }
                    i += 3
                    continue
                }
                out.insert(a)
            }
            i += 1
        }
        return out
    }
}

// MARK: - Tokenizer

enum Token: Equatable {
    case number(Double)
    case cell(CellAddress)
    case name(String)
    case op(Character)
    case lparen, rparen, comma, colon
}

func tokenize(_ source: String) throws -> [Token] {
    let chars = Array(source.uppercased())
    var out: [Token] = []
    var i = 0
    while i < chars.count {
        let c = chars[i]
        if c == " " || c == "$" { i += 1; continue }
        if c.isASCII && (c.isNumber || c == ".") {
            var j = i
            while j < chars.count, chars[j].isASCII, chars[j].isNumber || chars[j] == "." { j += 1 }
            guard let d = Double(String(chars[i..<j])) else { throw FormulaError(code: "#NUM!") }
            out.append(.number(d))
            i = j
            continue
        }
        if c.isASCII && c.isLetter {
            var j = i
            while j < chars.count, chars[j].isASCII, chars[j].isLetter { j += 1 }
            var k = j
            while k < chars.count, chars[k] == "$" || (chars[k].isASCII && chars[k].isNumber) { k += 1 }
            if k > j, let a = CellAddress(String(chars[i..<k])) {
                out.append(.cell(a))
                i = k
                continue
            }
            out.append(.name(String(chars[i..<j])))
            i = j
            continue
        }
        switch c {
        case "+", "-", "*", "/", "^": out.append(.op(c))
        case "(": out.append(.lparen)
        case ")": out.append(.rparen)
        case ",": out.append(.comma)
        case ":": out.append(.colon)
        default: break // strings, comparisons, sheet names: irrelevant for highlighting
        }
        i += 1
    }
    return out
}

/// Signatures for common functions, shown while typing their arguments. Every other
/// IronCalc function still completes by name (`WorkbookModel.completion(for:)`).
enum FunctionDocs {
    static let all: [(name: String, signature: String, summary: String)] = [
        ("SUM", "SUM(number1, [number2], …)", "Adds all the numbers in a range."),
        ("AVERAGE", "AVERAGE(number1, [number2], …)", "Arithmetic mean of the numbers."),
        ("MIN", "MIN(number1, [number2], …)", "Smallest number in a range."),
        ("MAX", "MAX(number1, [number2], …)", "Largest number in a range."),
        ("COUNT", "COUNT(value1, [value2], …)", "Counts cells that contain numbers."),
        ("ABS", "ABS(number)", "Absolute value of a number."),
        ("ROUND", "ROUND(number, digits)", "Rounds to the given number of digits."),
        ("IF", "IF(logical_test, value_if_true, [value_if_false])", "Returns one value if a condition is true and another if false."),
        ("IFERROR", "IFERROR(value, value_if_error)", "Returns a fallback if a formula results in an error."),
        ("SUMIF", "SUMIF(range, criteria, [sum_range])", "Adds the cells that meet a condition."),
        ("COUNTIF", "COUNTIF(range, criteria)", "Counts the cells that meet a condition."),
        ("VLOOKUP", "VLOOKUP(lookup_value, table_array, col_index, [range_lookup])", "Looks up a value in the first column of a table."),
        ("XLOOKUP", "XLOOKUP(lookup_value, lookup_array, return_array, [if_not_found], [match_mode], [search_mode])", "Searches a range and returns the matching item."),
        ("INDEX", "INDEX(array, row_num, [column_num])", "Returns the value at a position in a range."),
        ("MATCH", "MATCH(lookup_value, lookup_array, [match_type])", "Returns the position of a value in a range."),
        ("CONCAT", "CONCAT(text1, [text2], …)", "Joins text."),
        ("TODAY", "TODAY()", "Today’s date."),
    ]

    static func doc(named name: String) -> (name: String, signature: String, summary: String)? {
        all.first { $0.name == name.uppercased() }
    }

    /// The function whose name the user is typing at the end of the draft, if any.
    static func hint(for draft: String) -> (name: String, signature: String, summary: String)? {
        guard draft.hasPrefix("=") else { return nil }
        let upper = draft.uppercased()
        guard let match = upper.range(of: "[A-Z]+\\(?[^()]*$", options: .regularExpression) else { return nil }
        let word = upper[match].prefix { $0.isLetter }
        guard !word.isEmpty else { return nil }
        return all.first { $0.name.hasPrefix(word) }
    }
}
