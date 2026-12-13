import SwiftUI

// MARK: - Pivot inspector

/// Builds a pivot table: tick fields (numbers go to Values, the rest to Rows), then move
/// them between areas, pick how values are summarized and which items show.
struct PivotInspector: View {
    @Bindable var model: WorkbookModel
    let spot: PivotSpot
    @State private var sourceText = ""
    @State private var itemsFor: ItemsTarget?

    private struct ItemsTarget: Identifiable {
        let field: PivotSourceField
        var id: String { field.name }
    }

    var body: some View {
        let info = model.pivotInfo(spot.id)
        let p = info.pivot
        VStack(alignment: .leading, spacing: 22) {
            VStack(alignment: .leading, spacing: 8) {
                Text("PIVOT TABLE").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                CommitField(prompt: "Name", text: p.name, id: "pivot.name") { model.updatePivot(spot.id, ["name": $0]) }
                HStack {
                    TextField("Data", text: $sourceText)
                        .textFieldStyle(.roundedBorder)
                        .font(.callout.monospaced())
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                        .onSubmit(applySource)
                        .accessibilityIdentifier("pivot.source")
                    Button("Apply", action: applySource)
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        .disabled(sourceText.isEmpty || sourceText == info.source)
                }
                Button("Refresh", systemImage: "arrow.clockwise") { model.refreshPivots(spot.id) }
                    .font(.subheadline)
                    .accessibilityIdentifier("pivot.refresh")
                if let problem = info.problem {
                    Label(problem, systemImage: "exclamationmark.triangle.fill")
                        .font(.caption)
                        .foregroundStyle(.orange)
                }
            }

            section("Fields") {
                if info.fields.isEmpty {
                    Text("No fields: the data needs a row of names at the top.").font(.caption).foregroundStyle(.secondary)
                }
                ForEach(info.fields) { field in
                    HStack(spacing: 8) {
                        Button { model.togglePivotField(spot.id, field) } label: {
                            HStack(spacing: 8) {
                                Image(systemName: p.uses(field.name) ? "checkmark.square.fill" : "square")
                                    .foregroundStyle(p.uses(field.name) ? Color.accentColor : .secondary)
                                Text(field.name).lineLimit(1)
                                Spacer(minLength: 0)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(field.name)
                        .accessibilityAddTraits(p.uses(field.name) ? .isSelected : [])
                        .accessibilityIdentifier("pivot.field.\(field.name)")
                        Menu {
                            ForEach(PivotArea.allCases) { area in
                                Button("Add to \(area.rawValue)", systemImage: area.symbol) { model.addPivotField(spot.id, field.name, to: area) }
                            }
                        } label: {
                            Image(systemName: "plus.circle").foregroundStyle(.secondary)
                        }
                        .accessibilityLabel("Add \(field.name)")
                        .accessibilityIdentifier("pivot.add.\(field.name)")
                    }
                    .font(.subheadline)
                }
            }

            ForEach([PivotArea.filters, .columns, .rows]) { area in
                section(area.rawValue, symbol: area.symbol) {
                    let list = p.fields(in: area)
                    if list.isEmpty {
                        placeholder(area)
                    }
                    ForEach(Array(list.enumerated()), id: \.element) { i, name in
                        areaRow(info, area: area, index: i, count: list.count, name: name)
                    }
                }
            }

            section("Values", symbol: PivotArea.values.symbol) {
                if p.values.isEmpty {
                    placeholder(.values)
                }
                ForEach(Array(p.values.enumerated()), id: \.offset) { i, v in
                    valueRow(info, index: i, value: v)
                }
            }

            section("Show") {
                Toggle("Grand Total Row", isOn: Binding(get: { p.grand_row }, set: { model.updatePivot(spot.id, ["grand_row": $0]) }))
                    .accessibilityIdentifier("pivot.grandRow")
                Toggle("Grand Total Column", isOn: Binding(get: { p.grand_column }, set: { model.updatePivot(spot.id, ["grand_column": $0]) }))
                    .accessibilityIdentifier("pivot.grandColumn")
                Toggle("Subtotals", isOn: Binding(get: { p.subtotals }, set: { model.updatePivot(spot.id, ["subtotals": $0]) }))
                    .accessibilityIdentifier("pivot.subtotals")
            }
            .font(.subheadline)

            Button("Delete Pivot Table", systemImage: "trash", role: .destructive) { model.deletePivot(spot.id) }
                .font(.subheadline)
                .accessibilityIdentifier("pivot.delete")
        }
        .onAppear { sourceText = info.source }
        .onChange(of: info.source) { _, s in sourceText = s }
        .sheet(item: $itemsFor) { target in
            PivotItemsSheet(field: target.field, hidden: Set(p.hidden[target.field.name] ?? [])) { hidden in
                model.setPivotHidden(spot.id, field: target.field.name, hidden: hidden)
            }
        }
    }

    private func applySource() {
        let text = sourceText.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else { return }
        if !model.updatePivot(spot.id, ["source": text]) { sourceText = model.pivotInfo(spot.id).source }
    }

    private func placeholder(_ area: PivotArea) -> some View {
        Text(area == .values ? "Add a field to summarize" : "None")
            .font(.caption)
            .foregroundStyle(.tertiary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 6)
            .padding(.horizontal, 8)
            .background(RoundedRectangle(cornerRadius: 6).strokeBorder(style: StrokeStyle(lineWidth: 1, dash: [4])).foregroundStyle(.quaternary))
    }

    private func areaRow(_ info: PivotInfo, area: PivotArea, index: Int, count: Int, name: String) -> some View {
        let hidden = info.pivot.hidden[name]?.count ?? 0
        return HStack(spacing: 6) {
            Text(name).lineLimit(1)
            Spacer(minLength: 0)
            if let field = info.fields.first(where: { $0.name == name }) {
                Button { itemsFor = ItemsTarget(field: field) } label: {
                    Image(systemName: hidden > 0 ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease.circle")
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(hidden > 0 ? "Filter \(name), \(hidden) hidden" : "Filter \(name)")
                .accessibilityIdentifier("pivot.items.\(name)")
            }
            Menu {
                if index > 0 { Button("Move Up", systemImage: "arrow.up") { model.movePivotField(spot.id, in: area, from: index, by: -1) } }
                if index < count - 1 { Button("Move Down", systemImage: "arrow.down") { model.movePivotField(spot.id, in: area, from: index, by: 1) } }
                ForEach(PivotArea.allCases.filter { $0 != area }) { other in
                    Button(other == .values ? "Add to Values" : "Move to \(other.rawValue)", systemImage: other.symbol) {
                        model.addPivotField(spot.id, name, to: other)
                    }
                }
                Divider()
                Button("Remove", systemImage: "minus.circle", role: .destructive) { model.removePivotField(spot.id, name, from: area) }
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .accessibilityLabel("\(name) options")
            .accessibilityIdentifier("pivot.\(area.key).\(name)")
        }
        .font(.subheadline)
        .padding(.vertical, 5)
        .padding(.horizontal, 8)
        .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 6))
    }

    private func valueRow(_ info: PivotInfo, index: Int, value: PivotValueField) -> some View {
        HStack(spacing: 6) {
            Text(value.caption).lineLimit(1)
            Spacer(minLength: 0)
            Menu {
                Section("Summarize by") {
                    ForEach(PivotSummary.allCases) { s in
                        Button { model.setPivotSummary(spot.id, index: index, s) } label: {
                            if s == value.summary { Label(s.title, systemImage: "checkmark") } else { Text(s.title) }
                        }
                    }
                }
                if index > 0 { Button("Move Up", systemImage: "arrow.up") { model.movePivotField(spot.id, in: .values, from: index, by: -1) } }
                if index < info.pivot.values.count - 1 {
                    Button("Move Down", systemImage: "arrow.down") { model.movePivotField(spot.id, in: .values, from: index, by: 1) }
                }
                Divider()
                Button("Remove", systemImage: "minus.circle", role: .destructive) { model.removePivotField(spot.id, value.field, from: .values, index: index) }
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .accessibilityLabel("\(value.caption) options")
            .accessibilityIdentifier("pivot.value.\(index)")
        }
        .font(.subheadline)
        .padding(.vertical, 5)
        .padding(.horizontal, 8)
        .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 6))
    }

    private func section<Content: View>(_ title: String, symbol: String? = nil, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 5) {
                if let symbol { Image(systemName: symbol).foregroundStyle(.secondary) }
                Text(title)
            }
            .font(.caption.weight(.semibold))
            content()
        }
    }
}

