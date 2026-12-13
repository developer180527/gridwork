import SwiftUI
import UIKit

/// SwiftUI wrapper around the UIKit grid. The grid draws only the visible cells,
/// so it stays smooth regardless of sheet size.
struct GridView: UIViewRepresentable {
    let model: WorkbookModel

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
        _ = model.geometry
        _ = model.sheet
        _ = model.cutMark
        _ = model.layout
        _ = model.selectedChartID
        _ = model.chartToReveal
        _ = model.findHighlights
        v.sync(focusGridToken: model.focusGridToken)
    }
}

final class GridScrollView: UIScrollView, UIScrollViewDelegate, UIContextMenuInteractionDelegate, UIEditMenuInteractionDelegate {
    weak var model: WorkbookModel?
    private let canvas = GridCanvas()
    private var lastSelection: CellRange?
    private var lastSheet = -1
    private var lastFocusToken = -1
    private var lastReportedFrame: CGRect?
    /// A cell to bring into view once the grid has a size.
    private var pendingScroll: (cell: CellAddress, horizontal: Bool, vertical: Bool)?

    private var longPress: UILongPressGestureRecognizer!
    private var pointerDrag: UIPanGestureRecognizer!
    private var fillDrag: UIPanGestureRecognizer!
    private var resizeDrag: UIPanGestureRecognizer!
    private var editMenu: UIEditMenuInteraction!
    private var chartDrag: UIPanGestureRecognizer!

    /// Charts float in a layer clipped to the scrolling cells, above the canvas.
    private let chartLayer = UIView()
    private var chartHosts: [Int: UIHostingController<ChartCard>] = [:]
    /// A chart being moved or resized: its frame at the start, in sheet coordinates.
    private var chartDragState: (id: Int, start: CGRect, resize: Bool)?
    private var chartPreview: (id: Int, frame: CGRect)?
    /// The chart card draws inside this margin (room for its shadow and handle).
    private let chartMargin: CGFloat = 8

