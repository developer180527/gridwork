import SwiftUI
import UniformTypeIdentifiers
import Observation

/// App-level state: which spreadsheet is open, the recents list, and file import.
@MainActor
@Observable
final class AppModel {
    private(set) var openSheet: WorkbookModel?
    let recents: RecentsStore
    var isImporterPresented = false
    var errorMessage: String?
    /// A copy waiting for the user to pick where it goes.
    var pendingExport: PendingExport?
    /// Closing would drop edits that have nowhere to be saved; ask first.
    var isConfirmingClose = false

    /// The open file, while one is open. The sample has none.
    @ObservationIgnored private var document: SpreadsheetDocument?
    /// A user-picked URL whose security scope we hold while its document is open.
    @ObservationIgnored private var scopedURL: URL?

    struct PendingExport {
        let file: ExportFile
        let type: UTType
        let filename: String
        /// Open the copy once written (Save a Copy), or just write it (Export).
        let thenOpen: Bool
        /// Close the spreadsheet once the copy is written (from the close prompt).
        var closeAfter = false
    }

    /// File types the Open panel offers.
    static let openableTypes: [UTType] = [.xlsx, .xls, .commaSeparatedText, .tabSeparatedText, .spreadsheet]

    init(isUITesting: Bool = DocumentLocations.isUITesting) {
        if isUITesting {
            DocumentLocations.resetForTesting()
            UserDefaults.standard.removeObject(forKey: "functionUses")
            // UI tests wait for the app to go idle before each step. Some system controls
            // (the glass highlight of segmented controls) can keep that wait going for a
            // minute, so tests run without animations.
            UIView.setAnimationsEnabled(false)
        }
        recents = RecentsStore(resetForTesting: isUITesting)
        if isUITesting { openFileGivenByTest() }
    }

    /// UI tests can't reach the Files app: they pass a file's name and bytes (base64) in
    /// the launch environment, and it is opened from the test folder.
    private func openFileGivenByTest() {
        let env = ProcessInfo.processInfo.environment
        guard let name = env["UITestOpenName"], let base64 = env["UITestOpenData"], let data = Data(base64Encoded: base64) else { return }
        let url = DocumentLocations.documents.appendingPathComponent(name)
        try? FileManager.default.createDirectory(at: DocumentLocations.documents, withIntermediateDirectories: true)
        guard (try? data.write(to: url)) != nil else { return }
        DispatchQueue.main.async { self.open(url: url) }
    }

    // MARK: Opening

    /// Creates "Untitled.xlsx" in the app's Documents folder and opens it.
    func newSpreadsheet() {
        let url = DocumentLocations.newFileURL(named: "Untitled")
        let doc = SpreadsheetDocument(fileURL: url, format: .xlsx)
        do {
            doc.prepareNew(try WorkbookModel.makeBlank())
        } catch {
            errorMessage = "Couldn’t create the spreadsheet: \(error.localizedDescription)"
            return
        }
        doc.save(to: url, for: .forCreating) { [weak self] ok in
            guard let self else { return }
            guard ok else {
                self.errorMessage = "Couldn’t create “\(url.lastPathComponent)”: \(doc.lastSaveError ?? "the file could not be written.")"
                return
            }
            self.present(doc, url: url, scoped: false)
        }
    }

    func openSampleBudget() {
        closeDocumentNow()
        recents.touchSample()
        do {
            let model = try WorkbookModel(title: RecentItem.sampleName, content: .sampleBudget)
            model.fileKind = .sample
            wire(model, document: nil)
            openSheet = model
        } catch {
            errorMessage = "Couldn’t open the sample: \(error.localizedDescription)"
        }
    }

    func presentOpenPanel() {
        isImporterPresented = true
    }

    func handleImport(_ result: Result<[URL], Error>) {
        switch result {
        case .success(let urls):
            guard let url = urls.first else { return }
            open(url: url)
        case .failure(let error):
            errorMessage = error.localizedDescription
        }
    }

    func open(_ item: RecentItem) {
        if item.kind == .sample {
            openSampleBudget()
            return
        }
        guard let bookmark = item.bookmark else {
            errorMessage = "“\(item.name)” can no longer be found."
            return
        }
        do {
            var stale = false
            let url = try URL(resolvingBookmarkData: bookmark, options: BookmarkOptions.resolve,
                              relativeTo: nil, bookmarkDataIsStale: &stale)
            open(url: url)
        } catch {
            errorMessage = "“\(item.name)” can no longer be opened. It may have been moved or deleted."
        }
    }

