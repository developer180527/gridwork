import Foundation

// MARK: - Find and Replace (engine/src/find.rs)

struct FindOptions: Equatable {
    enum LookIn: String, CaseIterable, Identifiable {
        case values, formulas
        var id: String { rawValue }
        var title: String { self == .values ? "Values" : "Formulas" }
    }

    enum Scope: String, CaseIterable, Identifiable {
        case sheet, workbook, selection
        var id: String { rawValue }
        var title: String {
            switch self {
            case .sheet: "This Sheet"
            case .workbook: "All Sheets"
            case .selection: "Selection"
            }
        }
    }

    var matchCase = false
    var wholeCell = false
    var lookIn = LookIn.values
    var scope = Scope.sheet
    var byColumns = false
}

/// The Find bar, while it is open.
struct FindState: Equatable {
    var query = ""
    var replacement = ""
    var showsReplace = false
    var options = FindOptions()
    /// The cells searched when the scope is the selection (zero-based, on `withinSheet`).
    var within: CellRange?
    var withinSheet = 0
    /// Bumped to put the cursor back in the Find field.
    var focusToken = 0

    /// What the matches depend on.
    fileprivate var searchKey: String {
        "\(query)|\(options.matchCase)|\(options.wholeCell)|\(options.lookIn)|\(options.scope)|\(options.byColumns)|\(within?.name ?? "")|\(withinSheet)"
    }
}

/// A matching cell. `sheet` is the sheet's index.
struct FindMatch: Hashable {
    let sheet: Int
    let cell: CellAddress
}

private struct FindReply: Decodable {
    let matches: [[Int]]
    let truncated: Bool
}

private struct ReplaceReply: Decodable {
    let cells: Int
    let replaced: Int
}

extension WorkbookModel {
    // MARK: Opening and closing

    /// Opens the Find bar (with the Replace field, if asked), or puts the cursor back in it.
    /// With more than one cell selected, the search starts out within them.
    func showFind(replace: Bool = false) {
        selectChart(nil)
        var state = finder ?? FindState()
        if replace { state.showsReplace = true }
        if finder == nil, !selection.isSingleCell {
            state.options.scope = .selection
            state.within = selection
            state.withinSheet = sheet
        }
        state.focusToken += 1
        finder = state
    }

    func closeFind() {
        finder = nil
        findMatches = []
        findHighlights = []
        findTruncated = false
        focusGridToken += 1
    }

    /// Sets the scope; Selection takes the cells selected now.
    func setFindScope(_ scope: FindOptions.Scope) {
        guard var state = finder else { return }
        state.options.scope = scope
        if scope == .selection {
            state.within = selection
            state.withinSheet = sheet
        }
        finder = state
    }

    // MARK: Matches

    private var findArgs: [String: Any] {
        guard let f = finder else { return [:] }
        return [
            "query": f.query,
            "match_case": f.options.matchCase,
            "whole_cell": f.options.wholeCell,
            "look_in": f.options.lookIn.rawValue,
            "all_sheets": f.options.scope == .workbook,
            "by_columns": f.options.byColumns,
        ]
    }

    /// Searches again, for a changed query or options, or changed cells.
    func updateFind() {
        guard let f = finder, !f.query.isEmpty else {
            if !findMatches.isEmpty { findMatches = [] }
            if !findHighlights.isEmpty { findHighlights = [] }
            findTruncated = false
            return
        }
        var args = findArgs
        let start = f.options.scope == .selection ? f.withinSheet : sheet
        args["sheet"] = start
        if f.options.scope == .selection, let r = f.within {
            args["within"] = ["r1": r.minRow + 1, "c1": r.minCol + 1, "r2": r.maxRow + 1, "c2": r.maxCol + 1]
        }
        let reply = try? engine.query("find", args, as: FindReply.self)
        let matches = (reply?.matches ?? []).compactMap { m -> FindMatch? in
            m.count == 3 ? FindMatch(sheet: m[0], cell: CellAddress(row: m[1] - 1, col: m[2] - 1)) : nil
        }
        findStart = start
        findMatches = matches
        findTruncated = reply?.truncated ?? false
        findHighlights = Set(matches.filter { $0.sheet == sheet }.map(\.cell))
        findSearchedKey = f.searchKey
    }

