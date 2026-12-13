import UIKit

/// Draws the visible part of the sheet: each pane (scrolling cells, frozen rows, frozen
/// columns, frozen corner), then the row and column headers. Cell contents and styles
/// come from IronCalc as render blocks (`WorkbookModel.renderBlock`).
final class GridCanvas: UIView {
    weak var model: WorkbookModel?
    var offset: CGPoint = .zero
    /// Range the fill handle would extend to, while it is being dragged.
    var fillPreview: CellRange?

    private let accent = UIColor.systemBlue
    private let refColor = UIColor.systemOrange
    /// Light grey on white, dark grey on black: always visible, never louder than the data.
    private let lineColor = UIColor { $0.userInterfaceStyle == .dark
        ? UIColor(white: 0.24, alpha: 1)
        : UIColor(white: 0.85, alpha: 1) }
    private let headerFill = UIColor.secondarySystemBackground
    private let selectionFill = UIColor.systemBlue.withAlphaComponent(0.10)
    private var fonts: [FontKey: UIFont] = [:]

    private struct FontKey: Hashable {
        let size: CGFloat, bold: Bool, italic: Bool
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = true
        isUserInteractionEnabled = false
        contentMode = .redraw
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func draw(_ rect: CGRect) {
        guard let model, let ctx = UIGraphicsGetCurrentContext() else { return }
        let vp = GridViewport(geometry: model.geometry, offset: offset, size: bounds.size)
        UIColor.systemBackground.setFill()
        ctx.fill(bounds)
        for pane in vp.panes {
            drawPane(pane, model: model, vp: vp, in: ctx)
        }
        drawHeaders(model: model, vp: vp, in: ctx)
    }

    // MARK: Panes

