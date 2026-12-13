import SwiftUI

// MARK: - Rule editor

/// Data Validation: what a range accepts, the message shown when one of its cells is
/// selected, and the alert for other values.
struct ValidationSheet: View {
    let model: WorkbookModel
    @State var request: ValidationRequest
    @Environment(\.dismiss) private var dismiss

    private var rule: Binding<ValidationRule> { $request.rule }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Cells", value: request.range.name)
                    Picker("Allow", selection: rule.kind) {
                        ForEach(ValidationRule.Kind.allCases) { Text($0.title).tag($0) }
                    }
                    .accessibilityIdentifier("validation.kind")
                    criteria
                    if request.rule.kind != .any {
                        Toggle("Ignore blank cells", isOn: rule.allow_blank)
                    }
                } footer: {
                    footer
                }

                Section {
                    TextField("Title", text: rule.prompt_title)
                        .accessibilityIdentifier("validation.promptTitle")
                    TextField("Message", text: rule.prompt, axis: .vertical)
                        .lineLimit(2...4)
                        .accessibilityIdentifier("validation.prompt")
                } header: {
                    Text("Message when a cell is selected")
                } footer: {
                    Text("Leave empty to show no message.")
                }

                if request.rule.kind != .any {
                    Section {
                        Picker("Style", selection: rule.error_style) {
                            ForEach(ValidationRule.AlertStyle.allCases) { Text($0.title).tag($0) }
                        }
                        .pickerStyle(.segmented)
                        .accessibilityIdentifier("validation.errorStyle")
                        TextField("Title", text: rule.error_title)
                        TextField("Message", text: rule.error, axis: .vertical)
                            .lineLimit(2...4)
                            .accessibilityIdentifier("validation.error")
                    } header: {
                        Text("Alert for other values")
                    } footer: {
                        Text("\(request.rule.error_style.detail) Without a message, the alert says what the cells accept.")
                    }
                }

                if request.existing {
                    Section {
                        Button("Remove Rules from \(request.range.name)", role: .destructive) {
                            model.clearValidation(request.range)
                            dismiss()
                        }
                        .accessibilityIdentifier("validation.remove")
                    }
                }
            }
            .navigationTitle("Data Validation")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Apply") {
                        model.setValidation(request.rule, on: request.range)
                        dismiss()
                    }
                    .disabled(!isComplete)
                    .accessibilityIdentifier("validation.apply")
                }
            }
        }
        .frame(minWidth: 440, minHeight: 560)
    }

    @ViewBuilder
    private var criteria: some View {
        let r = request.rule
        switch r.kind {
        case .any:
            EmptyView()
        case .list:
            TextField("Yes, No, Maybe  or  =$H$1:$H$10", text: rule.value1)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .accessibilityIdentifier("validation.value1")
            Toggle("Show a dropdown in the cell", isOn: rule.dropdown)
                .accessibilityIdentifier("validation.dropdown")
        case .custom:
            TextField("=COUNTIF($A:$A, A2) = 1", text: rule.value1)
                .font(.body.monospaced())
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .accessibilityIdentifier("validation.value1")
        default:
            Picker("Data", selection: rule.op) {
                ForEach(ValidationRule.Op.allCases) { Text($0.title).tag($0) }
            }
            .accessibilityIdentifier("validation.op")
            TextField(r.op.takesTwo ? "Minimum" : "Value", text: rule.value1, prompt: Text(placeholder))
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .accessibilityIdentifier("validation.value1")
            if r.op.takesTwo {
                TextField("Maximum", text: rule.value2, prompt: Text(placeholder))
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .accessibilityIdentifier("validation.value2")
            }
        }
    }

    private var placeholder: String {
        switch request.rule.kind {
        case .date: "2026-01-31  or  =TODAY()"
        case .time: "9:00  or  =$B$1"
        default: request.rule.op.takesTwo ? "A number or =B1" : "A number or =B1"
        }
    }

    private var footer: Text {
        switch request.rule.kind {
        case .any: Text("Every value is allowed. Use this to keep only a message.")
        case .list: Text("Separate values with commas, or start with = to use the values of a range.")
        case .custom: Text("A formula that is TRUE for allowed values, written for the first cell of the range.")
        case .text_length: Text("Counts the characters of what the cell shows.")
        default: Text("Values can be formulas starting with =, worked out when a value is entered.")
        }
    }

    private var isComplete: Bool {
        let r = request.rule
        switch r.kind {
        case .any: return true
        case .list, .custom: return !r.value1.trimmingCharacters(in: .whitespaces).isEmpty
        default: return !r.value1.isEmpty && (!r.op.takesTwo || !r.value2.isEmpty)
        }
    }
}

