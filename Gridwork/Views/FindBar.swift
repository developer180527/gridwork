import SwiftUI

/// Find and Replace: a strip above the grid, so it never covers a match.
struct FindBar: View {
    @Bindable var model: WorkbookModel
    @FocusState private var focus: Field?

    private enum Field { case find, replace }

    /// The open bar's state; the bar only exists while it is open.
    private var state: Binding<FindState> {
        // A field giving up focus as the bar closes must not open it again.
        Binding(get: { model.finder ?? FindState() }, set: { if model.finder != nil { model.finder = $0 } })
    }

    var body: some View {
        VStack(spacing: 6) {
            HStack(spacing: 6) {
                Button {
                    state.wrappedValue.showsReplace.toggle()
                    focus = state.wrappedValue.showsReplace ? .replace : .find
                } label: {
                    Image(systemName: "chevron.right")
                        .rotationEffect(.degrees(state.wrappedValue.showsReplace ? 90 : 0))
                        .frame(width: 22, height: 28)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .accessibilityLabel(state.wrappedValue.showsReplace ? "Hide Replace" : "Show Replace")
                .accessibilityIdentifier("find.toggleReplace")

                field("Find", text: state.query, systemImage: "magnifyingglass", id: "find.query", which: .find) {
                    model.findNext()
                }
                .frame(maxWidth: 420)
                .overlay(alignment: .trailing) {
                    Text(model.findStatus)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(model.findMatches.isEmpty ? .red : .secondary)
                        .padding(.trailing, 8)
                        .allowsHitTesting(false)
                        .accessibilityIdentifier("find.status")
                }

                HStack(spacing: 0) {
                    iconButton("chevron.up", label: "Previous Match", id: "find.previous") { model.findNext(backward: true) }
                    iconButton("chevron.down", label: "Next Match", id: "find.next") { model.findNext() }
                }
                .disabled(model.findMatches.isEmpty)

                optionsMenu

                if let f = model.finder, f.options.scope == .selection, let r = f.within {
                    Text("In \(model.sheets[safe: f.withinSheet]?.name ?? "")!\(r.name)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                Spacer(minLength: 8)

                Button("Done") { model.closeFind() }
                    .font(.subheadline.weight(.semibold))
                    .padding(.leading, 2)
                    .accessibilityIdentifier("find.done")
            }

            if state.wrappedValue.showsReplace {
                HStack(spacing: 6) {
                    Color.clear.frame(width: 22, height: 1)
                    field("Replace with", text: state.replacement, systemImage: "arrow.2.squarepath", id: "find.replacement", which: .replace) {
                        model.replaceCurrent()
                    }
                    .frame(maxWidth: 420)
                    Button("Replace") { model.replaceCurrent() }
                        .accessibilityIdentifier("find.replace")
                    Button("All") { model.replaceAll() }
                        .accessibilityLabel("Replace All")
                        .accessibilityIdentifier("find.replaceAll")
                    Spacer(minLength: 0)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(model.finder?.query.isEmpty ?? true)
                .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .frame(maxWidth: .infinity)
        .background(Color(.secondarySystemBackground))
        .overlay(alignment: .bottom) { Divider() }
        .animation(.snappy(duration: 0.2), value: state.wrappedValue.showsReplace)
        .onAppear { focus = .find }
        .onChange(of: model.finder?.focusToken) { focus = .find }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("find.bar")
    }

    private func field(_ prompt: String, text: Binding<String>, systemImage: String, id: String, which: Field,
                       submit: @escaping () -> Void) -> some View {
        HStack(spacing: 6) {
            Image(systemName: systemImage)
                .font(.caption)
                .foregroundStyle(.secondary)
            TextField(prompt, text: text)
                .textFieldStyle(.plain)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .focused($focus, equals: which)
                .submitLabel(which == .find ? .search : .done)
                .onSubmit {
                    submit()
                    // Return again goes on to the next match.
                    focus = which
                }
                .onKeyPress(.escape) {
                    model.closeFind()
                    return .handled
                }
                .accessibilityIdentifier(id)
        }
        .padding(.horizontal, 8)
        .frame(height: 30)
        .background(Color(.systemBackground), in: RoundedRectangle(cornerRadius: 7))
        .overlay(RoundedRectangle(cornerRadius: 7).stroke(Color(.separator), lineWidth: 0.5))
    }

    private func iconButton(_ symbol: String, label: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 13, weight: .semibold))
                .frame(width: 28, height: 28)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }

    private var optionsMenu: some View {
        Menu {
            Toggle("Match Case", isOn: state.options.matchCase)
            Toggle("Match Entire Cell", isOn: state.options.wholeCell)
            Picker("Look In", selection: state.options.lookIn) {
                ForEach(FindOptions.LookIn.allCases) { Text($0.title).tag($0) }
            }
            .pickerStyle(.menu)
            Picker("Search", selection: Binding(get: { state.wrappedValue.options.scope }, set: { model.setFindScope($0) })) {
                ForEach(FindOptions.Scope.allCases) { Text($0.title).tag($0) }
            }
            .pickerStyle(.menu)
            Picker("Order", selection: state.options.byColumns) {
                Text("By Rows").tag(false)
                Text("By Columns").tag(true)
            }
            .pickerStyle(.menu)
        } label: {
            Image(systemName: hasOptions ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease.circle")
                .font(.system(size: 17))
                .frame(width: 30, height: 28)
                .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .foregroundStyle(hasOptions ? Color.accentColor : .secondary)
        .accessibilityLabel("Find Options")
        .accessibilityIdentifier("find.options")
    }

    private var hasOptions: Bool {
        guard let o = model.finder?.options else { return false }
        return o != FindOptions()
    }
}
