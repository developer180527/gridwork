import SwiftUI

struct ContentView: View {
    @Bindable var model: WorkbookModel

    var body: some View {
        VStack(spacing: 0) {
            TopBar(model: model)
            FormulaBar(model: model)
            FileBanner(model: model)
            if model.finder != nil {
                FindBar(model: model)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
            HStack(spacing: 0) {
                GridView(model: model)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Spreadsheet grid")
                    .accessibilityIdentifier("editor.grid")
                    .overlay(alignment: .topLeading) { selectionToolbar }
                    .overlay(alignment: .topLeading) { filterMenuAnchor }
                    .overlay(alignment: .topLeading) { validationListAnchor }
                    .overlay(alignment: .topLeading) { validationPrompt }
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
        .animation(.snappy(duration: 0.2), value: model.finder == nil)
        .sheet(item: Binding(get: { model.sortRequest.map(SortSheetItem.init) }, set: { model.sortRequest = $0?.request })) { item in
            SortSheet(model: model, request: item.request)
        }
        .sheet(item: $model.tableRequest) { request in
            TableSheet(model: model, request: request)
        }
        .sheet(item: $model.validationRequest) { request in
            ValidationSheet(model: model, request: request)
        }
        .validationAlert(model)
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

    /// An invisible view over a list's dropdown button, for its values to point at.
    @ViewBuilder
    private var validationListAnchor: some View {
        if let request = model.validationList {
            Color.clear
                .frame(width: request.anchor.width, height: request.anchor.height)
                .popover(isPresented: Binding(get: { model.validationList == request }, set: { if !$0 { model.validationList = nil } })) {
                    ValidationListMenu(model: model, request: request)
                        .presentationCompactAdaptation(.popover)
                }
                .padding(.leading, request.anchor.minX)
                .padding(.top, request.anchor.minY)
                .id(request.id)
        }
    }

    /// The input message of the selected cell's rule, beside the selection.
    @ViewBuilder
    private var validationPrompt: some View {
        if let r = model.selectionFrameInGrid, !model.isPaletteOpen, model.selectedChartID == nil, model.validationList == nil,
           let info = model.activeValidation, !(info.prompt.isEmpty && info.prompt_title.isEmpty) {
            let size = model.gridViewportSize
            let x = min(r.maxX + (model.hasListButton(model.activeCell) ? 30 : 8), max(0, size.width - 250))
            let y = max(GridMetrics.colHeaderHeight + 4, r.minY - 4)
            ValidationPrompt(title: info.prompt_title, message: info.prompt)
                .padding(.leading, x)
                .padding(.top, y)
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
