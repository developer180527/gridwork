import SwiftUI
import Charts

// MARK: - Chart card (hosted over the grid)

/// One chart as it floats over the sheet. Touches are handled by the grid, which moves,
/// resizes and selects charts; this view only draws.
struct ChartCard: View {
    let model: WorkbookModel
    let id: Int

    var body: some View {
        if let spec = model.chartsOnSheet.first(where: { $0.id == id }) {
            let selected = model.selectedChartID == id
            VStack(alignment: .leading, spacing: 8) {
                if !spec.title.isEmpty {
                    Text(spec.title)
                        .font(.subheadline.weight(.semibold))
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .center)
                }
                ChartBody(spec: spec, data: model.chartData(spec))
            }
            .padding(14)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 10))
            .overlay {
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(selected ? Color.accentColor : Color(.separator), lineWidth: selected ? 2 : 0.5)
            }
            .overlay(alignment: .bottomTrailing) {
                if selected {
                    // The resize handle; the grid listens for drags that start here.
                    Image(systemName: "arrow.up.left.and.arrow.down.right")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(.white)
                        .frame(width: 22, height: 22)
                        .background(Color.accentColor, in: Circle())
                        .offset(x: 6, y: 6)
                }
            }
            .shadow(color: .black.opacity(selected ? 0.16 : 0.08), radius: selected ? 10 : 4, y: 2)
            .padding(8) // room for the handle and shadow; the grid insets the frame to match
        }
    }
}

/// The plot itself, shared by the card and the inspector preview.
struct ChartBody: View {
    let spec: ChartSpec
    let data: ChartData

    private struct Point: Identifiable {
        let id: Int
        let series: String
        let category: String
        let x: Double
        let value: Double
        /// Where a stacked line point sits: the running total.
        let top: Double
        /// A horizontal bar, drawn by hand: where it starts and ends along the values,
        /// and the band it fills, counted up from the bottom of the plot.
        let start: Double
        let end: Double
        let low: Double
        let high: Double
    }

    /// Series names, made unique (the chart's color scale is keyed by name).
    private var seriesNames: [String] { unique(data.series.map(\.name)) }
    private var categories: [String] { unique(data.categories) }

    private func unique(_ names: [String]) -> [String] {
        var seen: [String: Int] = [:]
        return names.map { name in
            let n = seen[name, default: 0]
            seen[name] = n + 1
            return n == 0 ? name : name + String(repeating: "\u{200B}", count: n)
        }
    }

    private var points: [Point] {
        let names = seriesNames, cats = categories
        var out: [Point] = []
        var running = [Double](repeating: 0, count: cats.count)
        var totals = [Double](repeating: 0, count: cats.count)
        for s in data.series {
            for (i, v) in s.values.enumerated() where i < totals.count { totals[i] += abs(v ?? 0) }
        }
        let count = Double(max(data.series.count, 1)), side = spec.grouping == .standard
        for (s, series) in data.series.enumerated() {
            for (i, v) in series.values.enumerated() {
                guard let v, i < cats.count else { continue }
                let before = running[i]
                if spec.kind != .scatter { running[i] += v }
                let scale = spec.grouping == .percent ? (totals[i] == 0 ? 0 : 1 / totals[i]) : 1
                let top = running[i] * scale
                let x = series.xs.indices.contains(i) ? (series.xs[i] ?? Double(i + 1)) : Double(i + 1)
                // The first category at the top; side by side, the first series highest in its band.
                let row = Double(cats.count - 1 - i)
                let width = side ? 0.8 / count : 0.7
                let low = side ? row + 0.1 + (count - 1 - Double(s)) * width : row + 0.15
                out.append(Point(id: s * 100_000 + i, series: names[s], category: cats[i], x: x, value: v, top: top,
                                 start: side ? 0 : before * scale, end: side ? v : top,
                                 low: low, high: low + (side ? width * 0.88 : width)))
            }
        }
        return out
    }

