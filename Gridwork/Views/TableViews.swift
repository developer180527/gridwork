import SwiftUI

// MARK: - Filter menu

/// A column's filter: sort, pick values, or set a condition.
struct FilterMenu: View {
    let model: WorkbookModel
    let request: FilterMenuRequest
    @Environment(\.dismiss) private var dismiss

    private enum Mode: String, CaseIterable, Identifiable {
        case values = "Values", condition = "Condition"
        var id: String { rawValue }
    }

    @State private var data: FilterMenuData?
    @State private var mode = Mode.values
    @State private var search = ""
    /// Lowercased values that are ticked.
    @State private var ticked: Set<String> = []
    @State private var blanks = true
    @State private var first = FilterCondition(op: .contains, value: "")
    @State private var second = FilterCondition(op: .contains, value: "")
    @State private var useSecond = false
    @State private var both = true

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let data {
                Text(data.name.isEmpty ? "Column \(CellAddress.columnName(request.cell.col))" : data.name)
                    .font(.headline)
                    .lineLimit(1)
                HStack(spacing: 8) {
                    Button(data.numbers ? "Smallest First" : "Sort A to Z", systemImage: "arrow.up") { sort(true) }
                        .accessibilityIdentifier("filter.sortAscending")
                    Button(data.numbers ? "Largest First" : "Sort Z to A", systemImage: "arrow.down") { sort(false) }
                        .accessibilityIdentifier("filter.sortDescending")
                }
                .buttonStyle(.bordered)
                .controlSize(.small)

                if data.criteria == .kept {
                    Label("This column has a filter from another app that Gridwork keeps but can’t change.", systemImage: "info.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                } else {
                    Picker("Filter by", selection: $mode) {
                        ForEach(Mode.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    if mode == .values { valueList(data) } else { conditions }
                }

                HStack {
                    Button("Clear Filter", role: .destructive) {
                        model.setFilter(request.cell, nil)
                        dismiss()
                    }
                    .disabled(data.criteria == nil)
                    .accessibilityIdentifier("filter.clear")
                    Spacer()
                    Button("Apply") { apply(data) }
                        .buttonStyle(.borderedProminent)
                        .disabled(data.criteria == .kept || (mode == .values && ticked.isEmpty && !(blanks && data.blanks > 0)))
                        .keyboardShortcut(.defaultAction)
                        .accessibilityIdentifier("filter.apply")
                }
            } else {
                ProgressView().frame(maxWidth: .infinity)
            }
        }
        .padding(16)
        .frame(width: 320)
        .frame(minHeight: 200)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("filter.menu")
        .onAppear(perform: load)
    }

    private func valueList(_ data: FilterMenuData) -> some View {
        let shown = data.values.filter { search.isEmpty || $0.text.localizedCaseInsensitiveContains(search) }
        let allTicked = ticked.count == data.values.count && (blanks || data.blanks == 0)
        return VStack(alignment: .leading, spacing: 6) {
            TextField("Search", text: $search)
                .textFieldStyle(.roundedBorder)
                .autocorrectionDisabled()
                .accessibilityIdentifier("filter.search")
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if search.isEmpty {
                        row("Select All", count: nil, on: allTicked) {
                            if allTicked {
                                ticked = []
                                blanks = false
                            } else {
                                ticked = Set(data.values.map(\.id))
                                blanks = true
                            }
                        }
                        .accessibilityIdentifier("filter.selectAll")
                        Divider()
                    }
                    ForEach(shown) { v in
                        row(v.text, count: v.count, on: ticked.contains(v.id)) {
                            if ticked.contains(v.id) { ticked.remove(v.id) } else { ticked.insert(v.id) }
                        }
                        .accessibilityIdentifier("filter.value.\(v.text)")
                    }
                    if data.blanks > 0, search.isEmpty {
                        row("(Blanks)", count: data.blanks, on: blanks) { blanks.toggle() }
                            .accessibilityIdentifier("filter.blanks")
                    }
                }
            }
            .frame(height: min(260, CGFloat(shown.count + 2) * 34))
            .background(Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 8))
        }
    }

    private func row(_ title: String, count: Int?, on: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack {
                Image(systemName: on ? "checkmark.square.fill" : "square")
                    .foregroundStyle(on ? Color.accentColor : .secondary)
                Text(title).lineLimit(1)
                Spacer()
                if let count { Text("\(count)").foregroundStyle(.secondary).monospacedDigit() }
            }
            .padding(.horizontal, 10)
            .frame(height: 34)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private var conditions: some View {
        VStack(alignment: .leading, spacing: 10) {
            conditionRow($first, id: "first")
            Toggle("Add a second condition", isOn: $useSecond.animation())
                .font(.subheadline)
            if useSecond {
                Picker("Join", selection: $both) {
                    Text("And").tag(true)
                    Text("Or").tag(false)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                conditionRow($second, id: "second")
            }
            Text("Use * for any run of characters and ? for any one.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func conditionRow(_ c: Binding<FilterCondition>, id: String) -> some View {
        HStack {
            Picker("Condition", selection: c.op) {
                ForEach(FilterCondition.Op.allCases) { Text($0.title).tag($0) }
            }
            .labelsHidden()
            .fixedSize()
            TextField("Value", text: c.value)
                .textFieldStyle(.roundedBorder)
                .autocorrectionDisabled()
                .accessibilityIdentifier("filter.condition.\(id)")
        }
    }

    private func load() {
        guard let d = model.filterMenuData(request.cell) else { return dismiss() }
        data = d
        if d.numbers { first.op = .greater; second.op = .less }
        switch d.criteria {
        case .values(let values, let b)?:
            let set = Set(values.map { $0.trimmingCharacters(in: .whitespaces).lowercased() })
            ticked = Set(d.values.map(\.id).filter(set.contains))
            blanks = b
        case .condition(let f, let s, let and)?:
            mode = .condition
            first = f
            if let s { second = s; useSecond = true }
            both = and
        default:
            ticked = Set(d.values.map(\.id))
            blanks = true
        }
    }

    private func apply(_ data: FilterMenuData) {
        let criteria: FilterCriteria?
        switch mode {
        case .values:
            let everything = ticked.count == data.values.count && (blanks || data.blanks == 0)
            criteria = everything ? nil : .values(data.values.filter { ticked.contains($0.id) }.map(\.text), blanks: blanks)
        case .condition:
            guard !first.value.isEmpty else { return dismiss() }
            let s = useSecond && !second.value.isEmpty ? second : nil
            criteria = .condition(first, second: s, and: both)
        }
        model.setFilter(request.cell, criteria)
        dismiss()
    }

    private func sort(_ ascending: Bool) {
        model.sortFiltered(request.cell, ascending: ascending)
        dismiss()
    }
}

// MARK: - Table styles

/// A small picture of a table style: header, then striped rows.
struct TableStyleSwatch: View {
    let style: String
    var selected = false

    var body: some View {
        let p = TableStylePalette(style)
        VStack(spacing: 1) {
            Rectangle().fill(p.header).frame(height: 7)
            ForEach(0..<3) { i in
                Rectangle().fill(i % 2 == 0 ? p.band : p.body).frame(height: 6)
            }
        }
        .padding(2)
        .frame(width: 44, height: 34)
        .background(Color.white)
        .clipShape(RoundedRectangle(cornerRadius: 3))
        .overlay(RoundedRectangle(cornerRadius: 4).stroke(selected ? Color.accentColor : Color(.separator), lineWidth: selected ? 2.5 : 0.5))
        .accessibilityLabel(TableStyles.title(style))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// The swatch colors of a built-in style, from the standard Office theme (the engine
/// draws the real thing from the workbook's theme).
struct TableStylePalette {
    let header: Color, band: Color, body: Color

    init(_ style: String) {
        let accents = [0x000000, 0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47]
        let rest = style.replacingOccurrences(of: "TableStyle", with: "")
        let family = rest.prefix { $0.isLetter }
        let n = Int(rest.drop { $0.isLetter }) ?? 2
        let k = n - 1
        let accent = accents[k % 7]
        func color(_ hex: Int, tint: Double = 0) -> Color {
            func c(_ v: Int) -> Double {
                let x = Double(v) / 255
                return tint >= 0 ? x + (1 - x) * tint : x * (1 + tint)
            }
            return Color(red: c((hex >> 16) & 0xFF), green: c((hex >> 8) & 0xFF), blue: c(hex & 0xFF))
        }
        let dark = accent == 0
        switch (family, k / 7) {
        case ("Light", 0):
            header = color(accent, tint: dark ? 0.5 : 0.3); band = color(accent, tint: dark ? 0.85 : 0.8); body = .white
        case ("Light", _):
            header = color(accent); band = .white; body = .white
        case ("Medium", 0):
            header = color(accent); band = color(accent, tint: dark ? 0.75 : 0.8); body = .white
        case ("Medium", _):
            header = color(accent, tint: dark ? 0.35 : 0.6); band = color(accent, tint: dark ? 0.6 : 0.6); body = color(accent, tint: dark ? 0.85 : 0.8)
        default:
            header = .black; band = color(accent == 0 ? 0x404040 : accent, tint: -0.25); body = color(accent == 0 ? 0x595959 : accent, tint: -0.5)
        }
    }
}

struct TableStyleGallery: View {
    let selected: String?
    let pick: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(TableStyles.all, id: \.0) { family, styles in
                VStack(alignment: .leading, spacing: 4) {
                    Text(family).font(.caption).foregroundStyle(.secondary)
                    LazyVGrid(columns: Array(repeating: GridItem(.fixed(46), spacing: 6), count: 7), alignment: .leading, spacing: 6) {
                        ForEach(styles, id: \.self) { style in
                            Button { pick(style) } label: { TableStyleSwatch(style: style, selected: style == selected) }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier("tableStyle.\(style)")
                        }
                    }
                }
            }
        }
    }
}

// MARK: - Format as Table

struct TableSheet: View {
    let model: WorkbookModel
    @State var request: TableRequest
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Range", value: request.range.name)
                    Toggle("First row is a header", isOn: $request.header)
                        .accessibilityIdentifier("table.header")
                } footer: {
                    Text(request.header ? "The first row names the columns." : "A header row (Column1, Column2, …) is added above the data.")
                }
                Section("Style") {
                    TableStyleGallery(selected: request.style) { request.style = $0 }
                        .padding(.vertical, 4)
                }
            }
            .navigationTitle("Format as Table")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        model.createTable(request)
                        dismiss()
                    }
                    .accessibilityIdentifier("table.create")
                }
            }
        }
        .frame(minWidth: 420, minHeight: 460)
    }
}

