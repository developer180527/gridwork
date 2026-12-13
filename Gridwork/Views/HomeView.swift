import SwiftUI

/// The launch screen: actions in the sidebar, recent spreadsheets in the main panel.
struct HomeView: View {
    @Bindable var app: AppModel
    @Environment(\.horizontalSizeClass) private var sizeClass

    // A hand-built split rather than NavigationSplitView: on the Mac, NavigationSplitView
    // installs a window toolbar that stays behind when the editor replaces this screen.
    var body: some View {
        if sizeClass == .compact {
            VStack(spacing: 0) {
                HomeSidebar(app: app, compact: true)
                Divider()
                RecentsPanel(app: app)
            }
        } else {
            HStack(spacing: 0) {
                HomeSidebar(app: app, compact: false)
                    .frame(width: 280)
                    .background(Color(.secondarySystemBackground))
                Divider().ignoresSafeArea()
                RecentsPanel(app: app)
            }
        }
    }
}

// MARK: - Sidebar

struct HomeSidebar: View {
    let app: AppModel
    var compact: Bool

    var body: some View {
        if compact {
            actions
        } else {
            list
        }
    }

    // Plain stack, not a List: on the Mac a sidebar List takes letter keys for
    // type-to-select, which stops the search field from receiving typed text.
    private var list: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 4) {
                sectionTitle("Start From")
                SidebarRow(title: "Blank Sheet", systemImage: "square.grid.3x3", action: app.newSpreadsheet)
                    .accessibilityIdentifier("home.template.blank")
                SidebarRow(title: "Budget (Sample)", systemImage: "chart.bar.doc.horizontal", action: app.openSampleBudget)
                    .accessibilityIdentifier("home.template.budget")
                sectionTitle("Library").padding(.top, 14)
                SidebarRow(title: "Recents", systemImage: "clock", isSelected: true, action: {})
                    .accessibilityAddTraits(.isSelected)
            }
            .padding(.horizontal, 12)
            .padding(.bottom, 16)
        }
        .safeAreaInset(edge: .top, spacing: 0) { actions }
    }

    private func sectionTitle(_ text: String) -> some View {
        Text(text)
            .font(.caption.weight(.semibold))
            .foregroundStyle(.secondary)
            .padding(.horizontal, 8)
            .padding(.top, 8)
            .padding(.bottom, 2)
            .accessibilityAddTraits(.isHeader)
    }
}

struct SidebarRow: View {
    let title: String
    let systemImage: String
    var isSelected = false
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Label(title, systemImage: systemImage)
                .font(.body)
                .foregroundStyle(.primary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 10)
                .frame(minHeight: 40)
                .background(background, in: RoundedRectangle(cornerRadius: 8))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
    }

    private var background: Color {
        if isSelected { return Color.accentColor.opacity(0.16) }
        return hovering ? Color.primary.opacity(0.06) : .clear
    }
}

extension HomeSidebar {
    private var actions: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(spacing: 12) {
                AppMark(size: 40)
                VStack(alignment: .leading, spacing: 1) {
                    Text("Gridwork").font(.title3.weight(.semibold))
                    Text("Spreadsheets").font(.caption).foregroundStyle(.secondary)
                }
            }
            VStack(spacing: 10) {
                Button(action: app.newSpreadsheet) {
                    Label("New Spreadsheet", systemImage: "plus")
                        .frame(maxWidth: .infinity)
                        .frame(height: 30)
                }
                .buttonStyle(.borderedProminent)
                .accessibilityIdentifier("home.new")

                Button(action: app.presentOpenPanel) {
                    Label("Open…", systemImage: "folder")
                        .frame(maxWidth: .infinity)
                        .frame(height: 30)
                }
                .buttonStyle(.bordered)
                .accessibilityIdentifier("home.open")
            }
            .font(.body.weight(.medium))
        }
        .padding(.horizontal, 20)
        .padding(.top, 12)
        .padding(.bottom, 8)
    }
}

/// The app's glyph: a rounded tile with a small grid.
struct AppMark: View {
    var size: CGFloat