    private var format: String { data.series.first?.num_fmt ?? "general" }
    private var seriesColors: [Color] { data.series.indices.map { ChartPalette.color($0, custom: data.series[$0].color) } }
    private var stacking: MarkStackingMethod {
        switch spec.grouping {
        case .standard: .unstacked
        case .stacked: .standard
        case .percent: .normalized
        }
    }

    var body: some View {
        let points = points
        if points.isEmpty {
            ContentUnavailableView("No numbers to chart", systemImage: spec.kind.symbol,
                                   description: Text("The chart’s cells have no numeric values."))
                .font(.caption)
        } else {
            let base = chart(points)
                .chartLegend(spec.legend == .none ? .hidden : .visible)
                .chartLegend(position: legendPosition, spacing: 8)
            if spec.kind.hasAxes {
                // A bar chart's categories run up the side.
                let (bottom, side) = spec.kind == .bar ? (spec.y_title, spec.x_title) : (spec.x_title, spec.y_title)
                axisTitles(base.chartForegroundStyleScale(domain: seriesNames, range: seriesColors), bottom: bottom, side: side)
            } else {
                base.chartForegroundStyleScale(domain: categories, range: categories.indices.map { ChartPalette.color($0) })
            }
        }
    }

    /// Axis titles, only where there are any: an empty title still takes room.
    @ViewBuilder
    private func axisTitles<V: View>(_ v: V, bottom: String, side: String) -> some View {
        switch (bottom.isEmpty, side.isEmpty) {
        case (true, true): v
        case (false, true): v.chartXAxisLabel(bottom, alignment: .center)
        case (true, false): v.chartYAxisLabel(side, position: .leading, alignment: .center)
        case (false, false): v.chartXAxisLabel(bottom, alignment: .center).chartYAxisLabel(side, position: .leading, alignment: .center)
        }
    }

    private func categoryName(_ value: AxisValue, _ cats: [String]) -> String {
        guard let d = value.as(Double.self) else { return "" }
        let i = cats.count - 1 - Int(d)
        return cats.indices.contains(i) ? cats[i] : ""
    }

    private var legendPosition: AnnotationPosition {
        switch spec.legend {
        case .top: .top
        case .left: .leading
        case .right: .trailing
        default: .bottom
        }
    }

    private func label(_ v: Double) -> String {
        ValueFormatter.string(v, formatCode: format)
    }

    @ChartContentBuilder
    private func valueLabel<C: ChartContent>(_ mark: C, _ p: Point, position: AnnotationPosition) -> some ChartContent {
        if spec.labels {
            mark.annotation(position: position, spacing: 2) {
                Text(label(p.value)).font(.system(size: 9)).foregroundStyle(.secondary)
            }
        } else {
            mark
        }
    }