    /// Opens a file in place: picked in the Open panel, from recents, or sent by another app.
    func open(url: URL) {
        guard let format = SpreadsheetFormat(url: url) else {
            let ext = url.pathExtension.lowercased()
            errorMessage = ext == "ods"
                ? "Gridwork can’t open .\(ext) files yet. Save it as .xlsx in another app, then open that."
                : "Gridwork can’t open .\(ext) files."
            return
        }
        closeDocumentNow()
        // Files outside our container need their security scope held for as long as they are open.
        let scoped = url.startAccessingSecurityScopedResource()
        let doc = SpreadsheetDocument(fileURL: url, format: format)
        doc.open { [weak self] ok in
            guard let self else { return }
            guard ok, doc.engine != nil else {
                if scoped { url.stopAccessingSecurityScopedResource() }
                self.errorMessage = "Couldn’t open “\(url.lastPathComponent)”: \(doc.lastSaveError ?? "the file could not be read.")"
                return
            }
            self.present(doc, url: url, scoped: scoped)
        }
    }

    // MARK: Closing

    /// Returns home. Edits are saved first; if they can’t be (sample, protected), asks.
    func closeSheet() {
        guard let model = openSheet else { return }
        if model.hasUnsavedEdits {
            isConfirmingClose = true
        } else {
            closeDocumentNow()
        }
    }

    /// Closes without asking, saving whatever can be saved.
    func closeDocumentNow() {
        isConfirmingClose = false
        let model = openSheet
        openSheet = nil
        guard let doc = document else { return }
        document = nil
        let scoped = scopedURL
        scopedURL = nil
        model.map { $0.engine.onChange = nil }
        doc.close { [weak self] ok in
            scoped?.stopAccessingSecurityScopedResource()
            if !ok, doc.format.isText || !doc.isProtected {
                self?.errorMessage = "Couldn’t save “\(doc.localizedName)”: \(doc.lastSaveError ?? "the file could not be written.") A backup of the file as it was is in Gridwork › Backups."
            }
        }
    }

    /// The Save command: writes the file now, or, for one that is never written over
    /// (the sample, a protected workbook, an .xls), offers to save a copy as .xlsx.
    func save() {
        guard let model = openSheet else { return }
        if model.draft != nil { model.commit() }
        guard let doc = document, !doc.isProtected else {
            saveCopy(as: .xlsx, thenOpen: true)
            return
        }
        doc.save(to: doc.fileURL, for: .forOverwriting) { [weak model, weak doc] ok in
            guard let model else { return }
            if ok {
                model.saveState = .saved
                model.flash("Saved")
            } else {
                model.flash("Couldn’t save: \(doc?.lastSaveError ?? "the file could not be written.")")
            }
        }
    }

    /// Saves now, e.g. when the app goes to the background.
    func saveNow() {
        guard let doc = document, doc.hasUnsavedChanges else { return }
        doc.autosave { _ in }
    }

    // MARK: Copies

    /// Prepares a copy of the open workbook for the user to place with the file exporter.
    func saveCopy(as format: SpreadsheetFormat, thenOpen: Bool, closeAfter: Bool = false) {
        guard let model = openSheet else { return }
        do {
            let data: Data
            let type: UTType
            switch format {
            case .xlsx:
                data = try model.engine.xlsxData()
                type = .xlsx
            case .xls:
                return saveCopy(as: .xlsx, thenOpen: thenOpen, closeAfter: closeAfter)
            case .csv, .tsv:
                data = Data(try model.engine.delimitedText(sheet: model.sheet, delimiter: format.delimiter).utf8)
                type = format == .csv ? .commaSeparatedText : .tabSeparatedText
            }
            let ext = format == .xlsx ? "xlsx" : format == .csv ? "csv" : "tsv"
            pendingExport = PendingExport(file: ExportFile(data: data), type: type,
                                          filename: "\(model.title).\(ext)", thenOpen: thenOpen, closeAfter: closeAfter)
        } catch {
            errorMessage = "Couldn’t make a copy: \(error.localizedDescription)"
        }
    }

    func handleExport(_ result: Result<URL, Error>) {
        let request = pendingExport
        pendingExport = nil
        switch result {
        case .success(let url):
            if request?.closeAfter == true {
                openSheet?.hasUnsavedEdits = false
                recordRecent(url)
                closeDocumentNow()
            } else if request?.thenOpen == true {
                // Continue in the copy; the original stays as it was.
                openSheet?.hasUnsavedEdits = false
                open(url: url)
            } else {
                openSheet?.flash("Saved a copy as “\(url.lastPathComponent)”")
            }
        case .failure(let error):
            if (error as NSError).code != NSUserCancelledError { errorMessage = error.localizedDescription }
        }
    }

    // MARK: Private