    /// What a selection drag selects, decided when it starts.
    private enum DragKind { case cells, columns, rows }
    private var dragKind = DragKind.cells
    private var resizing: (edge: GridViewport.Edge, start: CGFloat, startPoint: CGPoint)?
    private var lastTap: (cell: CellAddress, time: TimeInterval)?
    private var lastChartTap: TimeInterval?
    private var menuRect: CGRect = .zero
    private lazy var engineUndo = EngineUndoManager()

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .systemBackground
        delegate = self
        alwaysBounceVertical = true
        alwaysBounceHorizontal = true
        addSubview(canvas)
        chartLayer.clipsToBounds = true
        chartLayer.isUserInteractionEnabled = false
        addSubview(chartLayer)
        // One accessibility element for now (cells are drawn, not views). Per-cell
        // accessibility comes later via UIAccessibilityElement children.
        isAccessibilityElement = true
        accessibilityLabel = "Spreadsheet grid"
        accessibilityIdentifier = "editor.grid"

        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(handleTap(_:))))

        longPress = UILongPressGestureRecognizer(target: self, action: #selector(handleDragSelect(_:)))
        longPress.minimumPressDuration = 0.3
        addGestureRecognizer(longPress)

        // Click-and-drag with a trackpad or mouse selects a range instead of scrolling.
        pointerDrag = UIPanGestureRecognizer(target: self, action: #selector(handleDragSelect(_:)))
        pointerDrag.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.indirectPointer.rawValue)]
        pointerDrag.allowedScrollTypesMask = []
        addGestureRecognizer(pointerDrag)

        // Dragging the selection's corner square extends it with autofill.
        fillDrag = UIPanGestureRecognizer(target: self, action: #selector(handleFillDrag(_:)))
        fillDrag.allowedScrollTypesMask = []
        addGestureRecognizer(fillDrag)

        // Dragging a header edge resizes the column or row.
        resizeDrag = UIPanGestureRecognizer(target: self, action: #selector(handleResize(_:)))
        resizeDrag.allowedScrollTypesMask = []
        addGestureRecognizer(resizeDrag)

        // Dragging a selected chart moves it; dragging its corner handle resizes it.
        chartDrag = UIPanGestureRecognizer(target: self, action: #selector(handleChartDrag(_:)))
        chartDrag.allowedScrollTypesMask = []
        addGestureRecognizer(chartDrag)

        addInteraction(UIContextMenuInteraction(delegate: self))
        editMenu = UIEditMenuInteraction(delegate: self)
        addInteraction(editMenu)
        addInteraction(UIPointerInteraction(delegate: self))

        NotificationCenter.default.addObserver(
            self, selector: #selector(keyboardFrameChanged(_:)),
            name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
        NotificationCenter.default.addObserver(
            self, selector: #selector(keyboardFrameChanged(_:)),
            name: UIResponder.keyboardWillHideNotification, object: nil)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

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

    override var canBecomeFirstResponder: Bool { true }

    override var undoManager: UndoManager? {
        engineUndo.model = model
        return engineUndo
    }

    var viewport: GridViewport? {
        guard let model else { return nil }
        return GridViewport(geometry: model.geometry, offset: contentOffset, size: bounds.size)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let model else { return }
        let g = model.geometry
        let size = CGSize(width: GridMetrics.rowHeaderWidth + g.cols.total, height: GridMetrics.colHeaderHeight + g.rows.total)
        if contentSize != size { contentSize = size }
        // The canvas is always exactly the viewport; it draws with the scroll offset.
        canvas.frame = CGRect(origin: contentOffset, size: bounds.size)
        canvas.model = model
        canvas.offset = contentOffset
        canvas.setNeedsDisplay()
        layoutCharts()
        if let target = pendingScroll, bounds.width > 0, bounds.height > 0 {
            pendingScroll = nil
            scrollToVisible(target.cell, horizontal: target.horizontal, vertical: target.vertical)
        }
        reportSelectionFrame()
    }

    func sync(focusGridToken: Int) {
        guard let model else { return }
        setNeedsLayout()
        canvas.setNeedsDisplay()
        if model.sheet != lastSheet {
            lastSheet = model.sheet
            layoutIfNeeded()
            setContentOffset(CGPoint(x: -contentInset.left, y: -contentInset.top), animated: false)
        }
        if lastSelection != model.selection {
            lastSelection = model.selection
            layoutIfNeeded()
            // Whole columns scroll only sideways, whole rows only up and down.
            scrollToVisible(model.selection.focus, horizontal: model.selectionSpan != .rows, vertical: model.selectionSpan != .columns)
        }
        if let id = model.chartToReveal, let spec = model.chartsOnSheet.first(where: { $0.id == id }) {
            layoutIfNeeded()
            revealChart(spec)
            DispatchQueue.main.async { [weak model] in model?.chartToReveal = nil }
        }
        if focusGridToken != lastFocusToken {
            lastFocusToken = focusGridToken
            if window != nil { becomeFirstResponder() }
        }
        reportSelectionFrame()
    }

    // MARK: Geometry

    private func scrollToVisible(_ a: CellAddress, horizontal: Bool = true, vertical: Bool = true) {
        guard let model, let vp = viewport else { return }
        // Before the first layout there is no viewport to scroll within.
        guard bounds.width > vp.scrollLeft, bounds.height > vp.scrollTop else {
            pendingScroll = (a, horizontal, vertical)
            return
        }
        let g = model.geometry
        var off = contentOffset
        let viewW = bounds.width - contentInset.right - vp.hx
        let viewH = bounds.height - contentInset.bottom - vp.hy
        if horizontal, a.col >= g.frozenCols {
            let left = g.cols.start(a.col) - g.frozenWidth
            let right = g.cols.end(a.col) - viewW
            if off.x > left { off.x = left } else if off.x < right { off.x = min(left, right) }
        }
        if vertical, a.row >= g.frozenRows {
            let top = g.rows.start(a.row) - g.frozenHeight
            let bottom = g.rows.end(a.row) - viewH
            if off.y > top { off.y = top } else if off.y < bottom { off.y = min(top, bottom) }
        }
        off.x = max(0, min(off.x, contentSize.width - bounds.width + contentInset.right))
        off.y = max(0, min(off.y, contentSize.height - bounds.height + contentInset.bottom))
        if off != contentOffset { setContentOffset(off, animated: false) }
    }

    private func reportSelectionFrame() {
        guard let model, let vp = viewport else { return }
        let frame = vp.rect(model.selection)
        let visible = frame.intersects(CGRect(origin: .zero, size: bounds.size))
        let report: CGRect? = visible ? frame : nil
        let size = bounds.size
        guard report != lastReportedFrame || model.gridViewportSize != size else { return }
        lastReportedFrame = report
        // Defer: this can run during a SwiftUI update, which must not change state.
        DispatchQueue.main.async { [weak model] in
            model?.selectionFrameInGrid = report
            model?.gridViewportSize = size
        }
    }

    // MARK: Charts

    /// A chart's frame in canvas coordinates. Charts live with the scrolling cells.
    private func canvasFrame(_ spec: ChartSpec) -> CGRect? {
        guard let model else { return nil }
        let f = chartPreview?.id == spec.id ? chartPreview!.frame : model.chartFrame(spec)
        return f.offsetBy(dx: GridMetrics.rowHeaderWidth - contentOffset.x, dy: GridMetrics.colHeaderHeight - contentOffset.y)
    }

    /// Scrolls so the chart is in view, as much of it as fits.
    private func revealChart(_ spec: ChartSpec) {
        guard let model, let vp = viewport, bounds.width > vp.scrollLeft else { return }
        let f = model.chartFrame(spec).insetBy(dx: -chartMargin * 2, dy: -chartMargin * 2)
        let g = model.geometry
        let viewW = bounds.width - contentInset.right - vp.scrollLeft
        let viewH = bounds.height - contentInset.bottom - vp.scrollTop
        var off = contentOffset
        // Visible sheet x-range is [offset.x + frozenWidth, offset.x + frozenWidth + viewW].
        if f.maxX - g.frozenWidth > off.x + viewW { off.x = min(f.minX - g.frozenWidth, f.maxX - g.frozenWidth - viewW) }
        if f.minX - g.frozenWidth < off.x { off.x = f.minX - g.frozenWidth }
        if f.maxY - g.frozenHeight > off.y + viewH { off.y = min(f.minY - g.frozenHeight, f.maxY - g.frozenHeight - viewH) }
        if f.minY - g.frozenHeight < off.y { off.y = f.minY - g.frozenHeight }
        off.x = max(0, min(off.x, contentSize.width - bounds.width + contentInset.right))
        off.y = max(0, min(off.y, contentSize.height - bounds.height + contentInset.bottom))
        if off != contentOffset { setContentOffset(off, animated: true) }
    }

    private func layoutCharts() {
        guard let model, let vp = viewport else { return }
        let pane = CGPoint(x: vp.scrollLeft, y: vp.scrollTop)
        chartLayer.frame = CGRect(x: contentOffset.x + pane.x, y: contentOffset.y + pane.y,
                                  width: max(0, bounds.width - pane.x), height: max(0, bounds.height - pane.y))
        let specs = model.chartsOnSheet
        let ids = Set(specs.map(\.id))
        for (id, host) in chartHosts where !ids.contains(id) {
            host.view.removeFromSuperview()
            chartHosts[id] = nil
        }
        for spec in specs {
            let host = chartHosts[spec.id] ?? {
                let h = UIHostingController(rootView: ChartCard(model: model, id: spec.id))
                h.view.backgroundColor = .clear
                h.view.isUserInteractionEnabled = false
                h.sizingOptions = []
                chartLayer.addSubview(h.view)
                chartHosts[spec.id] = h
                return h
            }()
            guard let f = canvasFrame(spec) else { continue }
            host.view.frame = f.offsetBy(dx: -pane.x, dy: -pane.y).insetBy(dx: -chartMargin, dy: -chartMargin)
            if spec.id == model.selectedChartID { chartLayer.bringSubviewToFront(host.view) }
        }
    }

    /// The topmost chart under a canvas point, if the point is over the scrolling cells.
    private func chart(at p: CGPoint) -> ChartSpec? {
        guard let model, let vp = viewport, p.x >= vp.scrollLeft, p.y >= vp.scrollTop else { return nil }
        let specs = model.chartsOnSheet
        if let sel = model.selectedChart,
           let f = canvasFrame(sel), f.insetBy(dx: -14, dy: -14).contains(p) { return sel }
        return specs.reversed().first { canvasFrame($0)?.contains(p) ?? false }
    }

    private func isOnChartHandle(_ p: CGPoint) -> Bool {
        guard let spec = model?.selectedChart, let f = canvasFrame(spec) else { return false }
        return CGRect(x: f.maxX - 22, y: f.maxY - 22, width: 44, height: 44).contains(p)
    }

    @objc private func handleChartDrag(_ g: UIPanGestureRecognizer) {
        guard let model else { return }
        switch g.state {
        case .began:
            guard let spec = model.selectedChart else { return }
            chartDragState = (spec.id, model.chartFrame(spec), isOnChartHandle(g.location(in: canvas)))
        case .changed:
            guard let s = chartDragState else { return }
            let t = g.translation(in: canvas)
            var f = s.start
            if s.resize {
                f.size = CGSize(width: max(160, f.width + t.x), height: max(120, f.height + t.y))
            } else {
                f.origin = CGPoint(x: max(0, f.minX + t.x), y: max(0, f.minY + t.y))
            }
            chartPreview = (s.id, f)
            layoutCharts()
        case .ended:
            if let preview = chartPreview { model.setChartFrame(preview.id, preview.frame) }
            chartPreview = nil
            chartDragState = nil
        default:
            chartPreview = nil
            chartDragState = nil
            layoutCharts()
        }
    }

    /// The filter button under a point, with its frame.
    private func filterButton(at p: CGPoint, vp: GridViewport) -> (CellAddress, CGRect)? {
        guard let model, p.x > vp.hx, p.y > vp.hy, let hit = vp.cell(at: p) else { return nil }
        guard let f = model.layout.data.filters.first(where: { $0.headerRow == hit.row && $0.columns.contains(hit.col) }) else { return nil }
        let frame = vp.filterButtonRect(CellAddress(row: f.headerRow, col: hit.col))
        // A little extra room for fingers.
        return frame.insetBy(dx: -6, dy: -6).contains(p) ? (CellAddress(row: f.headerRow, col: hit.col), frame) : nil
    }

    private func isOnFillHandle(_ p: CGPoint) -> Bool {
        guard let model, let vp = viewport, model.draft == nil else { return false }
        return vp.fillHandleRect(for: model.selection).insetBy(dx: -10, dy: -10).contains(p)
    }

    // MARK: Gestures

    override func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
        let p = g.location(in: canvas)
        let hitChart = chart(at: p)
        let onSelectedChart = hitChart != nil && hitChart?.id == model?.selectedChartID
        let onHandle = hitChart == nil && isOnFillHandle(p)
        let onEdge = viewport?.headerEdge(at: p) != nil
        switch g {
        case chartDrag: return onSelectedChart
        case fillDrag: return onHandle
        case resizeDrag: return onEdge
        case longPress: return hitChart == nil && !onHandle && viewport?.cell(at: p) != nil
        case pointerDrag: return hitChart == nil && !onHandle && !onEdge && super.gestureRecognizerShouldBegin(g)
        case panGestureRecognizer: return !onSelectedChart && !onHandle && !onEdge && super.gestureRecognizerShouldBegin(g)
        default: return super.gestureRecognizerShouldBegin(g)
        }
    }

    @objc private func handleTap(_ g: UITapGestureRecognizer) {
        guard let model, let vp = viewport else { return }
        let p = g.location(in: canvas)
        let shift = g.modifierFlags.contains(.shift)
        if let spec = chart(at: p), model.draft == nil {
            let now = ProcessInfo.processInfo.systemUptime
            let isDoubleTap = model.selectedChartID == spec.id && (lastChartTap.map { now - $0 < 0.35 } ?? false)
            lastChartTap = now
            model.selectChart(spec.id)
            if isDoubleTap { model.isInspectorOpen = true }
            becomeFirstResponder()
            return
        }
        if model.selectedChartID != nil { model.selectChart(nil) }
        if model.draft == nil, let (cell, frame) = filterButton(at: p, vp: vp) {
            model.openFilterMenu(cell, anchor: frame)
            return
        }
        if model.draft == nil, model.hasListButton(model.activeCell) {
            let frame = vp.listButtonRect(model.activeCell)
            if frame.insetBy(dx: -6, dy: -4).contains(p) {
                model.openValidationList(model.activeCell, anchor: frame)
                return
            }
        }
        if p.y < vp.hy && p.x < vp.hx {
            model.selectAll()
        } else if p.y < vp.hy {
            model.selectColumn(vp.col(atX: p.x), extend: shift)
        } else if p.x < vp.hx {
            model.selectRow(vp.row(atY: p.y), extend: shift)
        } else if let c = vp.cell(at: p) {
            if model.draft != nil, model.editingText.hasPrefix("=") {
                // While writing a formula, tapping a cell inserts its reference.
                model.draft = model.editingText + c.name
                return
            }
            let wasSelected = model.selection.contains(c)
            let now = ProcessInfo.processInfo.systemUptime
            let isDoubleTap = lastTap.map { $0.cell == c && now - $0.time < 0.35 } ?? false
            lastTap = (c, now)
            model.select(c, extend: shift)
            if g.modifierFlags.contains(.command), model.activeLink != nil {
                model.openLink()
            } else if isDoubleTap {
                model.beginEditingActiveCell()
                return
            } else if wasSelected && !shift {
                #if !targetEnvironment(macCatalyst)
                // Tapping the selection again shows the edit menu, as in other iPad apps.
                editMenu.presentEditMenu(with: UIEditMenuConfiguration(identifier: nil, sourcePoint: g.location(in: self)))
                #endif
            }
        }
        becomeFirstResponder()
    }

    @objc private func handleDragSelect(_ g: UIGestureRecognizer) {
        guard let model, let vp = viewport else { return }
        let p = g.location(in: canvas)
        switch g.state {
        case .began:
            if g is UIPanGestureRecognizer {
                // A mouse drag: start where it was pressed.
                let start = (g as! UIPanGestureRecognizer).translation(in: canvas)
                let origin = CGPoint(x: p.x - start.x, y: p.y - start.y)
                if origin.y < vp.hy && origin.x > vp.hx {
                    dragKind = .columns
                    model.selectColumn(vp.col(atX: origin.x))
                } else if origin.x < vp.hx && origin.y > vp.hy {
                    dragKind = .rows
                    model.selectRow(vp.row(atY: origin.y))
                } else {
                    dragKind = .cells
                    model.select(vp.nearestCell(to: origin))
                }
            } else {
                dragKind = .cells
                model.select(vp.nearestCell(to: p), extend: true)
            }
            becomeFirstResponder()
            fallthrough
        case .changed:
            switch dragKind {
            case .cells: model.select(vp.nearestCell(to: p), extend: true)
            case .columns: model.selectColumn(vp.col(atX: max(p.x, vp.hx)), extend: true)
            case .rows: model.selectRow(vp.row(atY: max(p.y, vp.hy)), extend: true)
            }
        default:
            break
        }
    }

    @objc private func handleFillDrag(_ g: UIPanGestureRecognizer) {
        guard let model, let vp = viewport else { return }
        let target = vp.nearestCell(to: g.location(in: canvas))
        switch g.state {
        case .began, .changed:
            canvas.fillPreview = model.autofillPreview(to: target)
            canvas.setNeedsDisplay()
        case .ended:
            canvas.fillPreview = nil
            model.autofill(to: target)
        default:
            canvas.fillPreview = nil
            canvas.setNeedsDisplay()
        }
    }

    @objc private func handleResize(_ g: UIPanGestureRecognizer) {
        guard let model, let vp = viewport else { return }
        let p = g.location(in: canvas)
        switch g.state {
        case .began:
            guard let edge = vp.headerEdge(at: p) else { return }
            let start: CGFloat
            switch edge {
            case .column(let c): start = model.geometry.cols.size(c)
            case .row(let r): start = model.geometry.rows.size(r)
            }
            resizing = (edge, start, p)
        case .changed:
            guard let r = resizing else { return }
            switch r.edge {
            case .column(let c): model.previewColumnWidth(r.start + p.x - r.startPoint.x, column: c)
            case .row(let row): model.previewRowHeight(r.start + p.y - r.startPoint.y, row: row)
            }
        case .ended:
            guard let r = resizing else { return }
            resizing = nil
            switch r.edge {
            case .column(let c): model.setColumnWidth(r.start + p.x - r.startPoint.x, columns: model.columnsForResize(c))
            case .row(let row): model.setRowHeight(r.start + p.y - r.startPoint.y, rows: model.rowsForResize(row))
            }
        default:
            resizing = nil
            model.perform("history") // drops the preview by re-reading the layout
        }
    }

    // MARK: Menus

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
        guard let model, let vp = viewport, model.draft == nil else { return nil }
        // A touch-and-hold on cells extends the selection instead.
        if longPress.state == .began || longPress.state == .changed { return nil }
        let p = convert(location, to: canvas)
        let menu: UIMenu
        if let spec = chart(at: p), let f = canvasFrame(spec) {
            model.selectChart(spec.id)
            menu = GridMenus.chart(model, spec.id)
            menuRect = f
        } else if p.y < vp.hy && p.x > vp.hx {
            let c = vp.col(atX: p.x)
            if !(model.selectionSpan == .columns && c >= model.selection.minCol && c <= model.selection.maxCol) { model.selectColumn(c) }
            menu = GridMenus.columns(model)
            menuRect = CGRect(x: vp.x(c), y: 0, width: model.geometry.cols.size(c), height: vp.hy)
        } else if p.x < vp.hx && p.y > vp.hy {
            let r = vp.row(atY: p.y)
            if !(model.selectionSpan == .rows && r >= model.selection.minRow && r <= model.selection.maxRow) { model.selectRow(r) }
            menu = GridMenus.rows(model)
            menuRect = CGRect(x: 0, y: vp.y(r), width: vp.hx, height: model.geometry.rows.size(r))
        } else if let c = vp.cell(at: p) {
            if !model.selection.contains(c) { model.select(c) }
            menu = GridMenus.cells(model)
            menuRect = vp.rect(c)
        } else {
            return nil
        }
        becomeFirstResponder()
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { _ in menu }
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
                                highlightPreviewForItemWithIdentifier identifier: any NSCopying) -> UITargetedPreview? {
        targetedPreview()
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
                                dismissalPreviewForItemWithIdentifier identifier: any NSCopying) -> UITargetedPreview? {
        targetedPreview()
    }

    // The floating format bar steps aside while a menu is open.
    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, willDisplayMenuFor configuration: UIContextMenuConfiguration,
                                animator: (any UIContextMenuInteractionAnimating)?) {
        model?.isEditMenuVisible = true
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, willEndFor configuration: UIContextMenuConfiguration,
                                animator: (any UIContextMenuInteractionAnimating)?) {
        model?.isEditMenuVisible = false
    }

    /// Lifts a snapshot of just the pressed cell or header. Lifting the canvas itself would
    /// hide it while the menu is open, and the whole grid with it.
    private func targetedPreview() -> UITargetedPreview? {
        guard !menuRect.isEmpty,
              let snapshot = canvas.resizableSnapshotView(from: menuRect, afterScreenUpdates: false, withCapInsets: .zero) else { return nil }
        snapshot.frame = CGRect(origin: .zero, size: menuRect.size)
        let parameters = UIPreviewParameters()
        parameters.visiblePath = UIBezierPath(roundedRect: snapshot.bounds, cornerRadius: 4)
        parameters.backgroundColor = .systemBackground
        let target = UIPreviewTarget(container: canvas, center: CGPoint(x: menuRect.midX, y: menuRect.midY))
        return UITargetedPreview(view: snapshot, parameters: parameters, target: target)
    }

    func editMenuInteraction(_ interaction: UIEditMenuInteraction, willPresentMenuFor configuration: UIEditMenuConfiguration,
                             animator: any UIEditMenuInteractionAnimating) {
        model?.isEditMenuVisible = true
    }

    func editMenuInteraction(_ interaction: UIEditMenuInteraction, willDismissMenuFor configuration: UIEditMenuConfiguration,
                             animator: any UIEditMenuInteractionAnimating) {
        model?.isEditMenuVisible = false
    }

    func editMenuInteraction(_ interaction: UIEditMenuInteraction, menuFor configuration: UIEditMenuConfiguration,
                             suggestedActions: [UIMenuElement]) -> UIMenu? {
        guard let model else { return nil }
        return GridMenus.editMenu(model)
    }

    // MARK: Edit actions (menus, ⌘C/⌘X/⌘V, the Mac Edit menu)

    override func copy(_ sender: Any?) { model?.copy() }
    override func cut(_ sender: Any?) { model?.copy(cut: true) }
    override func paste(_ sender: Any?) { model?.paste() }
    override func delete(_ sender: Any?) {
        if let id = model?.selectedChartID { model?.deleteChart(id) } else { model?.clearSelection() }
    }
    override func selectAll(_ sender: Any?) { model?.selectAll() }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        switch action {
        case #selector(copy(_:)), #selector(cut(_:)):
            return model != nil && model?.selectedChartID == nil
        case #selector(delete(_:)), #selector(selectAll(_:)):
            return model != nil
        case #selector(paste(_:)):
            return model?.canPaste ?? false
        default:
            return super.canPerformAction(action, withSender: sender)
        }
    }

    // MARK: Hardware keyboard

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        guard let model, let key = presses.first?.key else { return super.pressesBegan(presses, with: event) }
        let shift = key.modifierFlags.contains(.shift)
        if key.modifierFlags.contains(.command) || key.modifierFlags.contains(.control) {
            // ⌘-arrows jump to the edge of the used range.
            let lastRow = max(0, model.layout.max_row - 1), lastCol = max(0, model.layout.max_column - 1)
            let a = shift ? model.selection.focus : model.activeCell
            let target: CellAddress?
            switch key.keyCode {
            case .keyboardUpArrow: target = CellAddress(row: 0, col: a.col)
            case .keyboardDownArrow: target = CellAddress(row: lastRow, col: a.col)
            case .keyboardLeftArrow: target = CellAddress(row: a.row, col: 0)
            case .keyboardRightArrow: target = CellAddress(row: a.row, col: lastCol)
            default: target = nil
            }
            if let target { return model.select(target, extend: shift) }
            return super.pressesBegan(presses, with: event)
        }
        if let id = model.selectedChartID {
            switch key.keyCode {
            case .keyboardDeleteOrBackspace, .keyboardDeleteForward: return model.deleteChart(id)
            case .keyboardEscape: return model.selectChart(nil)
            default: break
            }
        }
        switch key.keyCode {
        case .keyboardUpArrow: model.move(rows: -1, cols: 0, extend: shift)
        case .keyboardDownArrow: model.move(rows: 1, cols: 0, extend: shift)
        case .keyboardLeftArrow: model.move(rows: 0, cols: -1, extend: shift)
        case .keyboardRightArrow: model.move(rows: 0, cols: 1, extend: shift)
        case .keyboardReturnOrEnter: model.move(rows: shift ? -1 : 1, cols: 0, extend: false)
        case .keyboardTab: model.move(rows: 0, cols: shift ? -1 : 1, extend: false)
        case .keyboardDeleteOrBackspace, .keyboardDeleteForward: model.clearSelection()
        case .keyboardF2: model.beginEditingActiveCell()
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

extension GridScrollView: UIPointerInteractionDelegate {
    /// Resize arrows over header edges on the Mac and with a trackpad.
    func pointerInteraction(_ interaction: UIPointerInteraction, regionFor request: UIPointerRegionRequest,
                            defaultRegion: UIPointerRegion) -> UIPointerRegion? {
        guard let vp = viewport else { return nil }
        let p = convert(request.location, to: canvas)
        switch vp.headerEdge(at: p) {
        case .column(let c): return UIPointerRegion(rect: convert(CGRect(x: vp.x(c) + (model?.geometry.cols.size(c) ?? 0) - 4, y: 0, width: 8, height: vp.hy), from: canvas), identifier: "col")
        case .row(let r): return UIPointerRegion(rect: convert(CGRect(x: 0, y: vp.y(r) + (model?.geometry.rows.size(r) ?? 0) - 4, width: vp.hx, height: 8), from: canvas), identifier: "row")
        case nil: return nil
        }
    }

    func pointerInteraction(_ interaction: UIPointerInteraction, styleFor region: UIPointerRegion) -> UIPointerStyle? {
        let shape: UIPointerShape = region.identifier as? String == "col" ? .verticalBeam(length: 18) : .horizontalBeam(length: 18)
        return UIPointerStyle(shape: shape)
    }
}

/// Routes Undo/Redo (⌘Z, ⇧⌘Z, the Mac Edit menu, iPad undo gestures) to IronCalc's history.
final class EngineUndoManager: UndoManager {
    weak var model: WorkbookModel?

    override var canUndo: Bool { MainActor.assumeIsolated { model?.canUndo ?? false } }
    override var canRedo: Bool { MainActor.assumeIsolated { model?.canRedo ?? false } }
    override func undo() { MainActor.assumeIsolated { model?.undo() } }
    override func redo() { MainActor.assumeIsolated { model?.redo() } }
    override var undoActionName: String { "" }
    override var redoActionName: String { "" }
}