    @ViewBuilder
    private func chart(_ points: [Point]) -> some View {
        let labelPosition: AnnotationPosition = spec.grouping == .standard ? (spec.kind == .bar ? .trailing : .top) : .overlay
        switch spec.kind {
        case .column:
            Chart(points) { p in
                let mark = BarMark(x: .value("Category", p.category), y: .value("Value", p.value), stacking: stacking)
                    .foregroundStyle(by: .value("Series", p.series))
                    .cornerRadius(2)
                if spec.grouping == .standard {
                    valueLabel(mark.position(by: .value("Series", p.series)), p, position: labelPosition)
                } else {
                    valueLabel(mark, p, position: labelPosition)
                }
            }
            .chartYAxis { valueAxis() }
        case .bar:
            // Drawn on a numeric scale: Swift Charts puts the labels of a categorical
            // vertical axis on the band edges, a row away from their bars.
            let cats = categories
            Chart(points) { p in
                let mark = RectangleMark(xStart: .value("Value", p.start), xEnd: .value("Value", p.end),
                                         yStart: .value("Row", p.low), yEnd: .value("Row", p.high))
                    .foregroundStyle(by: .value("Series", p.series))
                    .cornerRadius(2)
                valueLabel(mark, p, position: labelPosition)
            }
            .chartYScale(domain: 0.0...Double(max(cats.count, 1)))
            .chartYAxis {
                AxisMarks(position: .leading, values: cats.indices.map { Double($0) + 0.5 }) { value in
                    AxisValueLabel { Text(categoryName(value, cats)) }
                }
            }
            .chartXAxis { valueAxis() }
        case .line:
            Chart(points) { p in
                let y = spec.grouping == .standard ? p.value : p.top
                LineMark(x: .value("Category", p.category), y: .value("Value", y))
                    .foregroundStyle(by: .value("Series", p.series))
                    .interpolationMethod(spec.smooth ? .catmullRom : .linear)
                let dot = PointMark(x: .value("Category", p.category), y: .value("Value", y))
                    .foregroundStyle(by: .value("Series", p.series))
                    .symbolSize(18)
                valueLabel(dot, p, position: .top)
            }
            .chartYAxis { valueAxis() }
        case .area:
            Chart(points) { p in
                let mark = AreaMark(x: .value("Category", p.category), y: .value("Value", p.value), stacking: stacking)
                    .foregroundStyle(by: .value("Series", p.series))
                    .opacity(spec.grouping == .standard ? 0.6 : 0.9)
                valueLabel(mark, p, position: .top)
            }
            .chartYAxis { valueAxis() }
        case .pie, .doughnut:
            // The first series, one slice per category.
            let first = seriesNames.first
            Chart(points.filter { $0.series == first && $0.value > 0 }) { p in
                let mark = SectorMark(angle: .value("Value", p.value), innerRadius: .ratio(spec.kind == .doughnut ? 0.55 : 0), angularInset: 1)
                    .foregroundStyle(by: .value("Category", p.category))
                    .cornerRadius(2)
                valueLabel(mark, p, position: .overlay)
            }
        case .scatter:
            Chart(points) { p in
                let mark = PointMark(x: .value("X", p.x), y: .value("Y", p.value))
                    .foregroundStyle(by: .value("Series", p.series))
                    .symbolSize(36)
                valueLabel(mark, p, position: .top)
            }
            .chartYAxis { valueAxis() }
            .chartXAxis { AxisMarks { if spec.gridlines { AxisGridLine() }; AxisTick(); AxisValueLabel() } }
        }
    }

    private func valueAxis() -> some AxisContent {
        AxisMarks { value in
            if spec.gridlines { AxisGridLine() }
            AxisValueLabel {
                if let d = value.as(Double.self) {
                    if spec.grouping == .percent && spec.kind.stacks {
                        Text(d, format: .percent.precision(.fractionLength(0)))
                    } else {
                        Text(ValueFormatter.string(d, formatCode: format))
                    }
                }
            }
        }
    }
}

// MARK: - Chart inspector

struct ChartInspector: View {
    @Bindable var model: WorkbookModel
    let spec: ChartSpec
    @State private var rangeText = ""