// MARK: - Items of a field

/// Which items of a field the pivot table shows.
struct PivotItemsSheet: View {
    let field: PivotSourceField
    @State var hidden: Set<String>
    let apply: ([String]) -> Void
    @Environment(\.dismiss) private var dismiss

    init(field: PivotSourceField, hidden: Set<String>, apply: @escaping ([String]) -> Void) {
        self.field = field
        _hidden = State(initialValue: hidden)
        self.apply = apply
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Button(hidden.isEmpty ? "Clear All" : "Select All") {
                        hidden = hidden.isEmpty ? Set(field.items) : []
                    }
                    .accessibilityIdentifier("pivot.items.all")
                }
                Section {
                    ForEach(field.items, id: \.self) { item in
                        Button {
                            if hidden.contains(item) { hidden.remove(item) } else { hidden.insert(item) }
                        } label: {
                            HStack {
                                Image(systemName: hidden.contains(item) ? "square" : "checkmark.square.fill")
                                    .foregroundStyle(hidden.contains(item) ? Color.secondary : Color.accentColor)
                                Text(item).foregroundStyle(.primary)
                            }
                        }
                        .accessibilityLabel(item)
                        .accessibilityAddTraits(hidden.contains(item) ? [] : .isSelected)
                        .accessibilityIdentifier("pivot.item.\(item)")
                    }
                }
            }
            .navigationTitle(field.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        apply(field.items.filter { hidden.contains($0) })
                        dismiss()
                    }
                    .disabled(hidden.count == field.items.count)
                    .accessibilityIdentifier("pivot.items.done")
                }
            }
        }
        .frame(minWidth: 320, minHeight: 420)
    }
}
