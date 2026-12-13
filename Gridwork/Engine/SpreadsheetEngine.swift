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

/// The boundary between the UI and the calculation engine.
/// `SwiftFormulaEngine` is a small stand-in; the plan is to swap in IronCalc
/// (Rust, via UniFFI) behind this same protocol.
protocol SpreadsheetEngine: AnyObject {
    func input(at address: CellAddress) -> String
    func setInput(_ text: String, at address: CellAddress)
    func value(at address: CellAddress) -> CellValue
}

struct FormulaError: Error {
    let code: String
}

final class SwiftFormulaEngine: SpreadsheetEngine {
    private var inputs: [CellAddress: String] = [:]
    private var cache: [CellAddress: CellValue] = [:]
    private var evaluating: Set<CellAddress> = []

    func input(at address: CellAddress) -> String {
        inputs[address] ?? ""
    }

    func setInput(_ text: String, at address: CellAddress) {
        inputs[address] = text.isEmpty ? nil : text
        cache.removeAll(keepingCapacity: true)
    }

    func value(at address: CellAddress) -> CellValue {
        if let v = cache[address] { return v }
        if evaluating.contains(address) { return .error("#CYCLE!") }
        evaluating.insert(address)
        defer { evaluating.remove(address) }
        let v = compute(inputs[address] ?? "")
        cache[address] = v
        return v
    }

    private func compute(_ raw: String) -> CellValue {
        let t = raw.trimmingCharacters(in: .whitespaces)
        if t.isEmpty { return .empty }
        if t.hasPrefix("=") {
            do {
                var parser = FormulaParser(tokens: try tokenize(String(t.dropFirst())), engine: self)
                let result = try parser.parseFormula()
                return try parser.scalar(result)
            } catch let e as FormulaError {
                return .error(e.code)
            } catch {
                return .error("#ERR!")
            }
        }
        if let d = Double(t.replacingOccurrences(of: ",", with: "")) { return .number(d) }
        return .text(t)
    }

