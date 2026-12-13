import SwiftUI

/// The side panel: formatting for the selection (Cell), rules, names and view options
/// for the sheet (Sheet), and theme, locale and time zone (Workbook).
struct InspectorPanel: View {
    @Bindable var model: WorkbookModel

    var body: some View {
        VStack(spacing: 0) {
            Picker("Inspector", selection: $model.inspectorTab) {
                ForEach(InspectorTab.allCases.filter { ($0 != .chart || model.selectedChartID != nil) && ($0 != .pivot || model.activePivot != nil) }) {
                    Text($0.rawValue).tag($0)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .padding(12)
            .accessibilityIdentifier("inspector.tab")
            Divider()
            ScrollView {
                Group {
                    switch model.inspectorTab {
                    case .cell: CellInspector(model: model)
                    case .chart:
                        if let spec = model.selectedChart {
                            ChartInspector(model: model, spec: spec)
                        } else {
                            CellInspector(model: model)
                        }
                    case .pivot:
                        if let spot = model.activePivot {
                            PivotInspector(model: model, spot: spot)
                        } else {
                            CellInspector(model: model)
                        }
                    case .sheet: SheetInspector(model: model)
                    case .workbook: WorkbookInspector(model: model)
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .frame(width: 300)
        .background(Color(.secondarySystemBackground).opacity(0.5))
        .overlay(alignment: .leading) { Divider() }
    }
}

// MARK: - Cell

private struct CellInspector: View {
    @Bindable var model: WorkbookModel
    @State private var linkText = ""

    var body: some View {
        let s = model.stats
        let style = model.activeStyle
        let format = style.num_fmt
        VStack(alignment: .leading, spacing: 22) {
            VStack(alignment: .leading, spacing: 2) {
                Text("SELECTION").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                Text(model.selection.name).font(.system(.title3, design: .monospaced).weight(.semibold))
            }
            if let table = model.activeTable {
                TableInspectorSection(model: model, table: table)
            }
            ValidationInspectorSection(model: model)
            HStack(spacing: 8) {
                stat("Sum", s.count > 0 ? ValueFormatter.string(s.sum, formatCode: format) : "—")
                stat("Average", s.average.map { ValueFormatter.string($0, formatCode: format) } ?? "—")
                stat("Count", "\(s.count)")
            }

            InspectorSection("Number format") {
                Menu {
                    ForEach(NumberFormatPreset.allCases) { preset in
                        Button(preset.rawValue) { model.setNumberFormat(preset) }
                    }
                } label: {
                    HStack {
                        Text(model.activeNumberFormat?.rawValue ?? "Custom")
                        Spacer()
                        Image(systemName: "chevron.up.chevron.down").font(.caption)
                    }
                    .padding(.horizontal, 10)
                    .frame(height: 32)
                    .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 8))
                }
                .accessibilityIdentifier("inspector.numberFormat")
                Text(format).font(.caption.monospaced()).foregroundStyle(.secondary)
            }

            InspectorSection("Text") {
                HStack(spacing: 6) {
                    toggle("bold", "Bold", on: style.bold, id: "inspector.bold") { model.toggleBold() }
                    toggle("italic", "Italic", on: style.italic, id: "inspector.italic") { model.toggleItalic() }
                    toggle("underline", "Underline", on: style.underline, id: "inspector.underline") { model.toggleUnderline() }
                    toggle("strikethrough", "Strikethrough", on: style.strike, id: "inspector.strike") { model.toggleStrikethrough() }
                }
                HStack {
                    Text("Size").font(.subheadline)
                    Spacer()
                    Stepper("\(style.size) pt", value: Binding(get: { style.size }, set: { model.setFontSize($0) }), in: 6...72)
                        .font(.subheadline.monospacedDigit())
                        .fixedSize()
                }
                ColorRow(title: "Text color", hex: style.font_color, clearTitle: "Automatic") { model.setFontColor($0) }
                ColorRow(title: "Fill", hex: style.fill, clearTitle: "No fill") { model.setFillColor($0) }
            }

            InspectorSection("Alignment") {
                Picker("Horizontal", selection: Binding(
                    get: { ["left", "center", "right"].contains(style.horizontal) ? style.horizontal : "general" },
                    set: { model.setHorizontalAlignment($0) })) {
                    Image(systemName: "textformat.abc").tag("general").accessibilityLabel("Automatic")
                    Image(systemName: "text.alignleft").tag("left").accessibilityLabel("Left")
                    Image(systemName: "text.aligncenter").tag("center").accessibilityLabel("Center")
                    Image(systemName: "text.alignright").tag("right").accessibilityLabel("Right")
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                Picker("Vertical", selection: Binding(
                    get: { ["top", "center"].contains(style.vertical) ? style.vertical : "bottom" },
                    set: { model.setVerticalAlignment($0) })) {
                    Text("Top").tag("top")
                    Text("Middle").tag("center")
                    Text("Bottom").tag("bottom")
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                Toggle("Wrap text", isOn: Binding(get: { style.wrap }, set: { _ in model.toggleWrap() }))
                    .font(.subheadline)
            }

            InspectorSection("Borders and merging") {
                HStack(spacing: 6) {
                    Menu {
                        Button("All Borders") { model.setBorder("All") }
                        Button("Outside Borders") { model.setBorder("Outer") }
                        Button("Inside Borders") { model.setBorder("Inner") }
                        Divider()
                        Button("Top") { model.setBorder("Top") }
                        Button("Bottom") { model.setBorder("Bottom") }
                        Button("Left") { model.setBorder("Left") }
                        Button("Right") { model.setBorder("Right") }
                        Divider()
                        Button("Thick Outside") { model.setBorder("Outer", style: "thick") }
                        Button("Double Bottom") { model.setBorder("Bottom", style: "double") }
                        Divider()
                        Button("No Borders", role: .destructive) { model.setBorder("None") }
                    } label: {
                        Label("Borders", systemImage: "square.dashed").frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier("inspector.borders")
                    Menu {
                        Button("Merge & Center") { model.merge("center") }
                        Button("Merge Cells") { model.merge("merge") }
                        Button("Merge Across") { model.merge("across") }
                        Button("Merge Down") { model.merge("down") }
                        Divider()
                        Button("Unmerge") { model.unmerge() }
                    } label: {
                        Label("Merge", systemImage: "rectangle.compress.vertical").frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier("inspector.merge")
                }
                .controlSize(.small)
            }

            InspectorSection("Cell style") {
                Menu {
                    ForEach(model.namedStyles, id: \.self) { name in
                        Button(name) { model.applyNamedStyle(name) }
                    }
                } label: {
                    Label("Apply a style", systemImage: "paintbrush").frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .accessibilityIdentifier("inspector.cellStyle")
                Button("Clear Formatting", systemImage: "eraser") { model.clearFormatting() }
                    .font(.subheadline)
            }

            InspectorSection("Link") {
                let link = model.activeLink
                TextField("https://… or Sheet2!A1", text: $linkText)
                    .textFieldStyle(.roundedBorder)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .onSubmit { model.setLink(linkText) }
                    .accessibilityIdentifier("inspector.linkField")
                HStack {
                    Button(link == nil ? "Add Link" : "Update") { model.setLink(linkText) }
                        .disabled(linkText.trimmingCharacters(in: .whitespaces).isEmpty)
                    if link != nil {
                        Button("Open") { model.openLink() }
                        Button("Remove", role: .destructive) { model.removeLink() }
                    }
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }
            .onAppear { linkText = model.activeLink?.destination ?? "" }
            .onChange(of: model.selection) { linkText = model.activeLink?.destination ?? "" }
            .onChange(of: model.revision) { linkText = model.activeLink?.destination ?? linkText }
        }
    }

    private func stat(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption2).foregroundStyle(.secondary)
            Text(value).font(.footnote.weight(.semibold).monospacedDigit()).lineLimit(1).minimumScaleFactor(0.7)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 10))
    }

    private func toggle(_ symbol: String, _ label: String, on: Bool, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .frame(maxWidth: .infinity, minHeight: 32)
                .background(on ? Color.accentColor.opacity(0.18) : Color(.systemBackground), in: RoundedRectangle(cornerRadius: 8))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityValue(on ? "on" : "off")
        .accessibilityIdentifier(id)
    }
}

/// A color well with a "none" option; reports "#RRGGBB", or "" for none.
private struct ColorRow: View {
    let title: String
    let hex: String
    let clearTitle: String
    let onChange: (String) -> Void

    var body: some View {
        HStack {
            Text(title).font(.subheadline)
            Spacer()
            if !hex.isEmpty {
                Button(clearTitle) { onChange("") }
                    .font(.caption)
                    .buttonStyle(.borderless)
            }
            ColorPicker(title, selection: Binding(
                get: { Color(hex: hex) ?? .clear },
                set: { onChange(UIColor($0).hexString) }), supportsOpacity: false)
                .labelsHidden()
        }
    }
}

// MARK: - Sheet

private struct SheetInspector: View {
    @Bindable var model: WorkbookModel
    @State private var ruleValue = ""
    @State private var newName = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            InspectorSection("Conditional formatting") {
                let rules = model.conditionalRules
                if rules.isEmpty {
                    Text("No rules on this sheet.").font(.subheadline).foregroundStyle(.secondary)
                }
                ForEach(rules) { rule in
                    HStack {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(Self.describe(rule.kind)).font(.subheadline)
                            Text(rule.range).font(.caption.monospaced()).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button(role: .destructive) { model.deleteRule(rule) } label: {
                            Image(systemName: "minus.circle")
                        }
                        .buttonStyle(.borderless)
                        .accessibilityLabel("Delete rule on \(rule.range)")
                    }
                    .padding(8)
                    .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 8))
                }
                TextField("Value for “greater than”, “contains”…", text: $ruleValue)
                    .textFieldStyle(.roundedBorder)
                    .font(.subheadline)
                    .accessibilityIdentifier("inspector.ruleValue")
                Menu {
                    Section("Highlight cells") {
                        ForEach(RulePreset.allCases.filter { ![.dataBar, .colorScale2, .colorScale3, .arrows].contains($0) }) { p in
                            Button(p.title) { model.addRule(p, value: ruleValue) }
                        }
                    }
                    Section("Visualize") {
                        ForEach([RulePreset.dataBar, .colorScale2, .colorScale3, .arrows]) { p in
                            Button(p.title) { model.addRule(p) }
                        }
                    }
                } label: {
                    Label("Add Rule to \(model.selection.name)", systemImage: "plus").frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .accessibilityIdentifier("inspector.addRule")
            }

            InspectorSection("Filters and Tables") {
                HStack(spacing: 6) {
                    Button(model.hasFilterHere ? "Remove Filter" : "Filter", systemImage: "line.3.horizontal.decrease") { model.toggleFilter() }
                        .accessibilityIdentifier("inspector.filter")
                    Button(model.activeTable == nil ? "Format as Table…" : "Table Options", systemImage: "tablecells") { model.showTableDialog() }
                        .accessibilityIdentifier("inspector.formatAsTable")
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }

            InspectorSection("Charts") {
                ForEach(model.chartsOnSheet) { spec in
                    HStack {
                        Button { model.selectChart(spec.id) } label: {
                            Label {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(spec.title.isEmpty ? "\(spec.kind.title) chart" : spec.title).font(.subheadline)
                                    Text(model.chartRangeLabel(spec)).font(.caption.monospaced()).foregroundStyle(.secondary)
                                }
                            } icon: { Image(systemName: spec.kind.symbol) }
                        }
                        .buttonStyle(.plain)
                        Spacer()
                        Button(role: .destructive) { model.deleteChart(spec.id) } label: { Image(systemName: "minus.circle") }
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Delete chart of \(model.chartRangeLabel(spec))")
                    }
                    .padding(8)
                    .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 8))
                }
                Menu {
                    ForEach(ChartKind.allCases) { kind in
                        Button(kind.title, systemImage: kind.symbol) { model.insertChart(kind) }
                    }
                } label: {
                    Label("Chart the Data Around \(model.activeCell.name)", systemImage: "chart.bar").frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .accessibilityIdentifier("inspector.insertChart")
                HStack(spacing: 6) {
                    Button("Sort A→Z", systemImage: "arrow.up") { model.quickSort(ascending: true) }
                    Button("Sort Z→A", systemImage: "arrow.down") { model.quickSort(ascending: false) }
                    Button("Sort…") { model.showSortDialog() }
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
            }

            InspectorSection("View") {
                let g = model.geometry
                Text(g.frozenRows == 0 && g.frozenCols == 0 ? "Nothing frozen" :
                        "Frozen: \(g.frozenRows) row\(g.frozenRows == 1 ? "" : "s"), \(g.frozenCols) column\(g.frozenCols == 1 ? "" : "s")")
                    .font(.subheadline).foregroundStyle(.secondary)
                    .accessibilityIdentifier("inspector.freezeState")
                HStack(spacing: 6) {
                    Button("Freeze at \(model.activeCell.name)") { model.freezeAtSelection() }
                    Button("Unfreeze") { model.freeze(rows: 0, columns: 0) }
                        .disabled(g.frozenRows == 0 && g.frozenCols == 0)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                Toggle("Gridlines", isOn: Binding(get: { model.layout.grid_lines }, set: { _ in model.toggleGridLines() }))
                    .font(.subheadline)
            }

            InspectorSection("Rows and columns") {
                Grid(horizontalSpacing: 6, verticalSpacing: 6) {
                    GridRow {
                        Button("Row Above") { model.insertRows(above: true) }
                        Button("Row Below") { model.insertRows(above: false) }
                    }
                    GridRow {
                        Button("Column Left") { model.insertColumns(left: true) }
                        Button("Column Right") { model.insertColumns(left: false) }
                    }
                    GridRow {
                        Button("Hide Rows") { model.setRowsHidden(true) }
                        Button("Hide Columns") { model.setColumnsHidden(true) }
                    }
                    GridRow {
                        Button("Unhide") { model.unhideAround() }
                        Button("Reset Sizes") { model.resetSizes() }
                    }
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                Text("Drag a header edge to resize. Right-click or touch and hold a header for more.")
                    .font(.caption).foregroundStyle(.secondary)
            }

            InspectorSection("Named ranges") {
                ForEach(model.definedNames) { name in
                    HStack {
                        Button { model.goTo(name) } label: {
                            VStack(alignment: .leading, spacing: 1) {
                                Text(name.name).font(.subheadline.weight(.medium))
                                Text(name.formula).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1)
                            }
                        }
                        .buttonStyle(.plain)
                        Spacer()
                        Button(role: .destructive) { model.deleteName(name) } label: { Image(systemName: "minus.circle") }
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Delete \(name.name)")
                    }
                    .padding(8)
                    .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 8))
                }
                HStack {
                    TextField("Name for \(model.selection.name)", text: $newName)
                        .textFieldStyle(.roundedBorder)
                        .font(.subheadline)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .onSubmit(addName)
                        .accessibilityIdentifier("inspector.nameField")
                    Button("Add", action: addName)
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        .disabled(newName.trimmingCharacters(in: .whitespaces).isEmpty)
                        .accessibilityIdentifier("inspector.addName")
                }
            }
        }
    }

    private func addName() {
        model.nameSelection(newName)
        newName = ""
    }

    static func describe(_ kind: String) -> String {
        switch kind {
        case "CellIs": "Cell value"
        case "Text": "Text"
        case "ColorScale": "Color scale"
        case "IconSet": "Icon set"
        case "IconRating": "Rating"
        case "Formula": "Formula"
        default: kind.replacingOccurrences(of: "([a-z])([A-Z])", with: "$1 $2", options: .regularExpression)
        }
    }
}

// MARK: - Workbook

private struct WorkbookInspector: View {
    @Bindable var model: WorkbookModel

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            InspectorSection("Theme") {
                if let themes = model.themes {
                    Picker("Theme", selection: Binding(get: { themes.current }, set: { model.setTheme($0) })) {
                        ForEach(themes.themes, id: \.self) { Text($0).tag($0) }
                    }
                    .pickerStyle(.menu)
                    .accessibilityIdentifier("inspector.theme")
                    Text("Theme colors apply to cells formatted with theme colors, such as many imported workbooks.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            if let settings = model.settings {
                InspectorSection("Locale") {
                    Picker("Locale", selection: Binding(get: { settings.locale }, set: { model.setLocale($0) })) {
                        ForEach(settings.locales, id: \.self) { id in
                            Text(Locale.current.localizedString(forIdentifier: id).map { "\($0) (\(id))" } ?? id).tag(id)
                        }
                    }
                    .pickerStyle(.menu)
                    .accessibilityIdentifier("inspector.locale")
                    Text("Sets number and date formatting, and the decimal separator in formulas.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                InspectorSection("Time zone") {
                    Picker("Time zone", selection: Binding(get: { settings.timezone }, set: { model.setTimeZone($0) })) {
                        ForEach(settings.timezones, id: \.self) { Text($0).tag($0) }
                    }
                    .pickerStyle(.menu)
                    .accessibilityIdentifier("inspector.timezone")
                    Text("Used by NOW() and TODAY().").font(.caption).foregroundStyle(.secondary)
                }
            }
            InspectorSection("Sheets") {
                Text("\(model.visibleSheets.count) visible, \(model.hiddenSheets.count) hidden")
                    .font(.subheadline).foregroundStyle(.secondary)
                Button("Add Sheet", systemImage: "plus") { model.addSheet() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
            }
        }
    }
}

struct InspectorSection<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content

    init(_ title: String, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.caption.weight(.semibold))
            content
        }
    }
}
