import Foundation
import GridworkEngine

/// A workbook held by IronCalc (Rust), through the C interface in
/// engine/include/gridwork_engine.h. IronCalc keeps the undo history; every change
/// made through `run` can be undone.
///
/// Rows and columns here are zero-based (`CellAddress`); the engine's are 1-based.
/// The conversion happens in this file and in `WorkbookModel.area(_:)`.
final class IronCalcEngine {
    struct EngineError: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    private let workbook: OpaquePointer
    private(set) var canUndo = false
    private(set) var canRedo = false

    /// A new, empty workbook.
    init() throws {
        var error: UnsafeMutablePointer<CChar>?
        guard let wb = gw_workbook_new(&error) else { throw Self.consume(error, fallback: "Could not create a workbook") }
        workbook = wb
    }

    /// Loads an .xlsx file. The caller must hold access to `url` (security scope) for the call.
    init(xlsxAt url: URL) throws {
        var error: UnsafeMutablePointer<CChar>?
        let wb = url.withUnsafeFileSystemRepresentation { path -> OpaquePointer? in
            guard let path else { return nil }
            return gw_workbook_load_xlsx(path, &error)
        }
        guard let wb else { throw Self.consume(error, fallback: "Could not read the workbook") }
        workbook = wb
    }

    deinit {
        gw_workbook_free(workbook)
    }

    // MARK: Cells

    /// What editing the cell shows: its formula, or its raw value.
    func input(sheet: Int, at a: CellAddress) -> String {
        let s = gw_get_input(workbook, UInt32(sheet), Int32(a.row + 1), Int32(a.col + 1))
        defer { gw_string_free(s) }
        return String(cString: s)
    }

    func value(sheet: Int, at a: CellAddress) -> CellValue {
        let v = gw_get_value(workbook, UInt32(sheet), Int32(a.row + 1), Int32(a.col + 1))
        let text = v.text.map { p -> String in
            defer { gw_string_free(p) }
            return String(cString: p)
        }
        switch v.kind {
        case GWValueKindNumber: return .number(v.number)
        case GWValueKindText: return .text(text ?? "")
        case GWValueKindBoolean: return .text(v.number != 0 ? "TRUE" : "FALSE")
        case GWValueKindError: return .error(text ?? "#ERROR!")
        default: return .empty
        }
    }

    // MARK: Commands

    /// Runs a command from engine/src/commands.rs, ignoring its result.
    func run(_ op: String, _ args: [String: Any] = [:]) throws {
        _ = try call(op, args, as: Ignored.self)
    }

    /// Runs a command and decodes its result.
    func query<T: Decodable>(_ op: String, _ args: [String: Any] = [:], as type: T.Type) throws -> T {
        try call(op, args, as: T.self)
    }

    func saveXLSX(to url: URL) throws {
        var error: UnsafeMutablePointer<CChar>?
        let ok = url.withUnsafeFileSystemRepresentation { path -> Bool in
            guard let path else { return false }
            return gw_workbook_save_xlsx(workbook, path, &error)
        }
        if !ok { throw Self.consume(error, fallback: "Could not save the workbook") }
    }

    // MARK: Private

    private struct Reply<T: Decodable>: Decodable {
        let result: T
        let can_undo: Bool
        let can_redo: Bool
    }

    /// Decodes any result, including null, and keeps nothing.
    private struct Ignored: Decodable {
        init(from decoder: Decoder) throws {}
    }

    private func call<T: Decodable>(_ op: String, _ args: [String: Any], as type: T.Type) throws -> T {
        var command = args
        command["op"] = op
        let json = try JSONSerialization.data(withJSONObject: command)
        var error: UnsafeMutablePointer<CChar>?
        let out = String(decoding: json, as: UTF8.self).withCString { gw_command(workbook, $0, &error) }
        guard let out else { throw Self.consume(error, fallback: "The engine could not \(op.replacingOccurrences(of: "_", with: " "))") }
        defer { gw_string_free(out) }
        let data = Data(bytes: out, count: strlen(out))
        let reply = try JSONDecoder().decode(Reply<T>.self, from: data)
        canUndo = reply.can_undo
        canRedo = reply.can_redo
        return reply.result
    }

    private static func consume(_ error: UnsafeMutablePointer<CChar>?, fallback: String) -> EngineError {
        guard let error else { return EngineError(message: fallback) }
        defer { gw_string_free(error) }
        return EngineError(message: String(cString: error))
    }
}
