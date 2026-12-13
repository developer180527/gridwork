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

    /// File types the Open panel offers.
    static let openableTypes: [UTType] = {
        var types: [UTType] = [.commaSeparatedText, .tabSeparatedText, .spreadsheet]
        if let xlsx = UTType("org.openxmlformats.spreadsheetml.sheet") { types.append(xlsx) }
        return types
    }()

    init(isUITesting: Bool = ProcessInfo.processInfo.arguments.contains("-UITestReset")) {
        recents = RecentsStore(resetForTesting: isUITesting)
    }

    // MARK: Actions

    func newSpreadsheet() {
        show(title: "Untitled", content: .blank)
    }

    func openSampleBudget() {
        recents.touchSample()
        show(title: RecentItem.sampleName, content: .sampleBudget)
    }

    func presentOpenPanel() {
        isImporterPresented = true
    }

    func handleImport(_ result: Result<[URL], Error>) {
        switch result {
        case .success(let urls):
            guard let url = urls.first else { return }
            open(url: url, bookmark: nil)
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
            open(url: url, bookmark: stale ? nil : bookmark)
        } catch {
            errorMessage = "“\(item.name)” can no longer be opened. It may have been moved or deleted."
        }
    }

    func closeSheet() {
        openSheet = nil
    }

    // MARK: Private

    private func show(title: String, content: WorkbookModel.Content) {
        do {
            show(try WorkbookModel(title: title, content: content))
        } catch {
            errorMessage = "Couldn’t create the spreadsheet: \(error.localizedDescription)"
        }
    }

    private func show(_ sheet: WorkbookModel) {
        sheet.onClose = { [weak self] in self?.closeSheet() }
        openSheet = sheet
    }

    /// Reads a user-picked file inside its security scope, so it works under the sandbox.
    private func open(url: URL, bookmark: Data?) {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }

        let name = url.deletingPathExtension().lastPathComponent
        let ext = url.pathExtension.lowercased()
        let sheet: WorkbookModel
        do {
            switch ext {
            case "csv", "tsv", "txt":
                let text = try String(contentsOf: url, encoding: .utf8)
                let rows = DelimitedText.parse(text, separator: ext == "tsv" ? "\t" : ",")
                sheet = try WorkbookModel(title: name, content: .rows(rows))
            case "xlsx", "xlsm":
                sheet = try WorkbookModel(title: name, content: .workbook(try IronCalcEngine(xlsxAt: url)))
            default:
                errorMessage = "Gridwork can’t open .\(ext) files yet. Save it as .xlsx or .csv and try again."
                return
            }
        } catch {
            errorMessage = "Couldn’t open “\(url.lastPathComponent)”: \(error.localizedDescription)"
            return
        }

        let savedBookmark = bookmark ?? (try? url.bookmarkData(options: BookmarkOptions.create,
                                                               includingResourceValuesForKeys: nil,
                                                               relativeTo: nil))
        recents.record(name: name, fileExtension: ext, folder: Self.folderName(for: url), bookmark: savedBookmark)
        show(sheet)
    }

    private static func folderName(for url: URL) -> String {
        let path = url.path
        if path.contains("/Mobile Documents/") { return "iCloud Drive" }
        let parent = url.deletingLastPathComponent().lastPathComponent
        return parent.isEmpty ? "Files" : parent
    }
}

/// Bookmark options that keep access to user-picked files across launches.
/// On the Mac the sandbox needs security-scoped bookmarks; iOS bookmarks carry the scope already.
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