    private func drawPane(_ pane: GridViewport.Pane, model: WorkbookModel, vp: GridViewport, in ctx: CGContext) {
        ctx.saveGState()
        defer { ctx.restoreGState() }
        ctx.clip(to: pane.clip)
        let g = model.geometry
        let block = model.renderBlock(rows: pane.rows, cols: pane.cols)
        let hairline = 1 / max(traitCollection.displayScale, 1)

        // Grid lines
        if model.layout.grid_lines {
            lineColor.setStroke()
            let lines = UIBezierPath()
            lines.lineWidth = hairline
            for c in pane.cols.lowerBound...(pane.cols.upperBound + 1) where c == pane.cols.lowerBound || g.cols.size(c - 1) > 0 {
                let x = vp.x(c)
                lines.move(to: CGPoint(x: x, y: pane.clip.minY))
                lines.addLine(to: CGPoint(x: x, y: pane.clip.maxY))
            }
            for r in pane.rows.lowerBound...(pane.rows.upperBound + 1) where r == pane.rows.lowerBound || g.rows.size(r - 1) > 0 {
                let y = vp.y(r)
                lines.move(to: CGPoint(x: pane.clip.minX, y: y))
                lines.addLine(to: CGPoint(x: pane.clip.maxX, y: y))
            }
            lines.stroke()
        }

        // Merged blocks: clear the lines inside them.
        let merges = model.layout.merged.map(\.range).filter { intersects($0, pane) }
        UIColor.systemBackground.setFill()
        for m in merges { ctx.fill(vp.rect(m).insetBy(dx: hairline, dy: hairline)) }

        // Fills and data bars
        if let block {
            for (a, cell) in block.cells where inPane(a, pane) || merges.contains(where: { $0.anchor == a }) {
                let r = cellRect(a, vp: vp, merges: merges)
                if let bg = block.style(of: cell)?.bg, let color = UIColor(hex: bg) {
                    color.setFill()
                    ctx.fill(r)
                }
                if let bar = cell.bar { drawDataBar(bar, value: cell.n ?? 0, in: r, ctx: ctx) }
            }
        }

        // Selection tint (not over the active cell)
        let sel = model.selection
        if let part = clipped(sel, to: pane) {
            let path = UIBezierPath(rect: vp.rect(part))
            let active = model.mergedRange(containing: sel.anchor) ?? CellRange(sel.anchor)
            if let a = clipped(active, to: pane) { path.append(UIBezierPath(rect: vp.rect(a))) }
            path.usesEvenOddFillRule = true
            selectionFill.setFill()
            path.fill()
        }

        // Borders, text, icons
        if let block {
            for (a, cell) in block.cells where inPane(a, pane) || merges.contains(where: { $0.anchor == a }) {
                let r = cellRect(a, vp: vp, merges: merges)
                let style = block.style(of: cell)
                if let style { drawBorders(style, in: r, ctx: ctx) }
                if !cell.text.isEmpty, cell.hide != true {
                    drawText(cell, style: style, in: r, at: a, block: block, model: model, vp: vp, pane: pane, ctx: ctx)
                }
                if let icon = cell.icon { drawIcon(icon, in: r) }
            }
        }

        // Filter buttons
        for f in model.layout.data.filters where pane.rows.contains(f.headerRow) {
            for c in f.columns where pane.cols.contains(c) && g.cols.size(c) > 0 && g.rows.size(f.headerRow) > 0 {
                drawFilterButton(vp.filterButtonRect(CellAddress(row: f.headerRow, col: c)), active: f.isActive(c), ctx: ctx)
            }
        }

        // Pivot tables: a placeholder until they have fields, an outline around the active one.
        for spot in model.layout.pivots {
            let cells = spot.cells
            guard cells.maxRow >= pane.rows.lowerBound, cells.minRow <= pane.rows.upperBound,
                  cells.maxCol >= pane.cols.lowerBound, cells.minCol <= pane.cols.upperBound else { continue }
            let r = vp.rect(CellAddress(row: cells.minRow, col: cells.minCol)).union(vp.rect(CellAddress(row: cells.maxRow, col: cells.maxCol)))
            if spot.empty {
                drawPivotPlaceholder(spot.name, in: r.insetBy(dx: 2, dy: 2), ctx: ctx)
            } else if model.activePivot?.id == spot.id {
                let p = UIBezierPath(rect: r.insetBy(dx: -1, dy: -1))
                UIColor.systemGreen.withAlphaComponent(0.7).setStroke()
                p.lineWidth = 1.5
                p.stroke()
            }
        }

        // Find matches
        if !model.findHighlights.isEmpty {
            ctx.saveGState()
            for cell in model.findHighlights where pane.rows.contains(cell.row) && pane.cols.contains(cell.col) {
                let r = vp.rect(cell).insetBy(dx: 1.5, dy: 1.5)
                let p = UIBezierPath(roundedRect: r, cornerRadius: 3)
                UIColor.systemYellow.withAlphaComponent(0.28).setFill()
                p.fill()
                UIColor.systemOrange.withAlphaComponent(0.7).setStroke()
                p.lineWidth = 1
                p.stroke()
            }
            ctx.restoreGState()
        }

        // Circle Invalid Data
        if !model.invalidCells.isEmpty {
            ctx.saveGState()
            ctx.setStrokeColor(UIColor.systemRed.cgColor)
            ctx.setLineWidth(1.5)
            for cell in model.invalidCells where pane.rows.contains(cell.row) && pane.cols.contains(cell.col) {
                ctx.strokeEllipse(in: vp.rect(cell).insetBy(dx: -3, dy: -2))
            }
            ctx.restoreGState()
        }

        // A list's dropdown button beside the active cell
        let active = model.activeCell
        if model.draft == nil, pane.rows.contains(active.row), pane.cols.contains(active.col), model.hasListButton(active) {
            drawListButton(vp.listButtonRect(active), ctx: ctx)
        }

        // Formula references
        if model.draft != nil || model.activeInput.hasPrefix("=") {
            refColor.setStroke()
            for a in model.referencedCells where inPane(a, pane) {
                let p = UIBezierPath(rect: vp.rect(a).insetBy(dx: 1, dy: 1))
                p.lineWidth = 2
                p.setLineDash([4, 3], count: 2, phase: 0)
                p.stroke()
            }
        }

        // The selected chart's data
        if let r = model.chartRangeHighlight, let part = clipped(r, to: pane) {
            let rect = vp.rect(part).insetBy(dx: 1, dy: 1)
            UIColor.systemTeal.withAlphaComponent(0.08).setFill()
            ctx.fill(rect)
            let p = UIBezierPath(rect: rect)
            p.lineWidth = 2
            UIColor.systemTeal.setStroke()
            p.stroke()
        }

        // Cut marquee
        if let cut = model.cutMark, cut.sheet == model.sheet, let part = clipped(cut.range, to: pane) {
            let p = UIBezierPath(rect: vp.rect(part).insetBy(dx: 1, dy: 1))
            p.lineWidth = 2
            p.setLineDash([6, 4], count: 2, phase: 0)
            accent.setStroke()
            p.stroke()
        }

        // Selection outline, active cell and fill handle
        if let part = clipped(sel, to: pane) {
            accent.setStroke()
            let outline = UIBezierPath(rect: vp.rect(part).insetBy(dx: 1, dy: 1))
            outline.lineWidth = 2
            outline.stroke()
            if model.draft == nil, inPane(CellAddress(row: sel.maxRow, col: sel.maxCol), pane) {
                let handle = vp.fillHandleRect(for: sel)
                UIColor.systemBackground.setFill()
                ctx.fill(handle.insetBy(dx: -1, dy: -1))
                accent.setFill()
                ctx.fill(handle)
            }
        }
        if let preview = fillPreview, let part = clipped(preview, to: pane) {
            let p = UIBezierPath(rect: vp.rect(part).insetBy(dx: 1, dy: 1))
            p.lineWidth = 1.5
            p.setLineDash([4, 3], count: 2, phase: 0)
            UIColor.secondaryLabel.setStroke()
            p.stroke()
        }

        // Freeze dividers
        UIColor.separator.setFill()
        if g.frozenCols > 0, pane.cols.upperBound == g.frozenCols - 1 {
            ctx.fill(CGRect(x: vp.scrollLeft - 1, y: pane.clip.minY, width: 1.5, height: pane.clip.height))
        }
        if g.frozenRows > 0, pane.rows.upperBound == g.frozenRows - 1 {
            ctx.fill(CGRect(x: pane.clip.minX, y: vp.scrollTop - 1, width: pane.clip.width, height: 1.5))
        }
    }

