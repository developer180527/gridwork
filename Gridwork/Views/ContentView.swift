import SwiftUI

struct ContentView: View {
    @Bindable var model: WorkbookModel

    var body: some View {
        VStack(spacing: 0) {
            TopBar(model: model)
            FormulaBar(model: model)
            FileBanner(model: model)
            HStack(spacing: 0) {
                GridView(model: model)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Spreadsheet grid")
                    .accessibilityIdentifier("editor.grid")
                    .overlay(alignment: .topLeading) { selectionToolbar }
                    .overlay(alignment: .topLeading) { filterMenuAnchor }
                    .clipped()
                if model.isInspectorOpen {
                    InspectorPanel(model: model)
                        .transition(.move(edge: .trailing))
                }
            }
            StatusBar(model: model)
        }
        .overlay {
            if model.isPaletteOpen {
                CommandPalette(model: model)
            }
        }
        .overlay(alignment: .bottom) {
            if let toast = model.toast {
                Text(toast)
                    .font(.subheadline)
                    .foregroundStyle(.white)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 10)
                    .background(Color.black.opacity(0.85), in: RoundedRectangle(cornerRadius: 12))
                    .padding(.bottom, 60)
                    .transition(.opacity)
            }
        }
        .animation(.snappy, value: model.toast)
        .sheet(item: Binding(get: { model.sortRequest.map(SortSheetItem.init) }, set: { model.sortRequest = $0?.request })) { item in
            SortSheet(model: model, request: item.request)
        }
        .sheet(item: $model.tableRequest) { request in
            TableSheet(model: model, request: request)
        }
        // The formula bar sits at the top, so the layout never needs to move for the keyboard.
        // Without this, iPadOS's floating keyboard makes SwiftUI shrink the whole window.
        // A docked keyboard is handled by the grid as extra scroll room (GridScrollView).
        .ignoresSafeArea(.keyboard)
    }

    /// An invisible view over the tapped filter button, for its menu to point at.
    @ViewBuilder
    private var filterMenuAnchor: some View {
        if let request = model.filterMenu {
            Color.clear
                .frame(width: request.anchor.width, height: request.anchor.height)
                .popover(isPresented: Binding(get: { model.filterMenu == request }, set: { if !$0 { model.filterMenu = nil } })) {
                    FilterMenu(model: model, request: request)
                        .presentationCompactAdaptation(.popover)
                }
                .padding(.leading, request.anchor.minX)
                .padding(.top, request.anchor.minY)
                .id(request.id)
        }
    }

    @ViewBuilder
    private var selectionToolbar: some View {
        if let r = model.selectionFrameInGrid, model.draft == nil, !model.isPaletteOpen, !model.isEditMenuVisible, model.selectedChartID == nil {
            let size = model.gridViewportSize
            let width: CGFloat = 380
            let x = max(GridMetrics.rowHeaderWidth + 4, min(r.minX, size.width - width - 8))
            let below = r.maxY + 8
            let y = below + 52 < size.height ? below : max(GridMetrics.colHeaderHeight + 4, r.minY - 52)
            SelectionToolbar(model: model)
                .offset(x: x, y: y)
        }
    }
}

/// Identifies a sort request for `.sheet(item:)`.
private struct SortSheetItem: Identifiable {
    let request: SortRequest
    var id: String { request.range.name }
}
