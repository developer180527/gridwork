import Foundation
import CoreGraphics

// MARK: - Data validation (engine/src/validation.rs)

/// Input a rule didn't accept, waiting for the user's answer.
struct ValidationAlert: Identifiable, Equatable {
    let id = UUID()
    let style: ValidationRule.AlertStyle
    let title: String
    let message: String
}

/// The rule editor, for a range.
struct ValidationRequest: Identifiable, Equatable {
    var range: CellRange
    var rule: ValidationRule
    /// The range already has a rule (offer to remove it).
    var existing: Bool
    var id: String { range.name }
}

/// A list's dropdown, open beside its cell.
struct ValidationListRequest: Identifiable, Equatable {
    let cell: CellAddress
    let anchor: CGRect
    var id: String { "\(cell.row):\(cell.col)" }
}

extension WorkbookModel {
    private func cellArgs(_ a: CellAddress) -> [String: Any] {
        ["sheet": sheet, "row": a.row + 1, "column": a.col + 1]
    }

    func hasValidation(_ a: CellAddress) -> Bool {
        layout.validations.contains { $0.contains(a) }
    }

    /// Whether a cell shows a list's dropdown button.
    func hasListButton(_ a: CellAddress) -> Bool {
        layout.validations.contains { $0.list && $0.contains(a) }
    }

    /// The rule of a cell.
    func validation(at a: CellAddress) -> ValidationInfo? {
        guard hasValidation(a) else { return nil }
        return try? engine.query("validation_at", cellArgs(a), as: ValidationInfo?.self) ?? nil
    }

    /// The active cell's rule.
    var activeValidation: ValidationInfo? {
        _ = revision
        return validation(at: activeCell)
    }

    /// Whether input may go into a cell; if not, shows the rule's alert and says no.
    func acceptsInput(_ text: String, at a: CellAddress) -> Bool {
        guard hasValidation(a) else { return true }
        var args = cellArgs(a)
        args["input"] = text
        guard let verdict = try? engine.query("validation_check", args, as: ValidationVerdict.self), !verdict.ok else { return true }
        validationAlert = ValidationAlert(style: verdict.style ?? .stop, title: verdict.title ?? "Gridwork", message: verdict.message ?? "")
        return false
    }

    // MARK: Answers to the alert

    /// Keeps the refused input (Warning: Yes; Information: OK).
    func keepRefusedInput() {
        validationAlert = nil
        commit(checked: true)
    }

    /// Back to editing the input (Retry; Warning: No).
    func retryRefusedInput() {
        validationAlert = nil
        beginEditing(with: draft ?? "")
    }

    /// Drops the input (Cancel).
    func dropRefusedInput() {
        validationAlert = nil
        cancelEdit()
    }

    // MARK: Lists

    func openValidationList(_ cell: CellAddress, anchor: CGRect) {
        validationList = ValidationListRequest(cell: cell, anchor: anchor)
    }

    /// Puts a list's value in its cell.
    func pick(_ value: String, for cell: CellAddress) {
        validationList = nil
        guard acceptsInput(value, at: cell) else { return }
        perform("set_input", ["sheet": sheet, "row": cell.row + 1, "column": cell.col + 1, "text": value])
    }

    // MARK: Rules

    /// Opens the rule editor for the selection, starting from the active cell's rule.
    func showValidationDialog() {
        let current = activeValidation
        let rule = current?.rule ?? ValidationRule()
        validationRequest = ValidationRequest(range: selection, rule: rule, existing: current != nil)
    }

    func setValidation(_ rule: ValidationRule, on range: CellRange) {
        if perform("validation_set", ["area": area(range), "rule": rule.json]) {
            flash(rule.kind == .any && rule.prompt.isEmpty ? "Any value allowed in \(range.name)" : "Rule set for \(range.name)")
        }
    }

    func clearValidation(_ range: CellRange) {
        if perform("validation_clear", ["area": area(range)]) { flash("Rules removed from \(range.name)") }
    }

    // MARK: Circle Invalid Data

    func toggleInvalidCircles() {
        circlesInvalidData.toggle()
        updateInvalidCells()
        if circlesInvalidData {
            flash(invalidCells.isEmpty ? "Every value follows its rule" : "\(invalidCells.count) value\(invalidCells.count == 1 ? "" : "s") break their rules")
        }
    }

    /// Re-reads the invalid cells, while circles are on.
    func updateInvalidCells() {
        guard circlesInvalidData, !layout.validations.isEmpty else {
            if !invalidCells.isEmpty { invalidCells = [] }
            return
        }
        let cells = (try? engine.query("validation_invalid", ["sheet": sheet], as: [[Int]].self)) ?? []
        invalidCells = Set(cells.filter { $0.count == 2 }.map { CellAddress(row: $0[0] - 1, col: $0[1] - 1) })
    }
}
