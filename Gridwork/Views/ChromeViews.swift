import SwiftUI

struct TopBar: View {
    @Bindable var model: SheetModel

    var body: some View {
        HStack(spacing: 12) {
            HStack(spacing: 10) {
                Button {
                    model.onClose?()
                } label: {
                    Image(systemName: "chevron.left")
                        .font(.body.weight(.semibold))
                        .frame(width: 36, height: 36)
                }
                .accessibilityLabel("All Spreadsheets")
                .accessibilityIdentifier("editor.home")
                VStack(alignment: .leading, spacing: 0) {
                    Text(model.title).font(.headline)
                        .accessibilityIdentifier("editor.title")
                    Text("Edited just now").font(.caption2).foregroundStyle(.secondary)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Button {
                model.isPaletteOpen = true
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass")
                    Text("Search or run a command…")
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Text("⌘K")
                        .font(.caption)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
                }
                .foregroundStyle(.secondary)
                .padding(.horizontal, 12)
                .frame(height: 36)
                .frame(maxWidth: 420)
                .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(Color(.separator)))
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Search or run a command")
            .accessibilityIdentifier("editor.paletteButton")

            HStack(spacing: 8) {
                Button {
                    withAnimation(.snappy) { model.isInspectorOpen.toggle() }
                } label: {
                    Image(systemName: "sidebar.right")
                        .frame(width: 40, height: 36)
                        .background(model.isInspectorOpen ? Color.accentColor.opacity(0.15) : .clear,
                                    in: RoundedRectangle(cornerRadius: 10))
                }
                .accessibilityLabel("Toggle inspector")
                Button("Share") { model.planned("Sharing") }
                    .buttonStyle(.borderedProminent)
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
        }
        .padding(.horizontal, 16)
        .frame(height: 56)
        .background(Color(.secondarySystemBackground))
    }
}

struct FormulaBar: View {
    @Bindable var model: SheetModel
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 10) {
            Text(model.selection.name)
                .accessibilityIdentifier("editor.nameBox")
                .font(.system(.subheadline, design: .monospaced).weight(.medium))
                .padding(.horizontal, 10)
                .frame(minWidth: 64, minHeight: 30)
                .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
            Text("fx")
                .font(.system(.body, design: .serif).italic().weight(.semibold))
                .foregroundStyle(.secondary)
            TextField("Type a value or = to start a formula", text: Binding(
                get: { model.editingText },
                set: { model.draft = $0 }))
                .font(.system(.body, design: .monospaced))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focused)
                .accessibilityIdentifier("editor.formulaField")
                .onSubmit { model.commit() }
                .onKeyPress(.escape) {
                    model.cancelEdit()
                    return .handled
                }
        }
        .padding(.horizontal, 16)
        .frame(height: 50)
        .overlay(alignment: .bottom) { Divider() }
        .overlay(alignment: .topLeading) {
            if focused, let hint = FunctionDocs.hint(for: model.editingText) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(hint.signature).font(.system(.subheadline, design: .monospaced).weight(.medium))
                    Text(hint.summary).font(.subheadline).foregroundStyle(.secondary)
                }
                .padding(12)
                .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
                .shadow(color: .black.opacity(0.12), radius: 12, y: 6)
                .offset(x: 120, y: 48)
            }
        }
        .zIndex(1)
        .onChange(of: model.focusFormulaBarToken) { focused = true }
        .onChange(of: model.focusGridToken) { focused = false }
    }
}

struct StatusBar: View {
    let model: SheetModel

    var body: some View {
        let s = model.stats
        HStack {
            HStack(spacing: 4) {
                Text("Budget")
                    .font(.subheadline.weight(.semibold))
                    .padding(.horizontal, 12)
                    .frame(height: 30)
                    .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 8))
                Button("Forecast") { model.flash("Only the Budget sheet exists in this build") }
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 8)
                Button {
                    model.planned("Adding sheets")
                } label: {
                    Image(systemName: "plus").frame(width: 30, height: 30)
                }
                .foregroundStyle(.secondary)
                .accessibilityLabel("Add sheet")
            }
            Spacer()
            Text(s.count == 0 ? "No numbers selected" :
                "Sum \(ValueFormatter.string(s.sum, format: model.statsFormat))  ·  Average \(ValueFormatter.string(s.average ?? 0, format: model.statsFormat))  ·  Count \(s.count)")
                .font(.footnote.monospacedDigit())
                .foregroundStyle(.secondary)
                .accessibilityIdentifier("editor.statusSummary")
        }
        .padding(.horizontal, 12)
        .frame(height: 44)
        .background(Color(.secondarySystemBackground))
        .overlay(alignment: .top) { Divider() }
    }
}

struct SelectionToolbar: View {
    let model: SheetModel