    private func drawText(_ cell: RenderCell, style: RenderStyle?, in rect: CGRect, at a: CellAddress, block: RenderBlock,
                          model: WorkbookModel, vp: GridViewport, pane: GridViewport.Pane, ctx: CGContext) {
        let baseSize = CGFloat(model.layout.default_font_size)
        let size = 14 * CGFloat(style?.sz ?? model.layout.default_font_size) / max(baseSize, 1)
        let font = self.font(size: size, bold: style?.b ?? false, italic: style?.i ?? false)
        let hasFill = style?.bg != nil

        var color: UIColor = .label
        if let tc = cell.tc, let c = UIColor(hex: tc) {
            color = c
        } else if let fc = style?.fc, let c = UIColor(hex: fc), !(c.isBlack && !hasFill) {
            // Black text on no fill follows the system appearance, so it stays readable in dark mode.
            color = c
        } else if cell.k == .error {
            color = .systemRed
        } else if cell.isLink {
            color = .link
        } else if hasFill {
            color = .black
        }

        let para = NSMutableParagraphStyle()
        let wrap = style?.w ?? false
        para.lineBreakMode = wrap ? .byWordWrapping : .byClipping
        let horizontal = style?.h
        switch horizontal {
        case "center", "centercontinuous": para.alignment = .center
        case "right": para.alignment = .right
        case "left", "fill", "justify", "distributed": para.alignment = .left
        default:
            switch cell.k {
            case .number: para.alignment = .right
            case .boolean, .error: para.alignment = .center
            default: para.alignment = .left
            }
        }
        var attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color, .paragraphStyle: para]
        if style?.u == true || (cell.isLink && style?.fc == nil) { attrs[.underlineStyle] = NSUnderlineStyle.single.rawValue }
        if style?.x == true { attrs[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }

        let text = cell.text as NSString
        var textRect = rect.insetBy(dx: 6, dy: 0)
        if cell.icon != nil { textRect.origin.x += 18; textRect.size.width -= 18 }

        // Left-aligned text runs on over empty neighbours, as in other spreadsheets.
        if !wrap, para.alignment == .left, model.mergedRange(containing: a) == nil {
            let needed = text.size(withAttributes: attrs).width
            var c = a.col + 1
            while textRect.width < needed, c <= pane.cols.upperBound + 4, c < model.geometry.cols.count {
                let next = CellAddress(row: a.row, col: c)
                if let n = block.cells[next], !n.text.isEmpty { break }
                if model.mergedRange(containing: next) != nil { break }
                textRect.size.width += model.geometry.cols.size(c)
                c += 1
            }
        }

        let bounding = text.boundingRect(with: CGSize(width: textRect.width, height: wrap ? .greatestFiniteMagnitude : font.lineHeight),
                                         options: wrap ? [.usesLineFragmentOrigin] : [], attributes: attrs, context: nil)
        let height = min(ceil(bounding.height), rect.height)
        let y: CGFloat
        switch style?.v {
        case "top": y = rect.minY + 3
        case "center": y = rect.midY - height / 2
        default:
            // Bottom is the spreadsheet default; in rows of ordinary height, centred reads better.
            y = rect.height <= font.lineHeight * 2.2 ? rect.midY - height / 2 : rect.maxY - height - 4
        }
        ctx.saveGState()
        ctx.clip(to: textRect.insetBy(dx: -2, dy: 0).intersection(rect.union(textRect)))
        text.draw(with: CGRect(x: textRect.minX, y: y, width: textRect.width, height: rect.maxY - y),
                  options: wrap ? [.usesLineFragmentOrigin] : [.usesLineFragmentOrigin, .truncatesLastVisibleLine],
                  attributes: attrs, context: nil)
        ctx.restoreGState()
    }

