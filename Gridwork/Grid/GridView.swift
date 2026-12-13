import SwiftUI
import UIKit

enum GridMetrics {
    static let rowHeight: CGFloat = 32
    static let colWidth: CGFloat = 118
    static let rowHeaderWidth: CGFloat = 48
    static let colHeaderHeight: CGFloat = 30
}

/// SwiftUI wrapper around the UIKit grid. The grid draws only the visible cells,
/// so it stays smooth regardless of sheet size.
struct GridView: UIViewRepresentable {
    let model: SheetModel

    func makeUIView(context: Context) -> GridScrollView {
        let v = GridScrollView()
        v.model = model
        return v
    }

    func updateUIView(_ v: GridScrollView, context: Context) {
        // Reading these registers observation, so SwiftUI calls us when they change.
        _ = model.revision
        _ = model.selection
        _ = model.draft
        _ = model.highlightNegatives
        v.sync(focusGridToken: model.focusGridToken)
    }
}

final class GridScrollView: UIScrollView, UIScrollViewDelegate {
    weak var model: SheetModel?
    private let canvas = GridCanvas()
    private var lastSelection: CellRange?
    private var lastFocusToken = -1
    private var lastReportedFrame: CGRect?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .systemBackground
        delegate = self
        alwaysBounceVertical = true
        alwaysBounceHorizontal = true
        addSubview(canvas)
        // One accessibility element for now (cells are drawn, not views). Per-cell
        // accessibility comes later via UIAccessibilityElement children.
        isAccessibilityElement = true
        accessibilityLabel = "Spreadsheet grid"
        accessibilityIdentifier = "editor.grid"

