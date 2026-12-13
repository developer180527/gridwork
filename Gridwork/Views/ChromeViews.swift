import SwiftUI

struct TopBar: View {
    @Bindable var model: WorkbookModel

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
                    Text(model.fileStatus).font(.caption2).foregroundStyle(.secondary)
                        .accessibilityIdentifier("editor.fileStatus")
                }
                HStack(spacing: 2) {
                    Button { model.undo() } label: {
                        Image(systemName: "arrow.uturn.backward").frame(width: 36, height: 36)
                    }
                    .disabled(!model.canUndo)
                    .accessibilityLabel("Undo")
                    .accessibilityIdentifier("editor.undo")
                    Button { model.redo() } label: {
                        Image(systemName: "arrow.uturn.forward").frame(width: 36, height: 36)
                    }
                    .disabled(!model.canRedo)
                    .accessibilityLabel("Redo")
                    .accessibilityIdentifier("editor.redo")
                }
                .padding(.leading, 6)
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
                    model.onSave?()
                } label: {
                    Image(systemName: "square.and.arrow.down")
                        .frame(width: 40, height: 36)
                }
                .accessibilityLabel("Save")
                .accessibilityIdentifier("editor.save")
                .help("Save (⌘S)")
                Button {
                    withAnimation(.snappy) { model.isInspectorOpen.toggle() }
                } label: {
                    Image(systemName: "sidebar.right")
                        .frame(width: 40, height: 36)
                        .background(model.isInspectorOpen ? Color.accentColor.opacity(0.15) : .clear,
                                    in: RoundedRectangle(cornerRadius: 10))
                }
                .accessibilityLabel("Toggle inspector")
                .accessibilityIdentifier("editor.inspectorToggle")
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
    @Bindable var model: WorkbookModel
    @FocusState private var focused: Bool

    var body: some View {
        let completion = focused ? model.completion(for: model.editingText) : nil
        HStack(spacing: 10) {
            HStack(spacing: 2) {
                Text(model.selection.name)
                    .accessibilityIdentifier("editor.nameBox")
                    .font(.system(.subheadline, design: .monospaced).weight(.medium))
                    .lineLimit(1)
                namesMenu
            }
            .padding(.leading, 10)
            .padding(.trailing, 2)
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
                .onKeyPress(.tab) {
                    guard let c = completion, let first = c.functions.first else { return .ignored }
                    model.acceptCompletion(first, replaceFrom: c.replaceFrom)
                    return .handled
                }
                .onKeyPress(.return, phases: .down) { press in
                    // ⌘Return enters the formula as an array formula over the selection.
                    guard press.modifiers.contains(.command) else { return .ignored }
                    model.commitArrayFormula()
                    return .handled
                }
        }
        .padding(.horizontal, 16)
        .frame(height: 50)
        .overlay(alignment: .bottom) { Divider() }
        .overlay(alignment: .topLeading) {
            if let completion { completionPopup(completion) }
        }
        .zIndex(1)
        .onChange(of: model.focusFormulaBarToken) { focused = true }
        .onChange(of: model.focusGridToken) { focused = false }
    }

    private var namesMenu: some View {
        Menu {
            let names = model.definedNames
            if names.isEmpty {
                Text("No named ranges yet")
            } else {
                Section("Go to") {
                    ForEach(names) { n in
                        Button("\(n.name)  \(n.formula)") { model.goTo(n) }
                    }
                }
            }
            Button("Name This Selection…") {
                model.isInspectorOpen = true
                model.inspectorTab = .sheet
            }
        } label: {
            Image(systemName: "chevron.down")
                .font(.caption2.weight(.bold))
                .foregroundStyle(.secondary)
                .frame(width: 22, height: 26)
                .contentShape(Rectangle())
        }
        .menuIndicator(.hidden)
        .accessibilityLabel("Named ranges")
        .accessibilityIdentifier("editor.namesMenu")
    }

    @ViewBuilder
    private func completionPopup(_ c: WorkbookModel.Completion) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if !c.functions.isEmpty {
                ForEach(Array(c.functions.enumerated()), id: \.element) { i, name in
                    Button {
                        model.acceptCompletion(name, replaceFrom: c.replaceFrom)
                    } label: {
                        HStack {
                            Text(name).font(.system(.subheadline, design: .monospaced).weight(.medium))
                            Spacer()
                            if let doc = FunctionDocs.doc(named: name) {
                                Text(doc.summary).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                            }
                            if i == 0 {
                                Text("Tab").font(.caption2).foregroundStyle(.secondary)
                                    .padding(.horizontal, 5).padding(.vertical, 1)
                                    .background(.quaternary, in: RoundedRectangle(cornerRadius: 4))
                            }
                        }
                        .padding(.horizontal, 12)
                        .frame(height: 32)
                        .contentShape(Rectangle())
                        .background(i == 0 ? Color.accentColor.opacity(0.10) : .clear)
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("completion.\(name)")
                }
            } else if let arg = c.argument {
                VStack(alignment: .leading, spacing: 4) {
                    if let doc = FunctionDocs.doc(named: arg.function) {
                        Text(doc.signature).font(.system(.subheadline, design: .monospaced).weight(.medium))
                        Text(doc.summary).font(.subheadline).foregroundStyle(.secondary)
                    } else {
                        Text("\(arg.function)(…)").font(.system(.subheadline, design: .monospaced).weight(.medium))
                    }
                    Text("Argument \(arg.index + 1)").font(.caption).foregroundStyle(.tint)
                }
                .padding(12)
                .accessibilityIdentifier("editor.functionHint")
            }
        }
        .frame(width: c.functions.isEmpty ? nil : 380, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .shadow(color: .black.opacity(0.12), radius: 12, y: 6)
        .offset(x: 120, y: 48)
    }
}