    /// Re-searches when the query or options changed since the last search.
    func findStateChanged() {
        guard let f = finder else { return }
        if f.searchKey != findSearchedKey { updateFind() }
    }

    /// Where the active cell is among the matches, if it is one.
    var findCurrentIndex: Int? {
        let here = FindMatch(sheet: sheet, cell: activeCell)
        return findMatches.firstIndex(of: here)
    }

    /// "3 of 12", "12 found", "No matches", or nothing before a search.
    var findStatus: String {
        guard let f = finder, !f.query.isEmpty else { return "" }
        if findMatches.isEmpty { return "No matches" }
        let more = findTruncated ? "+" : ""
        if let i = findCurrentIndex { return "\(i + 1) of \(findMatches.count)\(more)" }
        return "\(findMatches.count)\(more) found"
    }

    /// A match's place in search order: sheets from where the search started, then cells.
    private func findOrder(_ sheetIndex: Int, _ cell: CellAddress) -> [Int] {
        let n = max(1, sheets.count)
        let byColumns = finder?.options.byColumns ?? false
        let s = (sheetIndex - findStart + n) % n
        return byColumns ? [s, cell.col, cell.row] : [s, cell.row, cell.col]
    }

    /// Selects the next (or previous) match after the active cell, wrapping around.
    func findNext(backward: Bool = false) {
        if finder == nil { return showFind() }
        if findMatches.isEmpty { updateFind() }
        guard !findMatches.isEmpty else {
            if let q = finder?.query, !q.isEmpty { flash("No matches for “\(q)”") }
            return
        }
        let here = findOrder(sheet, activeCell)
        let target: FindMatch
        if backward {
            target = findMatches.last { findOrder($0.sheet, $0.cell).lexicographicallyPrecedes(here) } ?? findMatches.last!
        } else {
            target = findMatches.first { here.lexicographicallyPrecedes(findOrder($0.sheet, $0.cell)) } ?? findMatches.first!
        }
        go(to: target)
    }

    private func go(to match: FindMatch) {
        if match.sheet != sheet { selectSheet(match.sheet) }
        select(match.cell)
        findHighlights = Set(findMatches.filter { $0.sheet == sheet }.map(\.cell))
    }

    // MARK: Replacing

    private func replace(_ targets: [FindMatch]) -> ReplaceReply? {
        guard let f = finder, !targets.isEmpty else { return nil }
        var args = findArgs
        args["replacement"] = f.replacement
        args["cells"] = targets.map { [$0.sheet, $0.cell.row + 1, $0.cell.col + 1] }
        let reply = performQuery("replace", args, as: ReplaceReply.self)
        updateFind()
        return reply
    }

    /// Replaces in the active cell if it is a match, then goes to the next one.
    func replaceCurrent() {
        guard let i = findCurrentIndex else { return findNext() }
        let match = findMatches[i]
        if let reply = replace([match]), reply.cells == 0 {
            flash(finder?.options.lookIn == .values ? "This value comes from a formula; search Formulas to change it" : "Nothing to replace here")
        }
        if !findMatches.isEmpty { findNext() }
    }

    func replaceAll() {
        if findMatches.isEmpty { updateFind() }
        let targets = findMatches
        guard !targets.isEmpty else {
            if let q = finder?.query, !q.isEmpty { flash("No matches for “\(q)”") }
            return
        }
        guard let reply = replace(targets) else { return }
        if reply.cells == 0 {
            flash("These values come from formulas; search Formulas to change them")
        } else {
            let skipped = targets.count - reply.cells
            var message = "Replaced \(reply.replaced) in \(reply.cells) cell\(reply.cells == 1 ? "" : "s")"
            if skipped > 0 { message += " (\(skipped) formula result\(skipped == 1 ? "" : "s") left)" }
            flash(message)
        }
    }
}