    private var sheetName: String { model.sheets[safe: model.sheet]?.name ?? "" }

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            section("Type") {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 4), spacing: 6) {
                    ForEach(ChartKind.allCases) { kind in
                        Button { change(["kind": kind.rawValue]) } label: {
                            VStack(spacing: 4) {
                                Image(systemName: kind.symbol).font(.title3)
                                Text(kind.title).font(.caption2).lineLimit(1).minimumScaleFactor(0.8)
                            }
                            .frame(maxWidth: .infinity, minHeight: 52)
                            .background(spec.kind == kind ? Color.accentColor.opacity(0.18) : Color(.systemBackground),
                                        in: RoundedRectangle(cornerRadius: 8))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("\(kind.title) chart")
                        .accessibilityAddTraits(spec.kind == kind ? .isSelected : [])
                        .accessibilityIdentifier("chart.kind.\(kind.rawValue)")
                    }
                }
                if spec.kind.stacks {
                    Picker("Series", selection: Binding(get: { spec.grouping }, set: { change(["grouping": $0.rawValue]) })) {
                        ForEach(ChartGrouping.allCases) { Text($0.title(for: spec.kind)).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .accessibilityIdentifier("chart.grouping")
                }
            }

            section("Titles") {
                CommitField(prompt: "Chart title", text: spec.title, id: "chart.title") { change(["title": $0]) }
                if spec.kind.hasAxes {
                    CommitField(prompt: spec.kind == .bar ? "Vertical axis title" : "Horizontal axis title", text: spec.x_title, id: "chart.xTitle") {
                        change(["x_title": $0])
                    }
                    CommitField(prompt: spec.kind == .bar ? "Horizontal axis title" : "Vertical axis title", text: spec.y_title, id: "chart.yTitle") {
                        change(["y_title": $0])
                    }
                }
            }

            section("Show") {
                Picker("Legend", selection: Binding(get: { spec.legend }, set: { change(["legend": $0.rawValue]) })) {
                    ForEach(ChartLegend.allCases) { Text($0.title).tag($0) }
                }
                .accessibilityIdentifier("chart.legend")
                Toggle("Values on Points", isOn: Binding(get: { spec.labels }, set: { change(["labels": $0]) }))
                    .accessibilityIdentifier("chart.labels")
                if spec.kind.hasAxes {
                    Toggle("Gridlines", isOn: Binding(get: { spec.gridlines }, set: { change(["gridlines": $0]) }))
                }
                if spec.kind == .line {
                    Toggle("Smooth Lines", isOn: Binding(get: { spec.smooth }, set: { change(["smooth": $0]) }))
                }
            }
            .font(.subheadline)

            section("Data") {
                HStack {
                    TextField("A1:D8", text: $rangeText)
                        .textFieldStyle(.roundedBorder)
                        .font(.body.monospaced())
                        .textInputAutocapitalization(.characters)
                        .autocorrectionDisabled()
                        .onSubmit(applyRange)
                        .accessibilityIdentifier("chart.range")
                    Button("Apply", action: applyRange)
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        .disabled(rangeText.isEmpty || rangeText == spec.rangeText(onSheet: sheetName))
                }
                Button("Use Selection (\(model.selection.name))") {
                    rangeText = model.selection.name
                    applyRange()
                }
                .font(.subheadline)
                .disabled(model.selection.isSingleCell)
                if !spec.range.isEmpty {
                    Picker("Series", selection: Binding(get: { spec.by_columns }, set: { change(["by_columns": $0]) })) {
                        Text("Series in Columns").tag(true)
                        Text("Series in Rows").tag(false)
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                }
                let data = model.chartData(spec)
                Text("\(data.series.count) series · \(data.categories.count) categories")
                    .font(.caption).foregroundStyle(.secondary)
                    .accessibilityIdentifier("chart.summary")
            }

            if spec.kind.hasAxes {
                section("Colors") {
                    let data = model.chartData(spec)
                    ForEach(Array(data.series.enumerated()), id: \.offset) { i, s in
                        HStack {
                            Text(s.name).font(.subheadline).lineLimit(1)
                            Spacer()
                            colorMenu(i, current: s.color)
                        }
                    }
                }
            }

            HStack {
                Button("Duplicate", systemImage: "plus.square.on.square") { model.duplicateChart(spec.id) }
                    .accessibilityIdentifier("chart.duplicate")
                Spacer()
                Button("Delete Chart", systemImage: "trash", role: .destructive) { model.deleteChart(spec.id) }
                    .accessibilityIdentifier("chart.delete")
            }
            .font(.subheadline)
        }
        .onAppear(perform: load)
        .onChange(of: spec.id) { load() }
        .onChange(of: spec.range) { load() }
    }

    private func colorMenu(_ i: Int, current: String?) -> some View {
        Menu {
            Button("Automatic") { setColor(i, nil) }
            ForEach(ChartPalette.hex, id: \.self) { hex in
                Button { setColor(i, hex) } label: {
                    Label { Text(hex) } icon: {
                        Image(systemName: "circle.fill").foregroundStyle(Color(uiColor: UIColor(hex: hex) ?? .gray), .primary)
                    }
                }
            }
        } label: {
            Circle()
                .fill(ChartPalette.color(i, custom: current))
                .frame(width: 18, height: 18)
                .overlay(Circle().stroke(Color(.separator), lineWidth: 0.5))
        }
        .accessibilityLabel("Series \(i + 1) color")
    }

    private func setColor(_ i: Int, _ hex: String?) {
        var colors: [Any] = spec.series.map { $0.color.map { $0 as Any } ?? NSNull() }
        guard colors.indices.contains(i) else { return }
        colors[i] = hex.map { $0 as Any } ?? NSNull()
        change(["colors": colors])
    }

    private func change(_ changes: [String: Any]) {
        model.updateChart(spec.id, changes)
    }

    private func load() {
        rangeText = spec.rangeText(onSheet: sheetName)
    }

    private func applyRange() {
        let text = rangeText.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else { return }
        if model.updateChart(spec.id, ["range": text]) { load() }
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.caption.weight(.semibold))
            content()
        }
    }
}

