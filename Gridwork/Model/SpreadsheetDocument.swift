import UIKit
import UniformTypeIdentifiers

extension UTType {
    /// Excel workbook (declared by the system).
    static let xlsx = UTType("org.openxmlformats.spreadsheetml.sheet") ?? .spreadsheet
    /// Excel 97–2003 workbook (declared by the system).
    static let xls = UTType("com.microsoft.excel.xls") ?? .spreadsheet
}

/// The file formats Gridwork opens and saves.
enum SpreadsheetFormat: Equatable {
    case xlsx, csv, tsv
    /// Excel 97–2003: read, never written; changes are saved as an .xlsx copy.
    case xls

    init?(url: URL) {
        switch url.pathExtension.lowercased() {
        case "xlsx", "xlsm": self = .xlsx
        case "xls": self = .xls
        case "csv", "txt": self = .csv
        case "tsv", "tab": self = .tsv
        default: return nil
        }
    }

    var delimiter: String { self == .tsv ? "\t" : "," }
    var isText: Bool { self == .csv || self == .tsv }
    var name: String {
        switch self {
        case .xlsx: "Excel"
        case .xls: "Excel 97–2003"
        case .csv: "CSV"
        case .tsv: "TSV"
        }
    }
}

/// One spreadsheet file, edited in place. UIDocument gives us autosave, coordinated
/// reads and writes (safe with iCloud Drive and other file providers), atomic saving,
/// and reloading when the file changes elsewhere.
///
/// Saving never risks the original: .xlsx bytes are read back before they are written,
/// the system writes them atomically, and the first save of a session keeps a backup of
/// the file as it was. A workbook holding features Gridwork cannot save yet is never
/// written over at all (see `unsupported`).
final class SpreadsheetDocument: UIDocument {
    let format: SpreadsheetFormat
    private(set) var engine: IronCalcEngine?
    /// Features in the file that saving would lose. When there are any, edits stay in
    /// memory and the user is offered "Save a Copy" instead.
    private(set) var unsupported: [String] = []
    /// For an .xls: what didn't come across when it was read (charts, comments…).
    private(set) var leftOut: [String] = []

    /// Called on the main thread when the file was changed elsewhere and has been re-read.
    var onReload: ((IronCalcEngine) -> Void)?
    /// Called on the main thread when the save state changes.
    var onStateChange: (() -> Void)?
    /// Called on the main thread with a failure to report.
    var onError: ((String) -> Void)?

    /// How a text file was written, so saving writes it back the same way.
    private var textBOM = false
    private var textLineEnd = "\n"
    private var textEncoding = String.Encoding.utf8
    /// Whether this session already kept a backup of the file as it was.
    private var backedUp = false
    private(set) var lastSaveError: String?

    init(fileURL url: URL, format: SpreadsheetFormat) {
        self.format = format
        super.init(fileURL: url)
        NotificationCenter.default.addObserver(self, selector: #selector(stateChanged),
                                               name: UIDocument.stateChangedNotification, object: self)
    }

    /// Never written over: files with features saving would lose, and .xls files.
    var isProtected: Bool { !unsupported.isEmpty || format == .xls }

    /// Starts a new, empty workbook, to be written with `save(to:for: .forCreating)`.
    func prepareNew(_ engine: IronCalcEngine) {
        self.engine = engine
        backedUp = true // nothing to back up
    }

    // MARK: Reading

    override func load(fromContents contents: Any, ofType typeName: String?) throws {
        guard let data = contents as? Data else { throw Self.failure("The file could not be read.") }
        let loaded: IronCalcEngine
        switch format {
        case .xlsx:
            let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("gridwork-\(UUID().uuidString).xlsx")
            try data.write(to: tmp)
            defer { try? FileManager.default.removeItem(at: tmp) }
            unsupported = try IronCalcEngine.unsupportedFeatures(inXLSXAt: tmp)
            loaded = try IronCalcEngine(xlsxAt: tmp)
            // Everything else in the file is carried over when saving; if that could
            // not be set up, the file is read-only like one with unsupported features.
            if loaded.saveProblem != nil, unsupported.isEmpty {
                unsupported = ["contents that couldn’t be read safely"]
            }
        case .xls:
            let tmp = FileManager.default.temporaryDirectory.appendingPathComponent("gridwork-\(UUID().uuidString).xls")
            try data.write(to: tmp)
            defer { try? FileManager.default.removeItem(at: tmp) }
            (loaded, leftOut) = try IronCalcEngine.load(xlsAt: tmp)
        case .csv, .tsv:
            let text = try decodeText(data)
            textLineEnd = text.contains("\r\n") ? "\r\n" : "\n"
            loaded = try IronCalcEngine()
            try WorkbookModel.prepareImported(loaded, rows: DelimitedText.parse(text, separator: Character(format.delimiter)))
        }
        let isReload = engine != nil
        engine = loaded
        if isReload {
            let handler = onReload
            DispatchQueue.main.async { handler?(loaded) }
        }
    }

    private func decodeText(_ data: Data) throws -> String {
        textBOM = data.starts(with: [0xEF, 0xBB, 0xBF])
        if let text = String(data: data, encoding: .utf8) {
            textEncoding = .utf8
            return textBOM ? String(text.dropFirst()) : text
        }
        // Older Excel on Windows writes CSV in the system code page.
        for encoding in [String.Encoding.windowsCP1252, .isoLatin1] {
            if let text = String(data: data, encoding: encoding) {
                textEncoding = encoding
                return text
            }
        }
        throw Self.failure("The file’s text encoding isn’t supported.")
    }