// MARK: - Dropdown

/// A list's values, to pick one for the cell.
struct ValidationListMenu: View {
    let model: WorkbookModel
    let request: ValidationListRequest
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let info = model.validation(at: request.cell)
        let items = info?.list ?? []
        let current = model.engine.input(sheet: model.sheet, at: request.cell)
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if items.isEmpty {
                    Text("The list is empty.")
                        .foregroundStyle(.secondary)
                        .padding(12)
                }
                ForEach(items, id: \.self) { item in
                    Button {
                        model.pick(item, for: request.cell)
                        dismiss()
                    } label: {
                        HStack {
                            Text(item).lineLimit(1)
                            Spacer()
                            if item.caseInsensitiveCompare(current) == .orderedSame {
                                Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
                            }
                        }
                        .padding(.horizontal, 12)
                        .frame(height: 38)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("validation.item.\(item)")
                    Divider()
                }
            }
        }
        .frame(width: 240)
        .frame(maxHeight: min(360, CGFloat(max(items.count, 1)) * 39 + 4))
        .accessibilityIdentifier("validation.list")
    }
}

// MARK: - Input message

/// The rule's message for the selected cell, a small note beside it.
struct ValidationPrompt: View {
    let title: String
    let message: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if !title.isEmpty { Text(title).font(.caption.weight(.semibold)) }
            if !message.isEmpty { Text(message).font(.caption) }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .frame(maxWidth: 240, alignment: .leading)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color(.separator), lineWidth: 0.5))
        .shadow(color: .black.opacity(0.08), radius: 4, y: 2)
        .allowsHitTesting(false)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("validation.promptNote")
    }
}

// MARK: - Alert

extension View {
    /// The alert for input a validation rule refused, with the answers its style offers.
    func validationAlert(_ model: WorkbookModel) -> some View {
        let alert = model.validationAlert
        return self.alert(
            alert?.title ?? "",
            isPresented: Binding(get: { model.validationAlert != nil }, set: { if !$0, model.validationAlert != nil { model.validationAlert = nil } }),
            presenting: alert
        ) { a in
            switch a.style {
            case .stop:
                Button("Retry") { model.retryRefusedInput() }
                Button("Cancel", role: .cancel) { model.dropRefusedInput() }
            case .warning:
                Button("Keep It") { model.keepRefusedInput() }
                Button("Edit") { model.retryRefusedInput() }
                Button("Cancel", role: .cancel) { model.dropRefusedInput() }
            case .information:
                Button("OK") { model.keepRefusedInput() }
                Button("Cancel", role: .cancel) { model.dropRefusedInput() }
            }
        } message: { a in
            Text(a.style == .warning ? "\(a.message)\n\nKeep this value anyway?" : a.message)
        }
    }
}

// MARK: - Inspector

/// The active cell's rule, in the Cell inspector.
struct ValidationInspectorSection: View {
    @Bindable var model: WorkbookModel

    var body: some View {
        let info = model.activeValidation
        InspectorSection("Data Validation") {
            if let info {
                VStack(alignment: .leading, spacing: 2) {
                    Text(info.rule.summary).font(.subheadline).lineLimit(2)
                    Text(info.ranges).font(.caption.monospaced()).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("inspector.validationSummary")
            }
            HStack(spacing: 6) {
                Button(info == nil ? "Add Rule…" : "Edit Rule…", systemImage: "checkmark.shield") { model.showValidationDialog() }
                    .accessibilityIdentifier("inspector.validation")
                if info != nil {
                    Button("Remove", role: .destructive) { model.clearValidation(model.selection) }
                }
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
        }
    }
}