    /// Every cell a formula refers to, used to outline references while editing.
    static func references(in formula: String) -> Set<CellAddress> {
        guard formula.hasPrefix("="), let tokens = try? tokenize(String(formula.dropFirst())) else { return [] }
        var out: Set<CellAddress> = []
        var i = 0
        while i < tokens.count {
            if case .cell(let a) = tokens[i] {
                if i + 2 < tokens.count, tokens[i + 1] == .colon, case .cell(let b) = tokens[i + 2] {
                    out.formUnion(CellRange(anchor: a, focus: b).cells)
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
        default: throw FormulaError(code: "#NAME?")
        }
        i += 1
    }
    return out
}

// MARK: - Parser / evaluator

enum Operand {
    case value(CellValue)
    case range([CellValue])
}

struct FormulaParser {
    let tokens: [Token]
    var pos = 0
    unowned let engine: SwiftFormulaEngine

    init(tokens: [Token], engine: SwiftFormulaEngine) {
        self.tokens = tokens
        self.engine = engine
    }

    private var peek: Token? { pos < tokens.count ? tokens[pos] : nil }

    mutating func parseFormula() throws -> Operand {
        let r = try expression()
        if pos != tokens.count { throw FormulaError(code: "#ERR!") }
        return r
    }

    func scalar(_ o: Operand) throws -> CellValue {
        switch o {
        case .value(let v):
            if case .error(let e) = v { throw FormulaError(code: e) }
            return v == .empty ? .number(0) : v
        case .range(let vs):
            guard vs.count == 1 else { throw FormulaError(code: "#VALUE!") }
            return try scalar(.value(vs[0]))
        }
    }

    func num(_ o: Operand) throws -> Double {
        switch try scalar(o) {
        case .number(let d): return d
        case .empty: return 0
        default: throw FormulaError(code: "#VALUE!")
        }
    }

    mutating func expression() throws -> Operand {
        var lhs = try term()
        while case .op(let o)? = peek, o == "+" || o == "-" {
            pos += 1
            let rhs = try term()
            let a = try num(lhs), b = try num(rhs)
            lhs = .value(.number(o == "+" ? a + b : a - b))
        }
        return lhs
    }

    mutating func term() throws -> Operand {
        var lhs = try power()
        while case .op(let o)? = peek, o == "*" || o == "/" {
            pos += 1
            let rhs = try power()
            let a = try num(lhs), b = try num(rhs)
            if o == "/" && b == 0 { throw FormulaError(code: "#DIV/0!") }
            lhs = .value(.number(o == "*" ? a * b : a / b))
        }
        return lhs
    }

    mutating func power() throws -> Operand {
        let base = try unary()
        if case .op("^")? = peek {
            pos += 1
            let exp = try unary()
            return .value(.number(pow(try num(base), try num(exp))))
        }
        return base
    }

    mutating func unary() throws -> Operand {
        if case .op("-")? = peek {
            pos += 1
            return .value(.number(-(try num(try unary()))))
        }
        if case .op("+")? = peek {
            pos += 1
            return try unary()
        }
        return try primary()
    }

    mutating func primary() throws -> Operand {
        guard let t = peek else { throw FormulaError(code: "#ERR!") }
        pos += 1
        switch t {
        case .number(let d):
            return .value(.number(d))
        case .cell(let a):
            if peek == .colon {
                pos += 1
                guard case .cell(let b)? = peek else { throw FormulaError(code: "#REF!") }
                pos += 1
                return .range(CellRange(anchor: a, focus: b).cells.map { engine.value(at: $0) })
            }
            return .value(engine.value(at: a))
        case .lparen:
            let e = try expression()
            guard peek == .rparen else { throw FormulaError(code: "#ERR!") }
            pos += 1
            return e
        case .name(let fn):
            guard peek == .lparen else { throw FormulaError(code: "#NAME?") }
            pos += 1
            var args: [Operand] = []
            if peek != .rparen {
                args.append(try expression())
                while peek == .comma {
                    pos += 1
                    args.append(try expression())
                }
            }
            guard peek == .rparen else { throw FormulaError(code: "#ERR!") }
            pos += 1
            return .value(try call(fn, args))
        default:
            throw FormulaError(code: "#ERR!")
        }
    }

    /// Numbers from ranges (text and blanks skipped) and from scalar arguments.
    private func numbers(_ args: [Operand]) throws -> [Double] {
        var out: [Double] = []
        for a in args {
            switch a {
            case .range(let vs):
                for v in vs {
                    if case .error(let e) = v { throw FormulaError(code: e) }
                    if let d = v.number { out.append(d) }
                }
            case .value:
                out.append(try num(a))
            }
        }
        return out
    }

    private func call(_ fn: String, _ args: [Operand]) throws -> CellValue {
        switch fn {
        case "SUM":
            return .number(try numbers(args).reduce(0, +))
        case "AVERAGE":
            let xs = try numbers(args)
            guard !xs.isEmpty else { throw FormulaError(code: "#DIV/0!") }
            return .number(xs.reduce(0, +) / Double(xs.count))
        case "MIN":
            return .number(try numbers(args).min() ?? 0)
        case "MAX":
            return .number(try numbers(args).max() ?? 0)
        case "COUNT":
            return .number(Double(try numbers(args).count))
        case "ABS":
            guard args.count == 1 else { throw FormulaError(code: "#N/A") }
            return .number(abs(try num(args[0])))
        case "ROUND":
            guard args.count == 2 else { throw FormulaError(code: "#N/A") }
            let p = pow(10, try num(args[1]).rounded())
            return .number((try num(args[0]) * p).rounded() / p)
        case "IF":
            guard args.count == 3 else { throw FormulaError(code: "#N/A") }
            return try scalar(try num(args[0]) != 0 ? args[1] : args[2])
        default:
            throw FormulaError(code: "#NAME?")
        }
    }
}

/// Signatures shown while typing a function in the formula bar.
enum FunctionDocs {
    static let all: [(name: String, signature: String, summary: String)] = [
        ("SUM", "SUM(number1, [number2], …)", "Adds all the numbers in a range."),
        ("AVERAGE", "AVERAGE(number1, [number2], …)", "Arithmetic mean of the numbers."),
        ("MIN", "MIN(number1, [number2], …)", "Smallest number in a range."),
        ("MAX", "MAX(number1, [number2], …)", "Largest number in a range."),
        ("COUNT", "COUNT(value1, [value2], …)", "Counts cells that contain numbers."),
        ("ABS", "ABS(number)", "Absolute value of a number."),
        ("ROUND", "ROUND(number, digits)", "Rounds to the given number of digits."),
        ("IF", "IF(test, value_if_true, value_if_false)", "Picks a value by a test (non-zero is true)."),
    ]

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
