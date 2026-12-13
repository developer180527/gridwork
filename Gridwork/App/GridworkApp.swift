import SwiftUI

@main
struct GridworkApp: App {
    @State private var app = AppModel()

    var body: some Scene {
        WindowGroup {
            RootView(app: app)
        }
        .commands {
            // Inserted rather than replacing `.newItem`: Mac Catalyst ignores the replacement
            // and keeps its own File items, so a replacement there showed nothing of ours.
            CommandGroup(before: .newItem) {
                Button("New Spreadsheet") { app.newSpreadsheet() }
                    .keyboardShortcut("n")
                Button("Open…") { app.presentOpenPanel() }
                    .keyboardShortcut("o")
                Button("Save") { app.save() }
                    .keyboardShortcut("s")
                    .disabled(app.openSheet == nil)
                Button("Save a Copy…") { app.saveCopy(as: .xlsx, thenOpen: true) }
                    .keyboardShortcut("s", modifiers: [.command, .option, .shift])
                    .disabled(app.openSheet == nil)
                Button("Export as CSV…") { app.saveCopy(as: .csv, thenOpen: false) }
                    .disabled(app.openSheet == nil)
                Button("Close Spreadsheet") { app.closeSheet() }
                    .keyboardShortcut("w", modifiers: [.command, .shift])
                    .disabled(app.openSheet == nil)
                Divider()
            }
            CommandGroup(after: .pasteboard) {
                Divider()
                Button("Fill Down") { app.openSheet?.fillDown() }
                    .keyboardShortcut("d")
                Button("Fill Right") { app.openSheet?.fillRight() }
                    .keyboardShortcut("r")
                Divider()
                Button("Find…") { app.openSheet?.showFind() }
                    .keyboardShortcut("f")
                    .disabled(app.openSheet == nil)
                Button("Find and Replace…") { app.openSheet?.showFind(replace: true) }
                    .keyboardShortcut("f", modifiers: [.command, .option])
                    .disabled(app.openSheet == nil)
                Button("Find Next") { app.openSheet?.findNext() }
                    .keyboardShortcut("g")
                    .disabled(app.openSheet?.finder == nil)
                Button("Find Previous") { app.openSheet?.findNext(backward: true) }
                    .keyboardShortcut("g", modifiers: [.command, .shift])
                    .disabled(app.openSheet?.finder == nil)
            }
            CommandMenu("Sheet") {
                Button("Command Palette") { app.openSheet?.isPaletteOpen = true }
                    .keyboardShortcut("k")
                Button("AutoSum") { app.openSheet?.autoSum() }
                    .keyboardShortcut("=", modifiers: .option)
                Divider()
                Button("Insert Row Above") { app.openSheet?.insertRows(above: true) }
                Button("Insert Column Left") { app.openSheet?.insertColumns(left: true) }
                Button("Delete Rows") { app.openSheet?.deleteRows() }
                Button("Delete Columns") { app.openSheet?.deleteColumns() }
                Divider()
                Button("Add Sheet") { app.openSheet?.addSheet() }
                    .keyboardShortcut("t", modifiers: [.command, .shift])
                Button("Next Sheet") { app.openSheet?.cycleSheet(1) }
                    .keyboardShortcut("]", modifiers: [.command, .shift])
                Button("Previous Sheet") { app.openSheet?.cycleSheet(-1) }
                    .keyboardShortcut("[", modifiers: [.command, .shift])
                Divider()
                Button("Freeze Panes at Selection") { app.openSheet?.freezeAtSelection() }
                Button("Unfreeze Panes") { app.openSheet?.freeze(rows: 0, columns: 0) }
                Button("Toggle Inspector") { app.openSheet?.isInspectorOpen.toggle() }
                    .keyboardShortcut("i", modifiers: [.command, .option])
            }
            CommandMenu("Data") {
                Button("Sort Ascending") { app.openSheet?.quickSort(ascending: true) }
                Button("Sort Descending") { app.openSheet?.quickSort(ascending: false) }
                Button("Custom Sort…") { app.openSheet?.showSortDialog() }
                    .keyboardShortcut("s", modifiers: [.command, .shift])
                Divider()
                Button("Filter") { app.openSheet?.toggleFilter() }
                    .keyboardShortcut("l", modifiers: [.command, .shift])
                Button("Reapply Filter") { app.openSheet?.reapplyFilter() }
                Button("Format as Table…") { app.openSheet?.showTableDialog() }
                    .keyboardShortcut("t", modifiers: [.command, .option])
                Divider()
                Button("Data Validation…") { app.openSheet?.showValidationDialog() }
                Button(app.openSheet?.circlesInvalidData == true ? "Clear Validation Circles" : "Circle Invalid Data") {
                    app.openSheet?.toggleInvalidCircles()
                }
                Divider()
                Menu("Insert Chart") {
                    ForEach(ChartKind.allCases) { kind in
                        Button(kind.title) { app.openSheet?.insertChart(kind) }
                    }
                }
            }
            CommandMenu("Format") {
                Button("Bold") { app.openSheet?.toggleBold() }
                    .keyboardShortcut("b")
                Button("Italic") { app.openSheet?.toggleItalic() }
                    .keyboardShortcut("i")
                Button("Underline") { app.openSheet?.toggleUnderline() }
                    .keyboardShortcut("u")
                Divider()
                Button("Currency") { app.openSheet?.setNumberFormat(.currency) }
                    .keyboardShortcut("4", modifiers: [.command, .shift])
                Button("Percent") { app.openSheet?.setNumberFormat(.percent) }
                    .keyboardShortcut("5", modifiers: [.command, .shift])
                Button("General") { app.openSheet?.setNumberFormat(.general) }
                    .keyboardShortcut("0", modifiers: [.command, .shift])
                Divider()
                Button("Merge & Center") { app.openSheet?.merge("center") }
                Button("Unmerge") { app.openSheet?.unmerge() }
                Button("Clear Formatting") { app.openSheet?.clearFormatting() }
            }
        }
    }
}

