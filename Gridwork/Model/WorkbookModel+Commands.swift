import Foundation

extension WorkbookModel {
    /// Everything the command palette can run. Names are what users search for.
    var commands: [PaletteCommand] {
        var list: [PaletteCommand] = [
            // File
            PaletteCommand(name: "Save", group: "File", shortcut: "⌘S") { self.onSave?() },
            PaletteCommand(name: "Save a copy…", group: "File", shortcut: "⌥⇧⌘S") { self.onSaveCopy?(.xlsx, true) },
            PaletteCommand(name: "Export as CSV…", group: "File", shortcut: "") { self.onSaveCopy?(.csv, false) },

            // Edit
            PaletteCommand(name: "Undo", group: "Edit", shortcut: "⌘Z") { self.undo() },
            PaletteCommand(name: "Redo", group: "Edit", shortcut: "⇧⌘Z") { self.redo() },
            PaletteCommand(name: "Cut", group: "Edit", shortcut: "⌘X") { self.copy(cut: true) },
            PaletteCommand(name: "Copy", group: "Edit", shortcut: "⌘C") { self.copy() },
            PaletteCommand(name: "Paste", group: "Edit", shortcut: "⌘V") { self.paste() },
            PaletteCommand(name: "Fill down", group: "Edit", shortcut: "⌘D") { self.fillDown() },
            PaletteCommand(name: "Fill right", group: "Edit", shortcut: "⌘R") { self.fillRight() },
            PaletteCommand(name: "Clear contents", group: "Edit", shortcut: "⌫") { self.clearSelection() },
            PaletteCommand(name: "Clear formatting", group: "Edit", shortcut: "") { self.clearFormatting() },
            PaletteCommand(name: "Select all", group: "Edit", shortcut: "⌘A") { self.selectAll() },
            PaletteCommand(name: "Find", group: "Edit", shortcut: "⌘F") { self.showFind() },
            PaletteCommand(name: "Find and replace", group: "Edit", shortcut: "⌥⌘F") { self.showFind(replace: true) },

            // Formulas
            PaletteCommand(name: "AutoSum selection", group: "Formulas", shortcut: "⌥=") { self.autoSum() },
            PaletteCommand(name: "Enter as array formula", group: "Formulas", shortcut: "⌘↩") { self.commitArrayFormula() },

            // Rows and columns
            PaletteCommand(name: "Insert row above", group: "Rows", shortcut: "") { self.insertRows(above: true) },
            PaletteCommand(name: "Insert row below", group: "Rows", shortcut: "") { self.insertRows(above: false) },
            PaletteCommand(name: "Delete rows", group: "Rows", shortcut: "") { self.deleteRows() },
            PaletteCommand(name: "Move rows up", group: "Rows", shortcut: "") { self.moveRows(by: -1) },
            PaletteCommand(name: "Move rows down", group: "Rows", shortcut: "") { self.moveRows(by: 1) },
            PaletteCommand(name: "Hide rows", group: "Rows", shortcut: "") { self.setRowsHidden(true) },
            PaletteCommand(name: "Insert column left", group: "Columns", shortcut: "") { self.insertColumns(left: true) },
            PaletteCommand(name: "Insert column right", group: "Columns", shortcut: "") { self.insertColumns(left: false) },
            PaletteCommand(name: "Delete columns", group: "Columns", shortcut: "") { self.deleteColumns() },
            PaletteCommand(name: "Move columns left", group: "Columns", shortcut: "") { self.moveColumns(by: -1) },
            PaletteCommand(name: "Move columns right", group: "Columns", shortcut: "") { self.moveColumns(by: 1) },
            PaletteCommand(name: "Hide columns", group: "Columns", shortcut: "") { self.setColumnsHidden(true) },
            PaletteCommand(name: "Unhide rows and columns", group: "View", shortcut: "") { self.unhideAround() },
            PaletteCommand(name: "Reset row height and column width", group: "View", shortcut: "") { self.resetSizes() },

            // Sheets
            PaletteCommand(name: "Add sheet", group: "Sheets", shortcut: "") { self.addSheet() },
            PaletteCommand(name: "Duplicate sheet", group: "Sheets", shortcut: "") { self.duplicateSheet(self.sheet) },
            PaletteCommand(name: "Rename sheet", group: "Sheets", shortcut: "") { self.renamingSheet = self.sheet },
            PaletteCommand(name: "Delete sheet", group: "Sheets", shortcut: "") { self.deleteSheet(self.sheet) },
            PaletteCommand(name: "Hide sheet", group: "Sheets", shortcut: "") { self.setSheetHidden(self.sheet, true) },
            PaletteCommand(name: "Next sheet", group: "Sheets", shortcut: "") { self.cycleSheet(1) },
            PaletteCommand(name: "Previous sheet", group: "Sheets", shortcut: "") { self.cycleSheet(-1) },

            // View
            PaletteCommand(name: "Freeze panes at selection", group: "View", shortcut: "") { self.freezeAtSelection() },
            PaletteCommand(name: "Freeze top row", group: "View", shortcut: "") { self.freeze(rows: 1, columns: 0) },
            PaletteCommand(name: "Freeze first column", group: "View", shortcut: "") { self.freeze(rows: 0, columns: 1) },
            PaletteCommand(name: "Unfreeze panes", group: "View", shortcut: "") { self.freeze(rows: 0, columns: 0) },
            PaletteCommand(name: layout.grid_lines ? "Hide gridlines" : "Show gridlines", group: "View", shortcut: "") { self.toggleGridLines() },
            PaletteCommand(name: "Toggle inspector", group: "View", shortcut: "⌥⌘I") { self.isInspectorOpen.toggle() },

            // Format
            PaletteCommand(name: "Bold", group: "Format", shortcut: "⌘B") { self.toggleBold() },
            PaletteCommand(name: "Italic", group: "Format", shortcut: "⌘I") { self.toggleItalic() },
            PaletteCommand(name: "Underline", group: "Format", shortcut: "⌘U") { self.toggleUnderline() },
            PaletteCommand(name: "Strikethrough", group: "Format", shortcut: "") { self.toggleStrikethrough() },
            PaletteCommand(name: "Wrap text", group: "Format", shortcut: "") { self.toggleWrap() },
            PaletteCommand(name: "Align left", group: "Format", shortcut: "") { self.setHorizontalAlignment("left") },
            PaletteCommand(name: "Align center", group: "Format", shortcut: "") { self.setHorizontalAlignment("center") },
            PaletteCommand(name: "Align right", group: "Format", shortcut: "") { self.setHorizontalAlignment("right") },
            PaletteCommand(name: "Increase font size", group: "Format", shortcut: "") { self.setFontSize(self.activeStyle.size + 1) },
            PaletteCommand(name: "Decrease font size", group: "Format", shortcut: "") { self.setFontSize(self.activeStyle.size - 1) },
            PaletteCommand(name: "Merge and center", group: "Format", shortcut: "") { self.merge("center") },
            PaletteCommand(name: "Merge cells", group: "Format", shortcut: "") { self.merge("merge") },
            PaletteCommand(name: "Merge across", group: "Format", shortcut: "") { self.merge("across") },
            PaletteCommand(name: "Unmerge cells", group: "Format", shortcut: "") { self.unmerge() },
            PaletteCommand(name: "Borders: all", group: "Format", shortcut: "") { self.setBorder("All") },
            PaletteCommand(name: "Borders: outside", group: "Format", shortcut: "") { self.setBorder("Outer") },
            PaletteCommand(name: "Borders: none", group: "Format", shortcut: "") { self.setBorder("None") },

            // Links
            PaletteCommand(name: "Open link", group: "Links", shortcut: "⌘-click") { self.openLink() },
            PaletteCommand(name: "Remove link", group: "Links", shortcut: "") { self.removeLink() },

            // Pivot tables
            PaletteCommand(name: "Create pivot table", group: "Data", shortcut: "") { self.createPivot() },
            PaletteCommand(name: "Refresh all pivot tables", group: "Data", shortcut: "") { self.refreshPivots() },

            // Data
            PaletteCommand(name: "Sort ascending", group: "Data", shortcut: "") { self.quickSort(ascending: true) },
            PaletteCommand(name: "Sort descending", group: "Data", shortcut: "") { self.quickSort(ascending: false) },
            PaletteCommand(name: "Custom sort…", group: "Data", shortcut: "⇧⌘S") { self.showSortDialog() },
            PaletteCommand(name: "Filter", group: "Data", shortcut: "⇧⌘L") { self.toggleFilter() },
            PaletteCommand(name: "Reapply filter", group: "Data", shortcut: "") { self.reapplyFilter() },
            PaletteCommand(name: "Format as table…", group: "Data", shortcut: "⌥⌘T") { self.showTableDialog() },
            PaletteCommand(name: "Data validation…", group: "Data", shortcut: "") { self.showValidationDialog() },
            PaletteCommand(name: "Circle invalid data", group: "Data", shortcut: "") { self.toggleInvalidCircles() },
        ]
        for preset in NumberFormatPreset.allCases {
            list.append(PaletteCommand(name: "Format as \(preset.rawValue.lowercased())", group: "Format",
                                       shortcut: preset == .currency ? "⇧⌘4" : preset == .percent ? "⇧⌘5" : preset == .general ? "⇧⌘0" : "") {
                self.setNumberFormat(preset)
            })
        }
        for kind in ChartKind.allCases {
            list.append(PaletteCommand(name: "Insert \(kind.title.lowercased()) chart", group: "Charts", shortcut: "") { self.insertChart(kind) })
        }
        if let id = selectedChartID {
            list.insert(PaletteCommand(name: "Delete chart", group: "Charts", shortcut: "⌫") { self.deleteChart(id) }, at: 0)
            list.insert(PaletteCommand(name: "Duplicate chart", group: "Charts", shortcut: "") { self.duplicateChart(id) }, at: 0)
        }
        for preset in RulePreset.allCases where !preset.needsValue {
            list.append(PaletteCommand(name: "Highlight: \(preset.title.lowercased())", group: "Rules", shortcut: "") { self.addRule(preset) })
        }
        for name in namedStyles {
            list.append(PaletteCommand(name: "Cell style: \(name)", group: "Styles", shortcut: "") { self.applyNamedStyle(name) })
        }
        for item in visibleSheets where item.index != sheet {
            list.append(PaletteCommand(name: "Go to sheet “\(item.info.name)”", group: "Sheets", shortcut: "") { self.selectSheet(item.index) })
        }
        for name in definedNames {
            list.append(PaletteCommand(name: "Go to \(name.name)", group: "Names", shortcut: "") { self.goTo(name) })
        }
        return list
    }

    func cycleSheet(_ delta: Int) {
        let visible = visibleSheets.map(\.index)
        guard let i = visible.firstIndex(of: sheet), !visible.isEmpty else { return }
        selectSheet(visible[(i + delta + visible.count) % visible.count])
    }
}