    private func present(_ doc: SpreadsheetDocument, url: URL, scoped: Bool) {
        guard let engine = doc.engine else { return }
        let model: WorkbookModel
        do {
            model = try WorkbookModel(title: url.deletingPathExtension().lastPathComponent, content: .workbook(engine))
        } catch {
            if scoped { url.stopAccessingSecurityScopedResource() }
            errorMessage = "Couldn’t open “\(url.lastPathComponent)”: \(error.localizedDescription)"
            doc.close(completionHandler: nil)
            return
        }
        model.fileKind = doc.format == .xls ? .legacy(leftOut: doc.leftOut)
            : doc.isProtected ? .protected(features: doc.unsupported) : .document(doc.format)
        document = doc
        scopedURL = scoped ? url : nil
        wire(model, document: doc)
        recordRecent(url)
        openSheet = model
    }

    /// Connects edits to saving, and the document's news to the model.
    private func wire(_ model: WorkbookModel, document doc: SpreadsheetDocument?) {
        model.onClose = { [weak self] in self?.closeSheet() }
        model.onSaveCopy = { [weak self] format, thenOpen in self?.saveCopy(as: format, thenOpen: thenOpen) }
        model.onSave = { [weak self] in self?.save() }
        let autosaves = doc != nil && !(doc?.isProtected ?? true)
        model.engine.onChange = { [weak model, weak doc] in
            guard let model else { return }
            if autosaves, let doc {
                doc.updateChangeCount(.done)
                model.saveState = .edited
            } else {
                model.hasUnsavedEdits = true
            }
        }
        guard let doc else { return }
        doc.onReload = { [weak model] engine in model?.replaceEngine(engine) }
        doc.onStateChange = { [weak model, weak doc] in
            guard let model, let doc else { return }
            if let error = doc.lastSaveError {
                model.saveState = .failed(error)
            } else {
                model.saveState = doc.hasUnsavedChanges ? .edited : .saved
            }
        }
        doc.onError = { [weak model] message in model?.flash(message) }
    }

    private func recordRecent(_ url: URL) {
        let name = url.deletingPathExtension().lastPathComponent
        let bookmark = try? url.bookmarkData(options: BookmarkOptions.create, includingResourceValuesForKeys: nil, relativeTo: nil)
        recents.record(name: name, fileExtension: url.pathExtension.lowercased(), folder: Self.folderName(for: url), bookmark: bookmark)
    }

    private static func folderName(for url: URL) -> String {
        if DocumentLocations.isInDocuments(url) { return "Gridwork" }
        let path = url.path
        if path.contains("/Mobile Documents/") { return "iCloud Drive" }
        let parent = url.deletingLastPathComponent().lastPathComponent
        return parent.isEmpty ? "Files" : parent
    }
}

/// Bytes handed to the system's file exporter.
struct ExportFile: FileDocument {
    static var readableContentTypes: [UTType] { [.xlsx, .commaSeparatedText, .tabSeparatedText] }
    var data: Data

    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws { data = configuration.file.regularFileContents ?? Data() }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: data) }
}

/// Bookmark options that keep access to user-picked files across launches.
/// Under the Mac App Sandbox a bookmark must be created and resolved `.withSecurityScope`
/// (with the files.bookmarks.app-scope entitlement). iOS has no such option: its
/// bookmarks carry access implicitly. Either way, access is used between
/// startAccessingSecurityScopedResource() and stopAccessingSecurityScopedResource().
enum BookmarkOptions {
    #if targetEnvironment(macCatalyst)
    static let create: URL.BookmarkCreationOptions = [.withSecurityScope]
    static let resolve: URL.BookmarkResolutionOptions = [.withSecurityScope]
    #else
    static let create: URL.BookmarkCreationOptions = []
    static let resolve: URL.BookmarkResolutionOptions = []
    #endif
}

/// Minimal CSV/TSV reader: quoted fields, doubled quotes, CRLF.
enum DelimitedText {
    static func parse(_ text: String, separator: Character) -> [[String]] {
        var rows: [[String]] = []
        var row: [String] = []
        var field = ""
        var inQuotes = false
        var chars = Array(text)
        if chars.first == "\u{FEFF}" { chars.removeFirst() }
        var i = 0
        while i < chars.count {
            let c = chars[i]
            if inQuotes {
                if c == "\"" {
                    if i + 1 < chars.count, chars[i + 1] == "\"" {
                        field.append("\"")
                        i += 1
                    } else {
                        inQuotes = false
                    }
                } else {
                    field.append(c)
                }
            } else if c == "\"" {
                inQuotes = true
            } else if c == separator {
                row.append(field)
                field = ""
            } else if c == "\n" || c == "\r\n" || c == "\r" {
                row.append(field)
                rows.append(row)
                row = []
                field = ""
            } else {
                field.append(c)
            }
            i += 1
        }
        if !field.isEmpty || !row.isEmpty {
            row.append(field)
            rows.append(row)
        }
        return rows
    }
}
