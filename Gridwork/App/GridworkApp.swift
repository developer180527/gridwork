import SwiftUI

@main
struct GridworkApp: App {
    @State private var app = AppModel()

    var body: some Scene {
        WindowGroup {
            RootView(app: app)
        }
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("New Spreadsheet") { app.newSpreadsheet() }
                    .keyboardShortcut("n")
                Button("Open…") { app.presentOpenPanel() }
                    .keyboardShortcut("o")
                Button("Close Spreadsheet") { app.closeSheet() }
                    .keyboardShortcut("w")
                    .disabled(app.openSheet == nil)
            }
            CommandMenu("Sheet") {
                Button("Command Palette") { app.openSheet?.isPaletteOpen = true }
                    .keyboardShortcut("k")
                Button("AutoSum") { app.openSheet?.autoSum() }
                    .keyboardShortcut("=", modifiers: .option)
                Button("Toggle Inspector") { app.openSheet?.isInspectorOpen.toggle() }
                    .keyboardShortcut("i", modifiers: [.command, .option])
            }
            CommandMenu("Format") {
                Button("Bold") { app.openSheet?.toggleBold() }
                    .keyboardShortcut("b")
                Button("Currency") { app.openSheet?.setFormat(.currency) }
                    .keyboardShortcut("4", modifiers: [.command, .shift])
                Button("Percent") { app.openSheet?.setFormat(.percent) }
                    .keyboardShortcut("5", modifiers: [.command, .shift])
                Button("General") { app.openSheet?.setFormat(.general) }
                    .keyboardShortcut("0", modifiers: [.command, .shift])
            }
        }
    }
}

/// Shows the home screen or the open spreadsheet, and owns the Open panel.
struct RootView: View {
    @Bindable var app: AppModel

    var body: some View {
        Group {
            if let sheet = app.openSheet {
                ContentView(model: sheet)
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
        .alert("Couldn’t Open", isPresented: Binding(
            get: { app.errorMessage != nil },
            set: { if !$0 { app.errorMessage = nil } })) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(app.errorMessage ?? "")
        }
    }
}