        let tap = UITapGestureRecognizer(target: self, action: #selector(handleTap(_:)))
        addGestureRecognizer(tap)

        let press = UILongPressGestureRecognizer(target: self, action: #selector(handleDragSelect(_:)))
        press.minimumPressDuration = 0.3
        addGestureRecognizer(press)

        // Click-and-drag with a trackpad or mouse selects a range instead of scrolling.
        let pointerDrag = UIPanGestureRecognizer(target: self, action: #selector(handleDragSelect(_:)))
        pointerDrag.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.indirectPointer.rawValue)]
        pointerDrag.allowedScrollTypesMask = []
        addGestureRecognizer(pointerDrag)

        NotificationCenter.default.addObserver(
            self, selector: #selector(keyboardFrameChanged(_:)),
            name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
        NotificationCenter.default.addObserver(
            self, selector: #selector(keyboardFrameChanged(_:)),
            name: UIResponder.keyboardWillHideNotification, object: nil)
    }

    /// Adds scroll room under a docked keyboard. The floating (minimised) keyboard
    /// and the hardware-keyboard bar are narrower than the window, so they are ignored.
    @objc private func keyboardFrameChanged(_ note: Notification) {
        guard let window else { return }
        var overlap: CGFloat = 0
        if note.name != UIResponder.keyboardWillHideNotification,
           let screenFrame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect {
            let kb = window.convert(screenFrame, from: window.screen.coordinateSpace)
            let docked = kb.width >= window.bounds.width * 0.9 && kb.height > 100
            if docked {
                let mine = convert(bounds, to: window)
                overlap = max(0, mine.maxY - kb.minY)
            }
        }
        contentInset.bottom = overlap
        verticalScrollIndicatorInsets.bottom = overlap
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var canBecomeFirstResponder: Bool { true }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let model else { return }
        let size = CGSize(
            width: GridMetrics.rowHeaderWidth + CGFloat(model.colCount) * GridMetrics.colWidth,
            height: GridMetrics.colHeaderHeight + CGFloat(model.rowCount) * GridMetrics.rowHeight)
        if contentSize != size { contentSize = size }
        // The canvas is always exactly the viewport; it draws with the scroll offset.
        canvas.frame = CGRect(origin: contentOffset, size: bounds.size)
        canvas.model = model
        canvas.offset = contentOffset
        canvas.setNeedsDisplay()
        reportSelectionFrame()
    }

    func sync(focusGridToken: Int) {
        guard let model else { return }
        canvas.setNeedsDisplay()
        if lastSelection != model.selection {
            lastSelection = model.selection
            scrollToVisible(model.selection.focus)
        }
        if focusGridToken != lastFocusToken {
            lastFocusToken = focusGridToken
            if window != nil { becomeFirstResponder() }
        }
        reportSelectionFrame()
    }

    // MARK: Geometry

    /// Cell rect in content coordinates.
    func contentRect(for a: CellAddress) -> CGRect {
        CGRect(x: GridMetrics.rowHeaderWidth + CGFloat(a.col) * GridMetrics.colWidth,
               y: GridMetrics.colHeaderHeight + CGFloat(a.row) * GridMetrics.rowHeight,
               width: GridMetrics.colWidth, height: GridMetrics.rowHeight)
    }

    private func scrollToVisible(_ a: CellAddress) {
        var r = contentRect(for: a)
        // Leave room for the frozen headers.
        r.origin.x -= GridMetrics.rowHeaderWidth
        r.origin.y -= GridMetrics.colHeaderHeight
        r.size.width += GridMetrics.rowHeaderWidth
        r.size.height += GridMetrics.colHeaderHeight
        scrollRectToVisible(r, animated: false)
    }

    private func reportSelectionFrame() {
        guard let model else { return }
        let s = model.selection
        let topLeft = contentRect(for: CellAddress(row: s.minRow, col: s.minCol))
        let bottomRight = contentRect(for: CellAddress(row: s.maxRow, col: s.maxCol))
        let frame = topLeft.union(bottomRight).offsetBy(dx: -contentOffset.x, dy: -contentOffset.y)
        let visible = frame.intersects(bounds.offsetBy(dx: -bounds.minX, dy: -bounds.minY))
        let report: CGRect? = visible ? frame : nil
        let viewport = bounds.size
        guard report != lastReportedFrame || model.gridViewportSize != viewport else { return }
        lastReportedFrame = report
        // Defer: this can run during a SwiftUI update, which must not change state.
        DispatchQueue.main.async { [weak model] in
            model?.selectionFrameInGrid = report
            model?.gridViewportSize = viewport
        }
    }

    /// Converts a point in content coordinates to a cell; nil on the headers.
    private func cell(at p: CGPoint) -> CellAddress? {
        guard let model else { return nil }
        let x = p.x - GridMetrics.rowHeaderWidth, y = p.y - GridMetrics.colHeaderHeight
        let col = Int(floor(x / GridMetrics.colWidth)), row = Int(floor(y / GridMetrics.rowHeight))
        guard row >= 0, col >= 0, row < model.rowCount, col < model.colCount else { return nil }
        return CellAddress(row: row, col: col)
    }

    // MARK: Gestures

    @objc private func handleTap(_ g: UITapGestureRecognizer) {
        guard let model else { return }
        let p = g.location(in: self)
        let inViewport = CGPoint(x: p.x - contentOffset.x, y: p.y - contentOffset.y)
        if inViewport.y < GridMetrics.colHeaderHeight, inViewport.x > GridMetrics.rowHeaderWidth,
           let c = cell(at: CGPoint(x: p.x, y: contentOffset.y + GridMetrics.colHeaderHeight + 1)) {
            model.selectColumn(c.col)
        } else if inViewport.x < GridMetrics.rowHeaderWidth, inViewport.y > GridMetrics.colHeaderHeight,
                  let c = cell(at: CGPoint(x: contentOffset.x + GridMetrics.rowHeaderWidth + 1, y: p.y)) {
            model.selectRow(c.row)
        } else if let c = cell(at: p) {
            if model.draft != nil, model.editingText.hasPrefix("=") {
                // While writing a formula, tapping a cell inserts its reference.
                model.draft = model.editingText + c.name
                return
            }
            model.select(c, extend: g.modifierFlags.contains(.shift))
        }
        becomeFirstResponder()
    }

    @objc private func handleDragSelect(_ g: UIGestureRecognizer) {
        guard let model, let c = cell(at: g.location(in: self)) else { return }
        switch g.state {
        case .began:
            if g is UIPanGestureRecognizer {
                model.select(c)
            } else {
                model.select(c, extend: true)
            }
            becomeFirstResponder()
        case .changed:
            model.select(c, extend: true)
        default:
            break
        }
    }

    // MARK: Hardware keyboard

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        guard let model, let key = presses.first?.key else { return super.pressesBegan(presses, with: event) }
        let shift = key.modifierFlags.contains(.shift)
        if key.modifierFlags.contains(.command) || key.modifierFlags.contains(.control) {
            return super.pressesBegan(presses, with: event)
        }
        switch key.keyCode {
        case .keyboardUpArrow: model.move(rows: -1, cols: 0, extend: shift)
        case .keyboardDownArrow: model.move(rows: 1, cols: 0, extend: shift)
        case .keyboardLeftArrow: model.move(rows: 0, cols: -1, extend: shift)
        case .keyboardRightArrow: model.move(rows: 0, cols: 1, extend: shift)
        case .keyboardReturnOrEnter: model.move(rows: shift ? -1 : 1, cols: 0, extend: false)
        case .keyboardTab: model.move(rows: 0, cols: shift ? -1 : 1, extend: false)
        case .keyboardDeleteOrBackspace, .keyboardDeleteForward: model.clearSelection()
        case .keyboardEscape: break
        default:
            let chars = key.characters
            if let scalar = chars.unicodeScalars.first, chars.count == 1,
               !CharacterSet.controlCharacters.contains(scalar), scalar.value < 0xF700 {
                model.beginEditing(with: chars)
            } else {
                super.pressesBegan(presses, with: event)
            }
        }
    }
}