    private func drawBorders(_ style: RenderStyle, in r: CGRect, ctx: CGContext) {
        func edge(_ b: RenderBorder?, _ from: CGPoint, _ to: CGPoint) {
            guard let b else { return }
            var color = UIColor(hex: b.c) ?? .label
            if color.isBlack { color = .label }
            let p = UIBezierPath()
            p.move(to: from)
            p.addLine(to: to)
            switch b.s {
            case "medium", "mediumdashed", "mediumdashdot", "mediumdashdotdot", "slantdashdot": p.lineWidth = 2
            case "thick": p.lineWidth = 3
            case "double": p.lineWidth = 3
            default: p.lineWidth = 1
            }
            if b.s.contains("dash") { p.setLineDash([5, 3], count: 2, phase: 0) }
            if b.s == "dotted" { p.setLineDash([1.5, 2], count: 2, phase: 0) }
            color.setStroke()
            p.stroke()
        }
        edge(style.bt, CGPoint(x: r.minX, y: r.minY), CGPoint(x: r.maxX, y: r.minY))
        edge(style.bb, CGPoint(x: r.minX, y: r.maxY), CGPoint(x: r.maxX, y: r.maxY))
        edge(style.bl, CGPoint(x: r.minX, y: r.minY), CGPoint(x: r.minX, y: r.maxY))
        edge(style.br, CGPoint(x: r.maxX, y: r.minY), CGPoint(x: r.maxX, y: r.maxY))
    }

    private func drawListButton(_ r: CGRect, ctx: CGContext) {
        let shape = UIBezierPath(roundedRect: r, cornerRadius: 3)
        UIColor.secondarySystemBackground.setFill()
        shape.fill()
        UIColor.separator.setStroke()
        shape.lineWidth = 1
        shape.stroke()
        let config = UIImage.SymbolConfiguration(pointSize: 10, weight: .bold)
        guard let image = UIImage(systemName: "chevron.down", withConfiguration: config)?
            .withTintColor(.label, renderingMode: .alwaysOriginal) else { return }
        image.draw(at: CGPoint(x: r.midX - image.size.width / 2, y: r.midY - image.size.height / 2))
    }