    // MARK: Writing

    override func contents(forType typeName: String) throws -> Any {
        guard let engine else { throw Self.failure("There is nothing to save.") }
        if isProtected {
            throw Self.failure("This workbook has features Gridwork can’t save yet, so it is never written over.")
        }
        let data: Data
        switch format {
        case .xlsx:
            data = try engine.xlsxData()
        case .xls:
            throw Self.failure("Excel 97–2003 files aren’t written over. Save a copy as .xlsx to keep changes.")
        case .csv, .tsv:
            // Values of the first sheet, as displayed: all a delimited file can hold.
            let text = try engine.delimitedText(sheet: 0, delimiter: format.delimiter, lineEnd: textLineEnd)
            var bytes = textBOM ? Data([0xEF, 0xBB, 0xBF]) : Data()
            bytes.append(text.data(using: textEncoding) ?? Data(text.utf8))
            data = bytes
        }
        try backUpOriginalIfNeeded()
        return data
    }

    override func save(to url: URL, for saveOperation: UIDocument.SaveOperation, completionHandler: ((Bool) -> Void)? = nil) {
        super.save(to: url, for: saveOperation) { [weak self] ok in
            if ok { self?.lastSaveError = nil }
            self?.onStateChange?()
            completionHandler?(ok)
        }
    }

    /// Before the first write of a session, copies the file as it was into Backups.
    private func backUpOriginalIfNeeded() throws {
        guard !backedUp else { return }
        let fm = FileManager.default
        guard fm.fileExists(atPath: fileURL.path) else {
            backedUp = true
            return
        }
        let folder = DocumentLocations.backups
        try? fm.createDirectory(at: folder, withIntermediateDirectories: true)
        let stamp = Self.stampFormatter.string(from: .now)
        let name = "\(fileURL.deletingPathExtension().lastPathComponent) (\(stamp)).\(fileURL.pathExtension)"
        let target = folder.appendingPathComponent(name)
        try? fm.removeItem(at: target)
        // If this fails (e.g. the disk is full) the save fails too, and the next one tries again.
        try fm.copyItem(at: fileURL, to: target)
        backedUp = true
        DocumentLocations.pruneBackups(keeping: 50)
    }

    private static let stampFormatter: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd HH.mm.ss"
        return f
    }()

    // MARK: State

    override func handleError(_ error: any Error, userInteractionPermitted: Bool) {
        let message = (error as NSError).localizedDescription
        lastSaveError = message
        let report = onError
        DispatchQueue.main.async { report?(message) }
        finishedHandlingError(error, recovered: false)
    }

    @objc private func stateChanged() {
        if documentState.contains(.inConflict) {
            // Another device saved too. Keep what is open here, and say so.
            if let others = NSFileVersion.unresolvedConflictVersionsOfItem(at: fileURL) {
                for v in others { v.isResolved = true }
            }
            try? NSFileVersion.removeOtherVersionsOfItem(at: fileURL)
            onError?("This file was also changed on another device. The version open here was kept.")
        }
        onStateChange?()
    }

    private static func failure(_ message: String) -> NSError {
        NSError(domain: "Gridwork", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
    }
}

/// Where Gridwork keeps the files it creates. UI tests use their own folder, so they
/// never touch real documents.
enum DocumentLocations {
    static var isUITesting: Bool { ProcessInfo.processInfo.arguments.contains("-UITestReset") }

    /// New spreadsheets. Shown in the Files app under On My iPad › Gridwork.
    static var documents: URL {
        let base = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        return isUITesting ? base.appendingPathComponent("UITest Documents", isDirectory: true) : base
    }

    /// Copies of files as they were before Gridwork first saved over them.
    static var backups: URL { documents.appendingPathComponent("Backups", isDirectory: true) }

    /// Clears the UI-test folder; called once at launch under test.
    static func resetForTesting() {
        guard isUITesting else { return }
        try? FileManager.default.removeItem(at: documents)
    }

    /// "Untitled.xlsx", or "Untitled 2.xlsx" and so on if that exists.
    static func newFileURL(named base: String, ext: String = "xlsx") -> URL {
        let fm = FileManager.default
        try? fm.createDirectory(at: documents, withIntermediateDirectories: true)
        var n = 1
        while true {
            let name = n == 1 ? "\(base).\(ext)" : "\(base) \(n).\(ext)"
            let url = documents.appendingPathComponent(name)
            if !fm.fileExists(atPath: url.path) { return url }
            n += 1
        }
    }

    static func pruneBackups(keeping limit: Int) {
        let fm = FileManager.default
        guard let files = try? fm.contentsOfDirectory(at: backups, includingPropertiesForKeys: [.contentModificationDateKey]),
              files.count > limit else { return }
        let dated = files.map { url in
            (url, (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast)
        }
        for (url, _) in dated.sorted(by: { $0.1 > $1.1 }).dropFirst(limit) {
            try? fm.removeItem(at: url)
        }
    }

    static func isInDocuments(_ url: URL) -> Bool {
        url.standardizedFileURL.path.hasPrefix(documents.standardizedFileURL.path)
    }
}