    var body: some View {
        HStack(spacing: 2) {
            chip("Σ Sum") { model.autoSum() }
            chip("$ Currency") { model.setFormat(.currency) }
            Button { model.toggleBold() } label: {
                Image(systemName: "bold").frame(width: 40, height: 36)
            }
            .accessibilityLabel("Bold")
            chip("Chart") { model.planned("Charts") }
            Divider().frame(height: 20)
            Button { model.isPaletteOpen = true } label: {
                Image(systemName: "ellipsis").frame(width: 40, height: 36)
            }
            .accessibilityLabel("More commands")
        }
        .buttonStyle(.plain)
        .font(.subheadline.weight(.medium))
        .padding(4)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color(.separator).opacity(0.5)))
        .shadow(color: .black.opacity(0.12), radius: 12, y: 6)
    }

    private func chip(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).padding(.horizontal, 12).frame(height: 36)
        }
    }
}

struct InspectorPanel: View {
    @Bindable var model: SheetModel

    var body: some View {
        let s = model.stats
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("SELECTION").font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                    Text(model.selection.name).font(.system(.title3, design: .monospaced).weight(.semibold))
                }
                HStack(spacing: 8) {
                    stat("Sum", s.count > 0 ? ValueFormatter.string(s.sum, format: model.statsFormat) : "—")
                    stat("Average", s.average.map { ValueFormatter.string($0, format: model.statsFormat) } ?? "—")
                    stat("Count", "\(s.count)")
                }
                section("Number format") {
                    Picker("Number format", selection: Binding(
                        get: { model.format(at: model.activeCell) },
                        set: { model.setFormat($0) })) {
                        ForEach(NumberFormat.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                }
                section("Style") {
                    Toggle(isOn: Binding(get: { model.selectionIsBold }, set: { _ in model.toggleBold() })) {
                        Label("Bold", systemImage: "bold")
                    }
                    .toggleStyle(.button)
                }
                section("Rules") {
                    Toggle("Highlight negative numbers", isOn: $model.highlightNegatives)
                        .font(.subheadline)
                }
                VStack(alignment: .leading, spacing: 8) {
                    Text("Suggested").font(.caption.weight(.semibold)).foregroundStyle(.tint)
                    Text("This range looks like monthly figures. Chart it as a grouped bar?")
                        .font(.subheadline)
                    Button("Insert chart") { model.planned("Charts") }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.accentColor.opacity(0.08), in: RoundedRectangle(cornerRadius: 12))
            }
            .padding(16)
        }
        .frame(width: 290)
        .background(Color(.secondarySystemBackground).opacity(0.5))
        .overlay(alignment: .leading) { Divider() }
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

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.caption.weight(.semibold))
            content()
        }
    }
}

struct CommandPalette: View {
    @Bindable var model: SheetModel
    @State private var query = ""
    @FocusState private var focused: Bool

    private var matches: [PaletteCommand] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        return model.commands.filter { q.isEmpty || "\($0.name) \($0.group)".lowercased().contains(q) }
    }

    var body: some View {
        ZStack(alignment: .top) {
            Color.black.opacity(0.18)
                .ignoresSafeArea()
                .onTapGesture { close() }
            VStack(spacing: 0) {
                HStack(spacing: 10) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField("Try “currency”, “sum”, “pivot”…", text: $query)
                        .font(.title3)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .focused($focused)
                        .onSubmit { if let first = matches.first { run(first) } }
                        .onKeyPress(.escape) {
                            close()
                            return .handled
                        }
                    Button("Esc") { close() }
                        .font(.caption.weight(.medium))
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                }
                .padding(.horizontal, 16)
                .frame(height: 56)
                Divider()
                ScrollView {
                    VStack(spacing: 2) {
                        ForEach(Array(matches.enumerated()), id: \.element.id) { i, c in
                            Button { run(c) } label: {
                                HStack(spacing: 12) {
                                    Text(c.name).frame(maxWidth: .infinity, alignment: .leading)
                                    Text(c.group).font(.caption).foregroundStyle(.secondary)
                                    Text(c.shortcut)
                                        .font(.system(.caption, design: .monospaced))
                                        .foregroundStyle(.secondary)
                                        .frame(minWidth: 44, alignment: .trailing)
                                }
                                .padding(.horizontal, 12)
                                .frame(minHeight: 44)
                                .contentShape(Rectangle())
                                .background(i == 0 ? Color.accentColor.opacity(0.10) : .clear,
                                            in: RoundedRectangle(cornerRadius: 10))
                            }
                            .buttonStyle(.plain)
                        }
                        if matches.isEmpty {
                            Text("No matching command.")
                                .foregroundStyle(.secondary)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(16)
                        }
                    }
                    .padding(6)
                }
                .frame(maxHeight: 400)
            }
            .frame(width: 560)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 16))
            .shadow(color: .black.opacity(0.22), radius: 30, y: 16)
            .padding(.top, 90)
        }
        .onAppear { focused = true }
    }

    private func run(_ c: PaletteCommand) {
        close()
        c.action()
    }

    private func close() {
        model.isPaletteOpen = false
        model.cancelEdit()
    }
}