// MARK: - Inspector

/// The table around the active cell: name, options and style.
struct TableInspectorSection: View {
    @Bindable var model: WorkbookModel
    let table: TableInfo
    @State private var name = ""

    var body: some View {
        InspectorSection("Table") {
            HStack {
                TextField("Name", text: $name)
                    .textFieldStyle(.roundedBorder)
                    .font(.body.monospaced())
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .onSubmit(rename)
                    .accessibilityIdentifier("table.name")
                Text(table.cells.name).font(.caption.monospaced()).foregroundStyle(.secondary)
            }
            VStack(alignment: .leading, spacing: 6) {
                toggle("Header Row", table.header, key: nil).disabled(true)
                toggle("Total Row", table.totals, key: "totals")
                toggle("Banded Rows", table.banded_rows, key: "banded_rows")
                toggle("Banded Columns", table.banded_columns, key: "banded_columns")
                toggle("First Column", table.first_column, key: "first_column")
                toggle("Last Column", table.last_column, key: "last_column")
                toggle("Filter Buttons", table.buttons, key: "buttons")
            }
            .font(.subheadline)
            TableStyleGallery(selected: table.style) { model.updateTable(table.name, ["style": $0]) }
            HStack(spacing: 6) {
                Button("Resize to \(model.selection.name)") { model.resizeTable(table.name, to: model.selection) }
                    .disabled(model.selection.minRow != table.cells.minRow || model.selection.isSingleCell)
                Button("Convert to Range") { model.convertTableToRange(table.name) }
                    .accessibilityIdentifier("table.convert")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
        }
        .onAppear { name = table.name }
        .onChange(of: table.name) { _, new in name = new }
    }

    private func toggle(_ title: String, _ value: Bool, key: String?) -> some View {
        Toggle(title, isOn: Binding(get: { value }, set: { on in
            if let key { model.updateTable(table.name, [key: on]) }
        }))
        .accessibilityIdentifier("table.\(key ?? "header")")
    }

    private func rename() {
        let new = name.trimmingCharacters(in: .whitespaces)
        guard !new.isEmpty, new != table.name else { return name = table.name }
        model.updateTable(table.name, ["name": new])
        if model.activeTable?.name != new { name = table.name }
    }
}
