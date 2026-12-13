import UIKit

/// Menus for the grid: right-click / touch-and-hold on cells and headers, and the
/// edit menu shown when tapping the selection again on iPad.
@MainActor
enum GridMenus {
    static func cells(_ m: WorkbookModel) -> UIMenu {
        UIMenu(children: [clipboard(m), insertDelete(m), fill(m), data(m), merge(m), link(m), clear(m), freeze(m)])
    }

    /// Sorting and charts for the data around the selection.
    static func data(_ m: WorkbookModel) -> UIMenu {
        UIMenu(options: .displayInline, children: [
            UIMenu(title: "Sort", image: UIImage(systemName: "arrow.up.arrow.down"), children: [
                action("Sort Ascending", "arrow.up") { m.quickSort(ascending: true) },
                action("Sort Descending", "arrow.down") { m.quickSort(ascending: false) },
                action("Custom Sort…", "slider.horizontal.3") { m.showSortDialog() },
            ]),
            action(m.hasFilterHere ? "Remove Filter" : "Filter", "line.3.horizontal.decrease") { m.toggleFilter() },
            action(m.activeTable == nil ? "Format as Table…" : "Table Options…", "tablecells") { m.showTableDialog() },
            action("Data Validation…", "checkmark.shield") { m.showValidationDialog() },
            UIMenu(title: "Insert Chart", image: UIImage(systemName: "chart.bar"),
                   children: ChartKind.allCases.map { kind in action(kind.title, kind.symbol) { m.insertChart(kind) } }),
        ])
    }

    static func chart(_ m: WorkbookModel, _ id: Int) -> UIMenu {
        guard let spec = m.chartsOnSheet.first(where: { $0.id == id }) else { return UIMenu() }
        var options: [UIMenuElement] = []
        if spec.kind.stacks {
            options.append(UIMenu(title: "Arrange Series", image: UIImage(systemName: "square.stack.3d.up"), children: ChartGrouping.allCases.map { g in
                let a = action(g.title(for: spec.kind), nil) { m.updateChart(id, ["grouping": g.rawValue]) }
                a.state = spec.grouping == g ? .on : .off
                return a
            }))
        }
        if !spec.range.isEmpty {
            options.append(action(spec.by_columns ? "Series in Rows" : "Series in Columns", "arrow.left.arrow.right") {
                m.updateChart(id, ["by_columns": !spec.by_columns])
            })
        }
        options.append(UIMenu(title: "Legend", image: UIImage(systemName: "list.bullet.rectangle"), children: ChartLegend.allCases.map { l in
            let a = action(l.title, nil) { m.updateChart(id, ["legend": l.rawValue]) }
            a.state = spec.legend == l ? .on : .off
            return a
        }))
        options.append(action(spec.labels ? "Hide Values" : "Show Values", "number") { m.updateChart(id, ["labels": !spec.labels]) })
        return UIMenu(children: [
            action("Edit Chart…", "slider.horizontal.3") {
                m.selectChart(id)
                m.isInspectorOpen = true
            },
            UIMenu(title: "Chart Type", image: UIImage(systemName: spec.kind.symbol), children: ChartKind.allCases.map { kind in
                let a = action(kind.title, kind.symbol) { m.updateChart(id, ["kind": kind.rawValue]) }
                a.state = spec.kind == kind ? .on : .off
                return a
            }),
            UIMenu(options: .displayInline, children: options),
            UIMenu(options: .displayInline, children: [
                action("Duplicate Chart", "plus.square.on.square") { m.duplicateChart(id) },
                action("Delete Chart", "trash", destructive: true) { m.deleteChart(id) },
            ]),
        ])
    }

    static func columns(_ m: WorkbookModel) -> UIMenu {
        let n = m.selection.maxCol - m.selection.minCol + 1
        let s = n == 1 ? "Column" : "\(n) Columns"
        return UIMenu(children: [
            clipboard(m),
            UIMenu(options: .displayInline, children: [
                action("Insert \(s) Left", "arrow.left.to.line") { m.insertColumns(left: true) },
                action("Insert \(s) Right", "arrow.right.to.line") { m.insertColumns(left: false) },
                action("Delete \(s)", "trash", destructive: true) { m.deleteColumns() },
            ]),
            UIMenu(options: .displayInline, children: [
                action("Sort Ascending", "arrow.up") { m.quickSort(ascending: true) },
                action("Sort Descending", "arrow.down") { m.quickSort(ascending: false) },
            ]),
            UIMenu(options: .displayInline, children: [
                action("Move Left", "arrow.left") { m.moveColumns(by: -1) },
                action("Move Right", "arrow.right") { m.moveColumns(by: 1) },
            ]),
            UIMenu(options: .displayInline, children: [
                action("Hide \(s)", "eye.slash") { m.setColumnsHidden(true) },
                action("Unhide Columns", "eye") { m.unhideAround() },
                action("Reset Width", "arrow.left.and.right") {
                    m.setColumnWidth(CGFloat(m.layout.default_column_width) * GridGeometry.columnScale, columns: m.selection.minCol...m.selection.maxCol)
                },
                action("Freeze Through Column \(CellAddress.columnName(m.selection.maxCol))", "snowflake") {
                    m.freeze(rows: m.geometry.frozenRows, columns: m.selection.maxCol + 1)
                },
            ]),
            clear(m),
        ])
    }