/// Shows the home screen or the open spreadsheet, and owns the Open panel.
struct RootView: View {
    @Bindable var app: AppModel
    @Environment(\.scenePhase) private var scenePhase

    private var closeMessage: String {
        switch app.openSheet?.fileKind {
        case .sample: "The sample isn’t saved. Save a copy to keep what you changed."
        case .legacy: "Excel 97–2003 workbooks aren’t written over. Save a copy as .xlsx to keep your changes."
        default: "This workbook has features Gridwork can’t save yet, so the original isn’t changed. Save a copy to keep your changes."
        }
    }

    var body: some View {
        Group {
            if let sheet = app.openSheet {
                ContentView(model: sheet)
                    // A new workbook gets a fresh editor; the grid view holds on to its model.
                    .id(ObjectIdentifier(sheet))
                    .transition(.opacity)
            } else {
                HomeView(app: app)
                    .transition(.opacity)
            }
        }
        .animation(.easeInOut(duration: 0.2), value: app.openSheet == nil)
        // SwiftUI's file importer runs out of process and hands back a security-scoped URL,
        // so it works inside the App Sandbox (iPadOS and Mac) without extra file access.
        .fileImporter(isPresented: $app.isImporterPresented,
                      allowedContentTypes: AppModel.openableTypes,
                      allowsMultipleSelection: false) { result in
            app.handleImport(result)
        }
        .fileExporter(isPresented: Binding(get: { app.pendingExport != nil }, set: { if !$0 { app.pendingExport = nil } }),
                      document: app.pendingExport?.file,
                      contentType: app.pendingExport?.type ?? .xlsx,
                      defaultFilename: app.pendingExport?.filename) { result in
            app.handleExport(result)
        }
        // Files opened from the Files app or Finder ("Open in Gridwork"), in place.
        .onOpenURL { url in app.open(url: url) }
        .onChange(of: scenePhase) { _, phase in
            if phase != .active { app.saveNow() }
        }
        .confirmationDialog("Keep your changes?", isPresented: $app.isConfirmingClose, titleVisibility: .visible) {
            Button("Save a Copy…") { app.saveCopy(as: .xlsx, thenOpen: false, closeAfter: true) }
            Button("Discard Changes", role: .destructive) { app.closeDocumentNow() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(closeMessage)
        }
        .alert("Gridwork", isPresented: Binding(
            get: { app.errorMessage != nil },
            set: { if !$0 { app.errorMessage = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(app.errorMessage ?? "")
        }
    }
}
