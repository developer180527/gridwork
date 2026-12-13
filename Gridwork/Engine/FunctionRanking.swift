import Foundation

/// Orders function names for formula completion: the one the user most likely means
/// comes first, and each letter typed narrows toward it.
///
/// Matches are grouped, best first: the exact name; names that start with what was
/// typed; names containing it ("LOOKUP" finds VLOOKUP); names with its letters in order
/// ("VLK" finds VLOOKUP). Within a group, functions the user picked before come first,
/// then the most used functions in spreadsheets generally, then shorter names.
enum FunctionRanking {
    /// The most used functions, roughly in order of how often they are used.
    static let common: [String] = [
        "SUM", "IF", "VLOOKUP", "COUNTIF", "AVERAGE", "SUMIF", "IFERROR", "INDEX", "MATCH", "XLOOKUP",
        "COUNT", "COUNTA", "MAX", "MIN", "ROUND", "CONCAT", "TEXT", "LEFT", "RIGHT", "MID",
        "LEN", "TRIM", "TODAY", "NOW", "DATE", "AND", "OR", "NOT", "SUMIFS", "COUNTIFS",
        "AVERAGEIF", "AVERAGEIFS", "UNIQUE", "FILTER", "SORT", "IFS", "SUMPRODUCT", "ABS", "ROUNDUP", "ROUNDDOWN",
        "UPPER", "LOWER", "PROPER", "SUBSTITUTE", "FIND", "SEARCH", "YEAR", "MONTH", "DAY", "EOMONTH",
        "NETWORKDAYS", "DATEDIF", "PMT", "RAND", "RANDBETWEEN", "INT", "MOD", "HLOOKUP", "LOOKUP", "OFFSET",
        "INDIRECT", "CHOOSE", "SWITCH", "ISBLANK", "ISNUMBER", "ISERROR", "MEDIAN", "STDEV", "LARGE", "SMALL",
        "RANK", "COUNTBLANK", "TEXTJOIN", "VALUE", "CONCATENATE", "POWER", "SQRT", "PRODUCT", "WEEKDAY", "HOUR",
        "MINUTE", "TRANSPOSE", "SEQUENCE", "LET", "XMATCH", "MAXIFS", "MINIFS", "EDATE", "WORKDAY", "FV",
    ]
    private static let commonRank: [String: Int] = Dictionary(uniqueKeysWithValues: common.enumerated().map { ($1, $0) })

    /// How often the user picked each function from the suggestions.
    static var uses: [String: Int] {
        get { UserDefaults.standard.dictionary(forKey: "functionUses") as? [String: Int] ?? [:] }
        set { UserDefaults.standard.set(newValue, forKey: "functionUses") }
    }

    static func recordUse(_ name: String) {
        uses[name, default: 0] += 1
    }

    /// The best `limit` matches for `typed`, best first.
    static func rank(_ typed: String, in names: [String], uses: [String: Int] = uses, limit: Int = 8) -> [String] {
        let p = typed.uppercased()
        guard !p.isEmpty else { return [] }
        var scored: [(group: Int, used: Int, common: Int, length: Int, name: String)] = []
        for name in names {
            let group: Int
            if name == p {
                group = 0
            } else if name.hasPrefix(p) {
                group = 1
            } else if p.count >= 2, name.contains(p) {
                group = 2
            } else if p.count >= 2, isSubsequence(p, of: name) {
                group = 3
            } else {
                continue
            }
            scored.append((group, -min(uses[name] ?? 0, 20), commonRank[name] ?? common.count, name.count, name))
        }
        scored.sort { ($0.group, $0.used, $0.common, $0.length, $0.name) < ($1.group, $1.used, $1.common, $1.length, $1.name) }
        return scored.prefix(limit).map(\.name)
    }

    private static func isSubsequence(_ p: String, of name: String) -> Bool {
        var it = name.makeIterator()
        for c in p {
            var found = false
            while let n = it.next() {
                if n == c {
                    found = true
                    break
                }
            }
            if !found { return false }
        }
        return true
    }
}