    static func rows(_ m: WorkbookModel) -> UIMenu {
        let n = m.selection.maxRow - m.selection.minRow + 1
        let s = n == 1 ? "Row" : "\(n) Rows"
        return UIMenu(children: [
            clipboard(m),
            UIMenu(options: .displayInline, children: [
                action("Insert \(s) Above", "arrow.up.to.line") { m.insertRows(above: true) },
                action("Insert \(s) Below", "arrow.down.to.line") { m.insertRows(above: false) },
                action("Delete \(s)", "trash", destructive: true) { m.deleteRows() },
            ]),
            UIMenu(options: .displayInline, children: [
                action("Move Up", "arrow.up") { m.moveRows(by: -1) },
                action("Move Down", "arrow.down") { m.moveRows(by: 1) },
            ]),
            UIMenu(options: .displayInline, children: [
                action("Hide \(s)", "eye.slash") { m.setRowsHidden(true) },
                action("Unhide Rows", "eye") { m.unhideAround() },
                action("Reset Height", "arrow.up.and.down") {
                    m.setRowHeight(CGFloat(m.layout.default_row_height) * GridGeometry.rowScale, rows: m.selection.minRow...m.selection.maxRow)
                },
                action("Freeze Through Row \(m.selection.maxRow + 1)", "snowflake") {
                    m.freeze(rows: m.selection.maxRow + 1, columns: m.geometry.frozenCols)
                },
            ]),
            clear(m),
        ])
    }

    /// The compact menu for tapping the selection again on iPad.
    static func editMenu(_ m: WorkbookModel) -> UIMenu {
        var items: [UIMenuElement] = [
            action("Cut", "scissors") { m.copy(cut: true) },
            action("Copy", "doc.on.doc") { m.copy() },
        ]
        if m.canPaste { items.append(action("Paste", "doc.on.clipboard") { m.paste() }) }
        items.append(action("Edit", "pencil") { m.beginEditingActiveCell() })
        if !m.selection.isSingleCell {
            items.append(action("Fill Down", "arrow.down.to.line") { m.fillDown() })
            items.append(action("Fill Right", "arrow.right.to.line") { m.fillRight() })
        }
        items.append(action("Clear", "xmark") { m.clearSelection() })
        items.append(insertDelete(m))
        if m.activeLink != nil { items.append(action("Open Link", "link") { m.openLink() }) }
        return UIMenu(children: items)
    }

    // MARK: Groups

    private static func clipboard(_ m: WorkbookModel) -> UIMenu {
        var items: [UIMenuElement] = [
            action("Cut", "scissors") { m.copy(cut: true) },
            action("Copy", "doc.on.doc") { m.copy() },
        ]
        let paste = action("Paste", "doc.on.clipboard") { m.paste() }
        if !m.canPaste { paste.attributes = .disabled }
        items.append(paste)
        return UIMenu(options: .displayInline, children: items)
    }

    private static func insertDelete(_ m: WorkbookModel) -> UIMenu {
        UIMenu(options: .displayInline, children: [
            UIMenu(title: "Insert", image: UIImage(systemName: "plus.square.on.square"), children: [
                action("Row Above", "arrow.up.to.line") { m.insertRows(above: true) },
                action("Row Below", "arrow.down.to.line") { m.insertRows(above: false) },
                action("Column Left", "arrow.left.to.line") { m.insertColumns(left: true) },
                action("Column Right", "arrow.right.to.line") { m.insertColumns(left: false) },
            ]),
            UIMenu(title: "Delete", image: UIImage(systemName: "minus.square"), children: [
                action("Rows", "rectangle.topthird.inset.filled", destructive: true) { m.deleteRows() },
                action("Columns", "rectangle.leftthird.inset.filled", destructive: true) { m.deleteColumns() },
            ]),
        ])
    }

    private static func fill(_ m: WorkbookModel) -> UIMenu {
        let down = action("Fill Down", "arrow.down.to.line") { m.fillDown() }
        let right = action("Fill Right", "arrow.right.to.line") { m.fillRight() }
        if m.selection.minRow == m.selection.maxRow { down.attributes = .disabled }
        if m.selection.minCol == m.selection.maxCol { right.attributes = .disabled }
        return UIMenu(options: .displayInline, children: [down, right])
    }

    private static func merge(_ m: WorkbookModel) -> UIMenu {
        UIMenu(title: "Merge", image: UIImage(systemName: "rectangle.compress.vertical"), children: [
            action("Merge & Center", "text.aligncenter") { m.merge("center") },
            action("Merge Cells", "rectangle") { m.merge("merge") },
            action("Merge Across", "rectangle.split.1x2") { m.merge("across") },
            action("Unmerge", "rectangle.split.2x2") { m.unmerge() },
        ])
    }

    private static func link(_ m: WorkbookModel) -> UIMenuElement {
        if m.activeLink != nil {
            return UIMenu(options: .displayInline, children: [
                action("Open Link", "link") { m.openLink() },
                action("Remove Link", "link.badge.plus") { m.removeLink() },
            ])
        }
        return action("Add Link…", "link") {
            m.isInspectorOpen = true
            m.inspectorTab = .cell
            m.flash("Enter the link in the inspector")
        }
    }

    private static func clear(_ m: WorkbookModel) -> UIMenu {
        UIMenu(options: .displayInline, children: [
            action("Clear Contents", "xmark") { m.clearSelection() },
            action("Clear Formatting", "eraser") { m.clearFormatting() },
        ])
    }

    private static func freeze(_ m: WorkbookModel) -> UIMenuElement {
        if m.geometry.frozenRows > 0 || m.geometry.frozenCols > 0 {
            return action("Unfreeze Panes", "snowflake.slash") { m.freeze(rows: 0, columns: 0) }
        }
        return action("Freeze Panes Here", "snowflake") { m.freezeAtSelection() }
    }

    private static func action(_ title: String, _ image: String?, destructive: Bool = false,
                               _ handler: @escaping @MainActor () -> Void) -> UIAction {
        UIAction(title: title, image: image.flatMap { UIImage(systemName: $0) }, attributes: destructive ? .destructive : []) { _ in
            MainActor.assumeIsolated { handler() }
        }
    }
}