    var body: some View {
        RoundedRectangle(cornerRadius: size * 0.24, style: .continuous)
            .fill(LinearGradient(colors: [Color(red: 0.13, green: 0.36, blue: 0.86), Color(red: 0.07, green: 0.24, blue: 0.66)],
                                 startPoint: .top, endPoint: .bottom))
            .overlay {
                Image(systemName: "tablecells")
                    .font(.system(size: size * 0.5, weight: .medium))
                    .foregroundStyle(.white)
            }
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

// MARK: - Recents

struct RecentsPanel: View {
    @Bindable var app: AppModel
    @State private var search = ""
    @State private var sort = Sort.date

    enum Sort: String, CaseIterable, Identifiable {
        case date = "Date Opened"
        case name = "Name"
        var id: String { rawValue }
    }

    private var visibleItems: [RecentItem] {
        let q = search.trimmingCharacters(in: .whitespaces)
        let filtered = app.recents.items.filter { q.isEmpty || $0.name.localizedCaseInsensitiveContains(q) }
        switch sort {
        case .date: return filtered.sorted { $0.lastOpened > $1.lastOpened }
        case .name: return filtered.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            content
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            Text("Recents")
                .font(.largeTitle.weight(.bold))
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 12)
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Search recents", text: $search)
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("home.search")
                // Always laid out, so the field never changes size (and loses focus) while typing.
                Button {
                    search = ""
                } label: {
                    Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .opacity(search.isEmpty ? 0 : 1)
                .disabled(search.isEmpty)
                .accessibilityLabel("Clear search")
                .accessibilityIdentifier("home.search.clear")
            }
            .padding(.horizontal, 10)
            .frame(width: 240, height: 36)
            .background(Color(.tertiarySystemFill), in: RoundedRectangle(cornerRadius: 10))
            Menu {
                Picker("Sort By", selection: $sort) {
                    ForEach(Sort.allCases) { Text($0.rawValue).tag($0) }
                }
            } label: {
                Image(systemName: "arrow.up.arrow.down")
                    .frame(width: 36, height: 36)
                    .background(Color(.tertiarySystemFill), in: RoundedRectangle(cornerRadius: 10))
            }
            .accessibilityLabel("Sort")
            .accessibilityIdentifier("home.sort")
        }
        .padding(.horizontal, 28)
        .padding(.top, 24)
        .padding(.bottom, 8)
    }

    @ViewBuilder
    private var content: some View {
        Group {
            if app.recents.items.isEmpty {
                ContentUnavailableView {
                    Label("No Recent Spreadsheets", systemImage: "tablecells")
                } description: {
                    Text("Create a new spreadsheet, or open one from Files.")
                } actions: {
                    Button("New Spreadsheet", action: app.newSpreadsheet).buttonStyle(.borderedProminent)
                    Button("Open…", action: app.presentOpenPanel)
                }
            } else if visibleItems.isEmpty {
                ContentUnavailableView.search(text: search)
            } else {
                ScrollView {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 190, maximum: 260), spacing: 24, alignment: .top)],
                              alignment: .leading, spacing: 28) {
                        ForEach(visibleItems) { item in
                            RecentCard(item: item)
                                .onTapGesture { app.open(item) }
                                .accessibilityElement(children: .combine)
                                .accessibilityAddTraits(.isButton)
                                .accessibilityIdentifier("recent.\(item.name)")
                                .contextMenu {
                                    Button("Open", systemImage: "arrow.up.forward.app") { app.open(item) }
                                    if item.kind == .file {
                                        Button("Remove from Recents", systemImage: "minus.circle", role: .destructive) {
                                            app.recents.remove(item)
                                        }
                                    }
                                }
                        }
                    }
                    .padding(.horizontal, 28)
                    .padding(.vertical, 20)
                }
                .accessibilityIdentifier("home.recents")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct RecentCard: View {
    let item: RecentItem

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            SheetThumbnail(accent: accent)
                .aspectRatio(4 / 3, contentMode: .fit)
                .overlay(alignment: .bottomTrailing) {
                    Text(item.kind == .sample ? "SAMPLE" : item.fileExtension.uppercased())
                        .font(.system(size: 10, weight: .bold))
                        .tracking(0.6)
                        .foregroundStyle(.white)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3)
                        .background(accent, in: RoundedRectangle(cornerRadius: 5))
                        .padding(10)
                }
            VStack(alignment: .leading, spacing: 3) {
                Text(item.name)
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
                Text("\(item.folder) · \(item.lastOpened.formatted(.relative(presentation: .named)))")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .padding(.horizontal, 2)
        }
        .contentShape(Rectangle())
    }

    private var accent: Color {
        switch item.fileExtension {
        case "csv", "tsv", "txt": return Color(red: 0.42, green: 0.45, blue: 0.50)
        case "xlsx", "xls", "xlsm": return Color(red: 0.12, green: 0.50, blue: 0.32)
        default: return Color(red: 0.13, green: 0.36, blue: 0.86)
        }
    }
}

/// A quiet, generic sheet preview: header band, row lines, a few filled cells.
struct SheetThumbnail: View {
    var accent: Color

    var body: some View {
        Canvas { ctx, size in
            let cols = 5, rows = 9
            let headerH = size.height / CGFloat(rows + 1)
            let cw = size.width / CGFloat(cols), rh = (size.height - headerH) / CGFloat(rows)
            ctx.fill(Path(CGRect(x: 0, y: 0, width: size.width, height: headerH)), with: .color(accent.opacity(0.16)))
            for r in 0..<rows {
                for c in 0..<cols {
                    // Deterministic pattern of "filled" cells.
                    let filled = c == 0 ? r != 7 : (r * 7 + c * 3) % 5 != 0 && r != 7
                    guard filled else { continue }
                    let w = c == 0 ? cw * 0.62 : cw * (0.35 + CGFloat((r + c) % 3) * 0.12)
                    let x = c == 0 ? CGFloat(c) * cw + 8 : CGFloat(c + 1) * cw - w - 8
                    let rect = CGRect(x: x, y: headerH + CGFloat(r) * rh + rh * 0.36, width: w, height: rh * 0.28)
                    ctx.fill(Path(roundedRect: rect, cornerRadius: 2),
                             with: .color(r == 8 ? accent.opacity(0.55) : Color.primary.opacity(0.13)))
                }
            }
            var lines = Path()
            for r in 0...rows {
                let y = headerH + CGFloat(r) * rh
                lines.move(to: CGPoint(x: 0, y: y))
                lines.addLine(to: CGPoint(x: size.width, y: y))
            }
            for c in 1..<cols {
                let x = CGFloat(c) * cw
                lines.move(to: CGPoint(x: x, y: 0))
                lines.addLine(to: CGPoint(x: x, y: size.height))
            }
            ctx.stroke(lines, with: .color(Color.primary.opacity(0.07)), lineWidth: 1)
        }
        .background(Color(.systemBackground))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color.primary.opacity(0.10)))
        .shadow(color: .black.opacity(0.06), radius: 8, y: 3)
    }
}