    private func drawFilterButton(_ r: CGRect, active: Bool, ctx: CGContext) {
        guard r.width >= 8 else { return }
        let shape = UIBezierPath(roundedRect: r, cornerRadius: 4)
        (active ? accent : UIColor.systemBackground.withAlphaComponent(0.92)).setFill()
        shape.fill()
        if !active {
            UIColor.separator.setStroke()
            shape.lineWidth = 1
            shape.stroke()
        }
        let config = UIImage.SymbolConfiguration(pointSize: r.height * 0.48, weight: .semibold)
        let symbol = active ? "line.3.horizontal.decrease" : "chevron.down"
        guard let image = UIImage(systemName: symbol, withConfiguration: config)?
            .withTintColor(active ? .white : .secondaryLabel, renderingMode: .alwaysOriginal) else { return }
        image.draw(at: CGPoint(x: r.midX - image.size.width / 2, y: r.midY - image.size.height / 2))
    }

    private func drawDataBar(_ bar: RenderCell.Bar, value: Double, in r: CGRect, ctx: CGContext) {
        let area = r.insetBy(dx: 3, dy: 5)
        let axisX = area.minX + area.width * CGFloat(bar.axis)
        let fraction = CGFloat(max(0, min(1, bar.v)))
        let negative = value < 0
        let width = negative ? (axisX - area.minX) * fraction : (area.maxX - axisX) * fraction
        let barRect = CGRect(x: negative ? axisX - width : axisX, y: area.minY, width: width, height: area.height)
        let color = UIColor(hex: negative ? bar.nc : bar.pc) ?? .systemBlue
        color.withAlphaComponent(bar.g ? 0.45 : 0.6).setFill()
        UIBezierPath(roundedRect: barRect, cornerRadius: 2).fill()
    }

    private func drawIcon(_ icon: RenderCell.Icon, in r: CGRect) {
        let symbol: String
        switch icon.name ?? "" {
        case "ArrowUp": symbol = "arrow.up"
        case "ArrowDown": symbol = "arrow.down"
        case "ArrowRight": symbol = "arrow.right"
        case "ArrowAngleUp": symbol = "arrow.up.right"
        case "ArrowAngleDown": symbol = "arrow.down.right"
        case "TriangleUp": symbol = "arrowtriangle.up"
        case "TriangleDown": symbol = "arrowtriangle.down"
        case "TriangleUpFilled": symbol = "arrowtriangle.up.fill"
        case "TriangleDownFilled": symbol = "arrowtriangle.down.fill"
        case "FlatRectangle": symbol = "minus"
        case "Rhombus": symbol = "diamond.fill"
        case "Flag": symbol = "flag.fill"
        case "Check": symbol = "checkmark"
        case "Cross": symbol = "xmark"
        case "Exclamation": symbol = "exclamationmark"
        case "Star": symbol = "star.fill"
        case "Heart": symbol = "heart.fill"
        case "ThumbsUp": symbol = "hand.thumbsup.fill"
        case "ThumbsDown": symbol = "hand.thumbsdown.fill"
        default: symbol = "circle.fill"
        }
        let config = UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold)
        guard let image = UIImage(systemName: symbol, withConfiguration: config)?
            .withTintColor(UIColor(hex: icon.c) ?? .label, renderingMode: .alwaysOriginal) else { return }
        image.draw(at: CGPoint(x: r.minX + 5, y: r.midY - image.size.height / 2))
    }

    // MARK: Headers