struct StatusBar: View {
    @Bindable var model: WorkbookModel

    var body: some View {
        let s = model.stats
        let format = model.activeStyle.num_fmt
        HStack(spacing: 8) {
            SheetTabs(model: model)
            Spacer(minLength: 8)
            if let shown = model.filterStatus {
                Label(shown, systemImage: "line.3.horizontal.decrease")
                    .font(.footnote.monospacedDigit())
                    .foregroundStyle(Color.accentColor)
                    .lineLimit(1)
                    .accessibilityIdentifier("editor.filterStatus")
            }
            Text(s.count == 0 ? "No numbers selected" :
                "Sum \(ValueFormatter.string(s.sum, formatCode: format))  ·  Average \(ValueFormatter.string(s.average ?? 0, formatCode: format))  ·  Count \(s.count)")
                .font(.footnote.monospacedDigit())
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .accessibilityIdentifier("editor.statusSummary")
        }
        .padding(.horizontal, 12)
        .frame(height: 44)
        .background(Color(.secondarySystemBackground))
        .overlay(alignment: .top) { Divider() }
    }
}

/// One tab per visible sheet, with a menu for renaming, reordering, colouring and hiding.
struct SheetTabs: View {
    @Bindable var model: WorkbookModel
    @State private var newName = ""
    @FocusState private var renameFocused: Bool

    private static let colors: [(String, String)] = [
        ("Red", "#E5484D"), ("Orange", "#F76B15"), ("Yellow", "#FFC53D"), ("Green", "#30A46C"),
        ("Teal", "#12A594"), ("Blue", "#0090FF"), ("Purple", "#8E4EC6"), ("Pink", "#D6409F"),
    ]