/// A text field that changes the chart once, when editing ends, not on every key.
private struct CommitField: View {
    let prompt: String
    let text: String
    let id: String
    let commit: (String) -> Void
    @State private var draft = ""
    @FocusState private var focused: Bool

    var body: some View {
        TextField(prompt, text: $draft)
            .textFieldStyle(.roundedBorder)
            .focused($focused)
            .onSubmit(save)
            .onChange(of: focused) { _, now in if !now { save() } }
            .onAppear { draft = text }
            .onChange(of: text) { _, t in if !focused { draft = t } }
            .accessibilityIdentifier(id)
    }

    private func save() {
        if draft != text { commit(draft) }
    }
}

// MARK: - Sort dialog

struct SortSheet: View {
    @Bindable var model: WorkbookModel
    @State var request: SortRequest
    @Environment(\.dismiss) private var dismiss

    private var columns: [Int] { Array(request.range.minCol...request.range.maxCol) }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Range", value: request.range.name)
                    Toggle("First row is a header", isOn: $request.header)
                        .accessibilityIdentifier("sort.header")
                }
                Section("Sort by") {
                    ForEach($request.levels) { $level in
                        HStack {
                            Picker("Column", selection: $level.column) {
                                ForEach(columns, id: \.self) { c in
                                    Text(model.sortColumnTitle(c, in: request)).tag(c)
                                }
                            }
                            .labelsHidden()
                            Spacer()
                            Picker("Order", selection: $level.ascending) {
                                Text("Ascending").tag(true)
                                Text("Descending").tag(false)
                            }
                            .pickerStyle(.segmented)
                            .labelsHidden()
                            .frame(width: 220)
                            .accessibilityIdentifier("sort.order")
                        }
                    }
                    .onDelete { request.levels.remove(atOffsets: $0) }
                    if request.levels.count < 3 {
                        Button("Add Level", systemImage: "plus") {
                            let used = Set(request.levels.map(\.column))
                            request.levels.append(.init(column: columns.first { !used.contains($0) } ?? request.range.minCol))
                        }
                    }
                }
                Section {
                    Text("Blank cells sort last. Formulas move with their rows.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Sort")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Sort") {
                        dismiss()
                        model.sort(request)
                    }
                    .disabled(request.levels.isEmpty)
                    .accessibilityIdentifier("sort.confirm")
                }
            }
        }
        .frame(minWidth: 460, minHeight: 380)
    }
}