/// Draws the visible part of the sheet, including the frozen row and column headers.
final class GridCanvas: UIView {
    weak var model: SheetModel?
    var offset: CGPoint = .zero

    private let accent = UIColor.systemBlue
    private let refColor = UIColor.systemOrange
    private let lineColor = UIColor.separator.withAlphaComponent(0.35)
    private let headerFill = UIColor.secondarySystemBackground
    private let selectionFill = UIColor.systemBlue.withAlphaComponent(0.10)

    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = true
        isUserInteractionEnabled = false
        contentMode = .redraw
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func draw(_ rect: CGRect) {
        guard let model, let ctx = UIGraphicsGetCurrentContext() else { return }
        let rh = GridMetrics.rowHeight, cw = GridMetrics.colWidth
        let hx = GridMetrics.rowHeaderWidth, hy = GridMetrics.colHeaderHeight

        UIColor.systemBackground.setFill()
        ctx.fill(bounds)

        let firstCol = max(0, Int(offset.x / cw))
        let lastCol = min(model.colCount - 1, Int((offset.x + bounds.width - hx) / cw))
        let firstRow = max(0, Int(offset.y / rh))
        let lastRow = min(model.rowCount - 1, Int((offset.y + bounds.height - hy) / rh))
        guard firstCol <= lastCol, firstRow <= lastRow else { return }

        func cellRect(_ r: Int, _ c: Int) -> CGRect {
            CGRect(x: hx + CGFloat(c) * cw - offset.x, y: hy + CGFloat(r) * rh - offset.y, width: cw, height: rh)
        }

        let sel = model.selection
        let refs = model.draft != nil || model.activeInput.hasPrefix("=") ? model.referencedCells : []
        let regular = UIFont.monospacedDigitSystemFont(ofSize: 14, weight: .regular)
        let boldFont = UIFont.monospacedDigitSystemFont(ofSize: 14, weight: .semibold)

        // Cells
        for r in firstRow...lastRow {
            for c in firstCol...lastCol {
                let a = CellAddress(row: r, col: c)
                let rect = cellRect(r, c)
                if sel.contains(a) && a != sel.anchor {
                    selectionFill.setFill()
                    ctx.fill(rect)
                }
                let value = model.engine.value(at: a)
                guard value != .empty else { continue }
                var color = UIColor.label
                if case .error = value { color = .systemRed }
                if let d = value.number, d < 0, model.highlightNegatives { color = .systemRed }
                let para = NSMutableParagraphStyle()
                para.lineBreakMode = .byTruncatingTail
                para.alignment = value.number != nil ? .right : .left
                let attrs: [NSAttributedString.Key: Any] = [
                    .font: model.bold.contains(a) ? boldFont : regular,
                    .foregroundColor: color,
                    .paragraphStyle: para,
                ]
                let text = ValueFormatter.string(value, format: model.format(at: a)) as NSString
                let lineHeight = regular.lineHeight
                text.draw(in: rect.insetBy(dx: 10, dy: (rh - lineHeight) / 2), withAttributes: attrs)
            }
        }

        // Grid lines
        lineColor.setStroke()
        let lines = UIBezierPath()
        lines.lineWidth = 1 / max(traitCollection.displayScale, 1)
        for c in firstCol...(lastCol + 1) {
            let x = hx + CGFloat(c) * cw - offset.x
            lines.move(to: CGPoint(x: x, y: hy))
            lines.addLine(to: CGPoint(x: x, y: bounds.height))
        }
        for r in firstRow...(lastRow + 1) {
            let y = hy + CGFloat(r) * rh - offset.y
            lines.move(to: CGPoint(x: hx, y: y))
            lines.addLine(to: CGPoint(x: bounds.width, y: y))
        }
        lines.stroke()

        // Formula references
        if !refs.isEmpty {
            refColor.setStroke()
            for a in refs where a.row >= firstRow && a.row <= lastRow && a.col >= firstCol && a.col <= lastCol {
                let p = UIBezierPath(rect: cellRect(a.row, a.col).insetBy(dx: 1, dy: 1))
                p.lineWidth = 2
                p.setLineDash([4, 3], count: 2, phase: 0)
                p.stroke()
            }
        }

        // Selection outline and active cell
        let selRect = cellRect(sel.minRow, sel.minCol).union(cellRect(sel.maxRow, sel.maxCol))
        accent.setStroke()
        let outline = UIBezierPath(rect: selRect.insetBy(dx: 1, dy: 1))
        outline.lineWidth = 2
        outline.stroke()
        if !sel.isSingleCell {
            let active = UIBezierPath(rect: cellRect(sel.anchor.row, sel.anchor.col).insetBy(dx: 2, dy: 2))
            active.lineWidth = 1
            active.stroke()
        }

        // Frozen headers
        headerFill.setFill()
        ctx.fill(CGRect(x: 0, y: 0, width: bounds.width, height: hy))
        ctx.fill(CGRect(x: 0, y: 0, width: hx, height: bounds.height))
        let headerFont = UIFont.systemFont(ofSize: 12, weight: .medium)
        let center = NSMutableParagraphStyle()
        center.alignment = .center
        for c in firstCol...lastCol {
            var r = cellRect(0, c)
            r.origin.y = 0
            r.size.height = hy
            guard r.maxX > hx else { continue }
            let on = c >= sel.minCol && c <= sel.maxCol
            if on {
                accent.withAlphaComponent(0.15).setFill()
                ctx.fill(r)
            }
            (CellAddress.columnName(c) as NSString).draw(
                in: r.insetBy(dx: 0, dy: (hy - headerFont.lineHeight) / 2),
                withAttributes: [.font: headerFont, .foregroundColor: on ? accent : UIColor.secondaryLabel, .paragraphStyle: center])
        }
        for row in firstRow...lastRow {
            var r = cellRect(row, 0)
            r.origin.x = 0
            r.size.width = hx
            guard r.maxY > hy else { continue }
            let on = row >= sel.minRow && row <= sel.maxRow
            if on {
                accent.withAlphaComponent(0.15).setFill()
                ctx.fill(r)
            }
            ("\(row + 1)" as NSString).draw(
                in: r.insetBy(dx: 0, dy: (rh - headerFont.lineHeight) / 2),
                withAttributes: [.font: headerFont, .foregroundColor: on ? accent : UIColor.secondaryLabel, .paragraphStyle: center])
        }
        // Repaint the corner over any header label that slid under it.
        headerFill.setFill()
        ctx.fill(CGRect(x: 0, y: 0, width: hx, height: hy))
        UIColor.separator.setStroke()
        let edges = UIBezierPath()
        edges.lineWidth = 1 / max(traitCollection.displayScale, 1)
        edges.move(to: CGPoint(x: 0, y: hy)); edges.addLine(to: CGPoint(x: bounds.width, y: hy))
        edges.move(to: CGPoint(x: hx, y: 0)); edges.addLine(to: CGPoint(x: hx, y: bounds.height))
        edges.stroke()
    }
}