    private func drawHeaders(model: WorkbookModel, vp: GridViewport, in ctx: CGContext) {
        let g = model.geometry
        let sel = model.selection
        let headerFont = UIFont.systemFont(ofSize: 12, weight: .medium)
        let center = NSMutableParagraphStyle()
        center.alignment = .center
        let hairline = 1 / max(traitCollection.displayScale, 1)

        headerFill.setFill()
        ctx.fill(CGRect(x: 0, y: 0, width: bounds.width, height: vp.hy))
        ctx.fill(CGRect(x: 0, y: 0, width: vp.hx, height: bounds.height))

        let wholeColumns = model.selectionSpan == .columns, wholeRows = model.selectionSpan == .rows
        for cols in vp.visibleCols {
            ctx.saveGState()
            ctx.clip(to: CGRect(x: cols.lowerBound < g.frozenCols ? vp.hx : vp.scrollLeft, y: 0, width: bounds.width, height: vp.hy))
            for c in cols where g.cols.size(c) > 0 {
                let r = CGRect(x: vp.x(c), y: 0, width: g.cols.size(c), height: vp.hy)
                let on = c >= sel.minCol && c <= sel.maxCol
                if on {
                    accent.withAlphaComponent(wholeColumns ? 0.28 : 0.15).setFill()
                    ctx.fill(r)
                }
                (CellAddress.columnName(c) as NSString).draw(
                    in: r.insetBy(dx: 0, dy: (vp.hy - headerFont.lineHeight) / 2),
                    withAttributes: [.font: headerFont, .foregroundColor: on ? accent : UIColor.secondaryLabel, .paragraphStyle: center])
                UIColor.separator.withAlphaComponent(0.5).setFill()
                ctx.fill(CGRect(x: r.maxX - hairline, y: 6, width: hairline, height: vp.hy - 12))
                // Mark hidden columns with a double tick.
                if c + 1 < g.cols.count, g.cols.isHidden(c + 1) {
                    UIColor.secondaryLabel.setFill()
                    ctx.fill(CGRect(x: r.maxX - 2, y: 4, width: 1, height: vp.hy - 8))
                    ctx.fill(CGRect(x: r.maxX + 1, y: 4, width: 1, height: vp.hy - 8))
                }
            }
            ctx.restoreGState()
        }
        // Row numbers of filtered rows are tinted, as in other spreadsheets.
        let filtered = model.layout.data.filters.filter { !$0.active.isEmpty }.map(\.dataRows)
        for rows in vp.visibleRows {
            ctx.saveGState()
            ctx.clip(to: CGRect(x: 0, y: rows.lowerBound < g.frozenRows ? vp.hy : vp.scrollTop, width: vp.hx, height: bounds.height))
            for row in rows where g.rows.size(row) > 0 {
                let r = CGRect(x: 0, y: vp.y(row), width: vp.hx, height: g.rows.size(row))
                let on = row >= sel.minRow && row <= sel.maxRow
                if on {
                    accent.withAlphaComponent(wholeRows ? 0.28 : 0.15).setFill()
                    ctx.fill(r)
                }
                let isFiltered = filtered.contains { $0.contains(row) }
                ("\(row + 1)" as NSString).draw(
                    in: CGRect(x: 0, y: r.midY - headerFont.lineHeight / 2, width: vp.hx, height: headerFont.lineHeight),
                    withAttributes: [.font: isFiltered ? UIFont.systemFont(ofSize: 12, weight: .bold) : headerFont,
                                     .foregroundColor: on || isFiltered ? accent : UIColor.secondaryLabel, .paragraphStyle: center])
                if row + 1 < g.rows.count, g.rows.isHidden(row + 1) {
                    UIColor.secondaryLabel.setFill()
                    ctx.fill(CGRect(x: 4, y: r.maxY - 2, width: vp.hx - 8, height: 1))
                    ctx.fill(CGRect(x: 4, y: r.maxY + 1, width: vp.hx - 8, height: 1))
                }
            }
            ctx.restoreGState()
        }
        // Corner, and the header edges
        headerFill.setFill()
        ctx.fill(CGRect(x: 0, y: 0, width: vp.hx, height: vp.hy))
        UIColor.separator.setStroke()
        let edges = UIBezierPath()
        edges.lineWidth = hairline
        edges.move(to: CGPoint(x: 0, y: vp.hy)); edges.addLine(to: CGPoint(x: bounds.width, y: vp.hy))
        edges.move(to: CGPoint(x: vp.hx, y: 0)); edges.addLine(to: CGPoint(x: vp.hx, y: bounds.height))
        edges.stroke()
    }

    // MARK: Helpers

    private func font(size: CGFloat, bold: Bool, italic: Bool) -> UIFont {
        let key = FontKey(size: size, bold: bold, italic: italic)
        if let f = fonts[key] { return f }
        var f = UIFont.monospacedDigitSystemFont(ofSize: size, weight: bold ? .semibold : .regular)
        if italic, let d = f.fontDescriptor.withSymbolicTraits(f.fontDescriptor.symbolicTraits.union(.traitItalic)) {
            f = UIFont(descriptor: d, size: size)
        }
        fonts[key] = f
        return f
    }

