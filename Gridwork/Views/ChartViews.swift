import SwiftUI
import Charts

// MARK: - Chart card (hosted over the grid)

/// One chart as it floats over the sheet. Touches are handled by the grid, which moves,
/// resizes and selects charts; this view only draws.
struct ChartCard: View {
    let model: WorkbookModel
    let id: UUID

    var body: some View {
        if let spec = model.charts.first(where: { $0.id == id }) {
            let selected = model.selectedChartID == id
            VStack(alignment: .leading, spacing: 8) {
                if !spec.title.isEmpty {
                    Text(spec.title)
                        .font(.subheadline.weight(.semibold))
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: spec.kind == .pie ? .center : .leading)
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
        let index: Int
        let value: Double
    }

    private var points: [Point] {
        var out: [Point] = []
        for (s, series) in data.series.enumerated() {
            for (i, v) in series.values.enumerated() {
                guard let v, i < data.categories.count else { continue }
                out.append(Point(id: s * 100_000 + i, series: series.name, category: data.categories[i], index: i, value: v))
            }
        }
        return out
    }

    private var format: String { data.series.first?.num_fmt ?? "general" }
    private var legend: Visibility {
        guard spec.showLegend else { return .hidden }
        return spec.kind == .pie || data.series.count > 1 ? .visible : .hidden
    }

    var body: some View {
        let points = points
        if points.isEmpty {
            ContentUnavailableView("No numbers to chart", systemImage: spec.kind.symbol,
                                   description: Text("\(spec.range) has no numeric values."))
                .font(.caption)
        } else {
            chart(points)
                .chartLegend(legend)
                .chartLegend(position: spec.kind == .pie ? .trailing : .bottom, spacing: 8)
        }
    }

    @ViewBuilder
    private func chart(_ points: [Point]) -> some View {
        switch spec.kind {
        case .column:
            Chart(points) { p in
                BarMark(x: .value("Category", p.category), y: .value("Value", p.value))
                    .foregroundStyle(by: .value("Series", p.series))
                    .position(by: .value("Series", p.series))
                    .cornerRadius(2)
            }
            .chartYAxis { valueAxis() }
        case .bar:
            Chart(points) { p in
                BarMark(x: .value("Value", p.value), y: .value("Category", p.category))
                    .foregroundStyle(by: .value("Series", p.series))
                    .position(by: .value("Series", p.series))
                    .cornerRadius(2)
            }
            .chartXAxis { valueAxis() }
        case .line:
            Chart(points) { p in
                LineMark(x: .value("Category", p.category), y: .value("Value", p.value))
                    .foregroundStyle(by: .value("Series", p.series))
                    .interpolationMethod(.linear)
                PointMark(x: .value("Category", p.category), y: .value("Value", p.value))
                    .foregroundStyle(by: .value("Series", p.series))
                    .symbolSize(18)
            }
            .chartYAxis { valueAxis() }
        case .area:
            Chart(points) { p in
                AreaMark(x: .value("Category", p.category), y: .value("Value", p.value))
                    .foregroundStyle(by: .value("Series", p.series))
                    .opacity(0.85)
            }
            .chartYAxis { valueAxis() }
        case .pie:
            // The first series, one slice per category.
            let first = data.series.first?.name
            Chart(points.filter { $0.series == first && $0.value > 0 }) { p in
                SectorMark(angle: .value("Value", p.value), innerRadius: .ratio(0.45), angularInset: 1.5)
                    .foregroundStyle(by: .value("Category", p.category))
                    .cornerRadius(3)
            }
        case .scatter:
            Chart(points) { p in
                PointMark(x: .value("X", Double(p.category.replacingOccurrences(of: ",", with: "")) ?? Double(p.index + 1)),
                          y: .value("Y", p.value))
                    .foregroundStyle(by: .value("Series", p.series))
            }
            .chartYAxis { valueAxis() }
        }
    }

    private func valueAxis() -> some AxisContent {
        AxisMarks { value in
            AxisGridLine()
            AxisValueLabel {
                if let d = value.as(Double.self) { Text(ValueFormatter.string(d, formatCode: format)) }
            }
        }
    }
}

// MARK: - Chart inspector

struct ChartInspector: View {
    @Bindable var model: WorkbookModel
    let spec: ChartSpec
    @State private var rangeText = ""
    @State private var titleText = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            section("Type") {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 3), spacing: 6) {
                    ForEach(ChartKind.allCases) { kind in
                        Button { model.updateChart(spec.id) { $0.kind = kind } } label: {
                            VStack(spacing: 4) {
                                Image(systemName: kind.symbol).font(.title3)
                                Text(kind.title).font(.caption2)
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
            }
            section("Title") {
                TextField("Chart title", text: $titleText)
                    .textFieldStyle(.roundedBorder)
                    .onSubmit { model.updateChart(spec.id) { $0.title = titleText } }
                    .onChange(of: titleText) { _, t in model.updateChart(spec.id) { $0.title = t } }
                    .accessibilityIdentifier("chart.title")
            }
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
                        .disabled(rangeText.uppercased() == spec.range)
                }
                Button("Use Selection (\(model.selection.name))") {
                    model.updateChart(spec.id) { $0.range = model.selection.name }
                    rangeText = model.selection.name
                }
                .font(.subheadline)
                .disabled(model.selection.isSingleCell)
                Picker("Series", selection: Binding(get: { spec.seriesInColumns },
                                                    set: { v in model.updateChart(spec.id) { $0.seriesInColumns = v } })) {
                    Text("Series in Columns").tag(true)
                    Text("Series in Rows").tag(false)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                Toggle("Legend", isOn: Binding(get: { spec.showLegend },
                                               set: { v in model.updateChart(spec.id) { $0.showLegend = v } }))
                    .font(.subheadline)
                let data = model.chartData(spec)
                Text("\(data.series.count) series · \(data.categories.count) categories")
                    .font(.caption).foregroundStyle(.secondary)
                    .accessibilityIdentifier("chart.summary")
            }
            Button("Delete Chart", systemImage: "trash", role: .destructive) { model.deleteChart(spec.id) }
                .accessibilityIdentifier("chart.delete")
        }
        .onAppear(perform: load)
        .onChange(of: spec.id) { load() }
    }

    private func load() {
        rangeText = spec.range
        titleText = spec.title
    }

    private func applyRange() {
        let text = rangeText.trimmingCharacters(in: .whitespaces).uppercased()
        guard let r = CellRange(a1: text) else { return model.flash("“\(rangeText)” is not a range like A1:D8") }
        model.updateChart(spec.id) { $0.range = r.name }
        rangeText = r.name
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.caption.weight(.semibold))
            content()
        }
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