    var body: some View {
        HStack(spacing: 4) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    ForEach(model.visibleSheets, id: \.info.id) { item in
                        tab(item.index, item.info)
                    }
                }
            }
            .frame(maxWidth: 560)
            .fixedSize(horizontal: true, vertical: false)
            Button { model.addSheet() } label: {
                Image(systemName: "plus").frame(width: 30, height: 30)
            }
            .foregroundStyle(.secondary)
            .accessibilityLabel("Add sheet")
            .accessibilityIdentifier("sheet.add")
            if !model.hiddenSheets.isEmpty {
                Menu {
                    ForEach(model.hiddenSheets, id: \.info.id) { item in
                        Button("Show “\(item.info.name)”") { model.setSheetHidden(item.index, false) }
                    }
                } label: {
                    Image(systemName: "eye.slash").frame(width: 30, height: 30)
                }
                .foregroundStyle(.secondary)
                .accessibilityLabel("Hidden sheets")
                .accessibilityIdentifier("sheet.hiddenMenu")
            }
        }
    }

    @ViewBuilder
    private func tab(_ index: Int, _ info: SheetInfo) -> some View {
        let selected = index == model.sheet
        Group {
            if model.renamingSheet == index {
                TextField("Sheet name", text: $newName)
                    .textFieldStyle(.plain)
                    .font(.subheadline.weight(.semibold))
                    .frame(width: max(80, CGFloat(newName.count) * 9))
                    .focused($renameFocused)
                    .onSubmit { finishRename(index) }
                    .onKeyPress(.escape) {
                        model.renamingSheet = nil
                        return .handled
                    }
                    .onAppear {
                        newName = info.name
                        renameFocused = true
                    }
                    .onChange(of: renameFocused) { _, focused in
                        if !focused { finishRename(index) }
                    }
                    .accessibilityIdentifier("sheet.renameField")
            } else {
                Text(info.name)
                    .font(.subheadline.weight(selected ? .semibold : .regular))
                    .foregroundStyle(selected ? .primary : .secondary)
            }
        }
        .padding(.horizontal, 12)
        .frame(height: 30)
        .background(selected ? Color(.systemBackground) : .clear, in: RoundedRectangle(cornerRadius: 8))
        .overlay(alignment: .bottom) {
            if let color = Color(hex: info.color) {
                Capsule().fill(color).frame(height: 3).padding(.horizontal, 8).padding(.bottom, 1)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture(count: 2) { model.renamingSheet = index }
        .onTapGesture { model.selectSheet(index) }
        .contextMenu {
            Button("Rename", systemImage: "pencil") { model.renamingSheet = index }
            Button("Duplicate", systemImage: "plus.square.on.square") { model.duplicateSheet(index) }
            Button("Move Left", systemImage: "arrow.left") { model.moveSheet(index, by: -1) }
                .disabled(index == 0)
            Button("Move Right", systemImage: "arrow.right") { model.moveSheet(index, by: 1) }
                .disabled(index == model.sheets.count - 1)
            Menu("Tab Color", systemImage: "paintpalette") {
                ForEach(Self.colors, id: \.0) { name, hex in
                    Button(name) { model.setSheetColor(index, hex) }
                }
                Button("None") { model.setSheetColor(index, "") }
            }
            Button("Hide", systemImage: "eye.slash") { model.setSheetHidden(index, true) }
            Button("Delete", systemImage: "trash", role: .destructive) { model.deleteSheet(index) }
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("sheet.tab.\(info.name)")
    }

    private func finishRename(_ index: Int) {
        guard model.renamingSheet == index else { return }
        model.renamingSheet = nil
        model.renameSheet(index, to: newName)
    }
}

struct SelectionToolbar: View {
    let model: WorkbookModel

    var body: some View {
        let style = model.activeStyle
        HStack(spacing: 2) {
            chip("Σ Sum") { model.autoSum() }
            chip("$ Currency") { model.setNumberFormat(.currency) }
            iconButton("bold", "Bold", on: style.bold) { model.toggleBold() }
            iconButton("italic", "Italic", on: style.italic) { model.toggleItalic() }
            iconButton("arrow.down.to.line", "Fill Down", on: false) { model.fillDown() }
                .disabled(model.selection.minRow == model.selection.maxRow)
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

    private func iconButton(_ symbol: String, _ label: String, on: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .frame(width: 38, height: 36)
                .background(on ? Color.accentColor.opacity(0.15) : .clear, in: RoundedRectangle(cornerRadius: 8))
        }
        .accessibilityLabel(label)
    }
}

struct CommandPalette: View {
    @Bindable var model: WorkbookModel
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
                    TextField("Try “currency”, “freeze”, “insert row”…", text: $query)
                        .font(.title3)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .focused($focused)
                        .accessibilityIdentifier("palette.field")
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
                            .accessibilityIdentifier("palette.\(c.name)")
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

extension Color {
    /// "#RRGGBB"; nil for "" or anything else.
    init?(hex: String) {
        guard let ui = UIColor(hex: hex) else { return nil }
        self.init(uiColor: ui)
    }
}

/// A note under the formula bar when edits aren't saved the usual way.
struct FileBanner: View {
    @Bindable var model: WorkbookModel

    var body: some View {
        if let (icon, text, action) = content, !model.isBannerDismissed {
            HStack(spacing: 10) {
                Image(systemName: icon).foregroundStyle(.orange)
                Text(text).font(.subheadline).lineLimit(2)
                Spacer(minLength: 8)
                Button(action.title, action: action.run)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .accessibilityIdentifier("banner.action")
                Button { model.isBannerDismissed = true } label: { Image(systemName: "xmark") }
                    .buttonStyle(.borderless)
                    .foregroundStyle(.secondary)
                    .accessibilityLabel("Dismiss")
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .background(Color.orange.opacity(0.10))
            .overlay(alignment: .bottom) { Divider() }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("editor.banner")
        }
    }

    private struct Action { let title: String; let run: () -> Void }

    private var content: (String, String, Action)? {
        let copy = Action(title: "Save a Copy…") { model.onSaveCopy?(.xlsx, true) }
        switch model.fileKind {
        case .sample:
            return ("doc.badge.ellipsis", "This is a sample, so changes aren’t saved.", copy)
        case .protected(let features):
            let list = ListFormatter.localizedString(byJoining: features.map { $0.lowercased() })
            return ("lock.doc", "This workbook has \(list), which Gridwork can’t save yet. The original won’t be changed.", copy)
        case .legacy(let leftOut):
            var text = "This is an Excel 97–2003 workbook. To keep changes, save it as .xlsx; the original won’t be changed."
            if !leftOut.isEmpty {
                let list = ListFormatter.localizedString(byJoining: leftOut.map { $0.lowercased() })
                text += " Not brought over: \(list)."
            }
            return ("doc.badge.arrow.up", text, Action(title: "Save as .xlsx…") { model.onSaveCopy?(.xlsx, true) })
        case .document(let format) where format.isText:
            return ("doc.plaintext", "\(format.name) files keep only the first sheet’s values. Formulas, formatting and other sheets need an Excel file.",
                    Action(title: "Save as Excel…") { model.onSaveCopy?(.xlsx, true) })
        case .document:
            return nil
        }
    }
}