    private func inPane(_ a: CellAddress, _ pane: GridViewport.Pane) -> Bool {
        pane.rows.contains(a.row) && pane.cols.contains(a.col)
    }

    private func intersects(_ r: CellRange, _ pane: GridViewport.Pane) -> Bool {
        r.maxRow >= pane.rows.lowerBound && r.minRow <= pane.rows.upperBound && r.maxCol >= pane.cols.lowerBound && r.minCol <= pane.cols.upperBound
    }

    private func clipped(_ r: CellRange, to pane: GridViewport.Pane) -> CellRange? {
        guard intersects(r, pane) else { return nil }
        return CellRange(anchor: CellAddress(row: max(r.minRow, pane.rows.lowerBound), col: max(r.minCol, pane.cols.lowerBound)),
                         focus: CellAddress(row: min(r.maxRow, pane.rows.upperBound), col: min(r.maxCol, pane.cols.upperBound)))
    }

    /// A cell's rect, or its whole merged block's if it anchors one.
    private func drawPivotPlaceholder(_ name: String, in r: CGRect, ctx: CGContext) {
        let p = UIBezierPath(roundedRect: r, cornerRadius: 6)
        UIColor.secondarySystemBackground.setFill()
        p.fill()
        UIColor.separator.setStroke()
        p.lineWidth = 1
        p.setLineDash([5, 4], count: 2, phase: 0)
        p.stroke()
        let para = NSMutableParagraphStyle()
        para.alignment = .center
        let title = NSAttributedString(string: name + "\n", attributes: [.font: UIFont.systemFont(ofSize: 15, weight: .semibold), .foregroundColor: UIColor.label, .paragraphStyle: para])
        let hint = NSAttributedString(string: "Pick fields in the inspector to build the report.", attributes: [.font: UIFont.systemFont(ofSize: 12), .foregroundColor: UIColor.secondaryLabel, .paragraphStyle: para])
        let text = NSMutableAttributedString(attributedString: title)
        text.append(hint)
        let box = r.insetBy(dx: 12, dy: 0)
        let size = text.boundingRect(with: CGSize(width: box.width, height: .greatestFiniteMagnitude), options: [.usesLineFragmentOrigin], context: nil).size
        text.draw(with: CGRect(x: box.minX, y: max(box.minY + 8, box.minY + min(80, (box.height - size.height) / 2)), width: box.width, height: size.height + 2),
                  options: [.usesLineFragmentOrigin], context: nil)
    }

    private func cellRect(_ a: CellAddress, vp: GridViewport, merges: [CellRange]) -> CGRect {
        if let m = merges.first(where: { $0.anchor == a }) { return vp.rect(m) }
        return vp.rect(a)
    }
}

extension UIColor {
    /// "#RRGGBB" (or "#RRGGBBAA"); nil for anything else.
    convenience init?(hex: String) {
        var s = hex.trimmingCharacters(in: .whitespaces)
        guard s.hasPrefix("#") else { return nil }
        s.removeFirst()
        guard s.count == 6 || s.count == 8, let v = UInt64(s, radix: 16) else { return nil }
        let rgba = s.count == 6 ? (v << 8) | 0xFF : v
        self.init(red: CGFloat((rgba >> 24) & 0xFF) / 255, green: CGFloat((rgba >> 16) & 0xFF) / 255,
                  blue: CGFloat((rgba >> 8) & 0xFF) / 255, alpha: CGFloat(rgba & 0xFF) / 255)
    }

    var hexString: String {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        getRed(&r, green: &g, blue: &b, alpha: &a)
        func byte(_ x: CGFloat) -> Int { Int((max(0, min(1, x)) * 255).rounded()) }
        return String(format: "#%02X%02X%02X", byte(r), byte(g), byte(b))
    }

    var isBlack: Bool {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        getRed(&r, green: &g, blue: &b, alpha: &a)
        return r < 0.08 && g < 0.08 && b < 0.08
    }
}
