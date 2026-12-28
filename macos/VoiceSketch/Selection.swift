import AppKit
import ImageIO

let markerOpacity: Float = 0.4
/// Black would hide the words under it, so a black highlighter is yellow.
func markerColor(_ ink: String) -> String { ink == palette[0] ? "#FFC928" : ink }
func markerWidth(_ pen: CGFloat) -> CGFloat { pen*4 + 6 }

// Choose, move, copy, recolor and delete several marks. Each action is one
// undo step and uses the same journal rows as the eraser and single moves.
extension Canvas {
    func prepareSelection() {
        selectionOutline.fillColor = lapis.withAlphaComponent(0.06).cgColor
        selectionOutline.strokeColor = lapis.cgColor
        selectionOutline.lineWidth = 1.25
        selectionOutline.isHidden = true
        layer?.addSublayer(selectionOutline)
    }

    func select(_ layers: [CALayer]) {
        guard !(layers.isEmpty && selection.isEmpty) else { return }
        let chosen = Set(layers.map(ObjectIdentifier.init))
        selection = marks.filter { chosen.contains(ObjectIdentifier($0)) }
        showSelection()
        changed()
    }

    /// Paper bounds of the ink itself, including its thickness.
    private func area(_ layers: [CALayer]) -> CGRect {
        layers.reduce(.null) { all, layer in
            let mark = mark(layer), pad = mark.stroke.tool == .text ? 0 : mark.stroke.width/2
            return all.union(mark.box.insetBy(dx: -pad, dy: -pad))
        }
    }
    private func onScreen(_ r: CGRect) -> CGRect {
        CGRect(x: (r.minX-view.origin.x)*zoom, y: (r.minY-view.origin.y)*zoom, width: r.width*zoom, height: r.height*zoom)
    }

    /// Follow every edit, undo and view change. Free when nothing is selected.
    func showSelection() {
        guard !selection.isEmpty || marquee != nil || !selectionOutline.isHidden else { return }
        if !selection.isEmpty {
            let shown = Set(marks.map(ObjectIdentifier.init))
            selection.removeAll { !shown.contains(ObjectIdentifier($0)) }
        }
        var frame: CGRect?
        let path = CGMutablePath()
        if !selection.isEmpty {
            let by = moving?.by ?? .zero
            func place(_ r: CGRect) -> CGRect { onScreen(r.offsetBy(dx: by.x, dy: by.y)).insetBy(dx: -6, dy: -6) }
            frame = place(area(selection))
            // Each chosen mark has its own outline, so a mark between them never
            // looks chosen. A label inside a chosen box is covered by the box's.
            let boxes = selection.filter { mark($0).stroke.tool == .box }.map { mark($0).box }
            for layer in selection {
                let mark = mark(layer)
                if mark.stroke.tool == .text, boxes.contains(where: { $0.contains(mark.box) }) { continue }
                let own = place(area([layer]))
                path.addRoundedRect(in: own, cornerWidth: min(8, own.width/2), cornerHeight: min(8, own.height/2))
            }
        }
        if let marquee {
            path.addRect(onScreen(CGRect(x: min(marquee.from.x, marquee.to.x), y: min(marquee.from.y, marquee.to.y),
                                         width: abs(marquee.to.x-marquee.from.x), height: abs(marquee.to.y-marquee.from.y))))
        }
        immediately {
            selectionOutline.path = path
            selectionOutline.isHidden = path.isEmpty
        }
        placeBar(marquee == nil && moving == nil ? frame : nil)
    }

    private func placeBar(_ frame: CGRect?) {
        guard let frame, frame.intersects(bounds) else { selectionBar?.isHidden = true; return }
        let bar: NSView
        if let selectionBar { bar = selectionBar } else {
            let items = [
                Control("plus.square.on.square", help: "Duplicate  ⌘D") { [weak self] in self?.duplicateSelection() },
                Control("photo", help: "Copy as image  ⌘C") { [weak self] in self?.copyImage() },
                Control("trash", "Delete", help: "Delete  ⌫", size: 82) { [weak self] in self?.deleteSelection() }]
            items[2].tint = accent
            bar = tray(items)
            bar.translatesAutoresizingMaskIntoConstraints = true
            bar.setFrameSize(bar.fittingSize)
            addSubview(bar)
            selectionBar = bar
        }
        // Above the marks, or below when there is no room.
        let size = bar.frame.size, above = frame.minY-size.height-10
        let y = above >= 8 ? above : min(frame.maxY+10, bounds.maxY-size.height-8)
        let x = max(8, min(frame.midX-size.width/2, bounds.maxX-size.width-8))
        bar.setFrameOrigin(CGPoint(x: x.rounded(), y: y.rounded()))
        bar.isHidden = false
    }

    // MARK: Pointer

    func beginSelect(at point: CGPoint, adding: Bool, alone: Bool = false) {
        clickedInside = nil
        let hit = adding ? clicked(at: point) : grabbed(at: point)
        let chosen = Set(selection.map(ObjectIdentifier.init))
        func has(_ layer: CALayer) -> Bool { chosen.contains(ObjectIdentifier(layer)) }
        if adding, let hit {
            gathered = true
            // Shift adds a mark, or takes it out again.
            select(has(hit[0]) ? selection.filter { old in !hit.contains { $0 === old } } : selection + hit)
            return
        }
        // Command takes only the word in a box, and it stays chosen by itself.
        if alone, let hit, mark(hit[0]).stroke.tool == .text {
            gathered = true
            select(hit)
            moving = (hit, point, .zero)
            showSelection()
            return
        }
        // A fresh copy lies over the original. Dragging it never takes the original.
        let over = gathered && hit != nil && selection.elementsEqual(copies, by: ===) && grabbed(at: point, among: selection).map { own in
            marks.lastIndex { $0 === own[0] }! > marks.lastIndex { $0 === hit![0] }!
        } ?? false
        let inside = gathered && selection.count > 1 && area(selection).insetBy(dx: -6/zoom, dy: -6/zoom).contains(point)
        if !adding, gathered, over || (hit.map({ has($0[0]) }) ?? inside) {
            // Drag the whole selection. A plain click narrows it to one mark.
            clickedInside = clicked(at: point) ?? []
            moving = (selection, point, .zero)
        } else if let whole = clicked(at: point) {
            gathered = false
            select(whole)
            clickedInside = whole
            moving = (whole, point, .zero)
        } else {
            if !adding { select([]) }
            gathered = true
            marquee = (point, point, selection)
        }
        showSelection()
    }

    func stretchMarquee(to point: CGPoint) {
        guard let start = marquee else { return }
        marquee!.to = point
        let r = CGRect(x: min(start.from.x,point.x), y: min(start.from.y,point.y),
                       width: abs(point.x-start.from.x), height: abs(point.y-start.from.y))
        // Touching a mark's ink is enough. Its empty bounds do not count.
        selection = marks.filter { layer in
            start.kept.contains { $0 === layer } || touches(layer, r)
        }
        showSelection()
    }

    private func touches(_ layer: CALayer, _ r: CGRect) -> Bool {
        let mark = mark(layer)
        guard mark.box.insetBy(dx: -0.01, dy: -0.01).intersects(r) else { return false }
        if mark.stroke.tool == .text || r.contains(mark.box) { return true }
        return mark.runs.contains { run in
            zip(run.samples, run.samples.dropFirst()).contains { crosses($0.point, $1.point, r) }
                || run.samples.count == 1
        }
    }
    /// Clip a line to the rectangle on each axis.
    private func crosses(_ a: CGPoint, _ b: CGPoint, _ r: CGRect) -> Bool {
        var low: CGFloat = 0, high: CGFloat = 1
        for (p, d, from, to) in [(a.x, b.x-a.x, r.minX, r.maxX), (a.y, b.y-a.y, r.minY, r.maxY)] {
            if d == 0 { if p < from || p > to { return false }; continue }
            let t = (from-p)/d, u = (to-p)/d
            low = max(low, min(t,u)); high = min(high, max(t,u))
        }
        return low <= high
    }

    func endMarquee(cancel: Bool) {
        guard let last = marquee else { return }
        marquee = nil
        if cancel { selection = last.kept }
        showSelection()
        changed()
    }

    // MARK: Actions

    func selectAll() { gathered = true; select(marks) }

    /// Swap each chosen mark for another, or for nothing, as one step.
    /// Replacements go bottom up, so a label is saved after the box around it.
    /// Each keeps its index. Deletes go top down, so the rest keep theirs.
    private func swap(deleting: Bool = false, _ next: (Stroke) -> Stroke?) -> [CALayer] {
        let chosen = Set(selection.map(ObjectIdentifier.init))
        var rows = Rows(), steps = [Erased](), fresh = [CALayer]()
        immediately {
            for index in deleting ? Array(marks.indices.reversed()) : Array(marks.indices) where chosen.contains(ObjectIdentifier(marks[index])) {
                let layer = marks[index]
                var pieces = [CALayer]()
                if let stroke = next(mark(layer).stroke) {
                    let piece = inkLayer(stroke, screen: screen, scale: (window?.backingScaleFactor ?? 2)*max(1,zoom))
                    piece.setValue(Mark(stroke), forKey: "graphoMark")
                    piece.name = layer.name
                    if layer.value(forKey: "graphoTarget") != nil { describe(piece) }
                    pieces = [piece]
                }
                take(index, pieces: pieces.count, &rows)
                for piece in pieces { insert(piece, at: index); rows.append(pieceRow(piece, at: index)) }
                steps.append(Erased(layer: layer, index: index, pieces: pieces))
                fresh += pieces
            }
        }
        done.append(.erase(steps))
        undone.removeAll()
        publish(rows)
        return fresh
    }

    func deleteSelection() {
        guard !selection.isEmpty, !isBusy else { return }
        gathered = false
        _ = swap(deleting: true) { _ in nil }
        select([])
    }

    /// Empty the page as one step, so one undo brings everything back.
    /// An agent still drawing stops, as it does when its ink is undone.
    @discardableResult
    func clearAll() -> Bool {
        guard !marks.isEmpty, !isBusy else { return false }
        Set(marks.compactMap(\.name)).forEach { agentUndone?($0) }
        selection = marks
        deleteSelection()
        return true
    }

    /// A right-click never changes anything by itself. On a mark it offers what
    /// can be done to that mark, elsewhere what can be done to the page.
    func contextMenu(at point: CGPoint) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        func add(_ name: String, _ symbol: String, enabled: Bool = true, _ work: @escaping () -> Void) {
            let item = menu.addItem(withTitle: name, action: #selector(runMenuItem(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = work
            item.isEnabled = enabled
            item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        }
        guard let hit = clicked(at: point) else {
            add("Undo", "arrow.uturn.backward", enabled: canUndo) { [weak self] in self?.edit("undo") }
            add("Redo", "arrow.uturn.forward", enabled: canRedo) { [weak self] in self?.edit("redo") }
            menu.addItem(.separator())
            add("Select all", "rectangle.dashed", enabled: !marks.isEmpty) { [weak self] in self?.chooseAll() }
            add("Clear page", "trash", enabled: !marks.isEmpty) { [weak self] in self?.clearPage() }
            return menu
        }
        if tool == .grab, !selection.contains(where: { $0 === hit[0] }) { gathered = false; select(hit) }
        let chosen = tool == .grab ? selection : hit
        // Other tools stay as they are, so nothing is left selected.
        func act(_ work: @escaping (Canvas) -> Void) -> () -> Void {
            { [weak self] in
                guard let self, !isBusy else { return }
                select(chosen); work(self)
                if tool != .grab { select([]) }
            }
        }
        add("Duplicate", "plus.square.on.square", act { $0.duplicateSelection() })
        add("Copy as image", "photo", act { $0.copyImage() })
        menu.addItem(.separator())
        add("Delete", "trash", act { $0.deleteSelection() })
        return menu
    }
    @objc private func runMenuItem(_ item: NSMenuItem) { (item.representedObject as? () -> Void)?() }

    /// Color applies to every mark. Thickness leaves labels alone.
    func restyle(color: String? = nil, width: CGFloat? = nil) {
        guard !selection.isEmpty, !isBusy else { return }
        func restyled(_ old: Stroke) -> Stroke {
            var stroke = old
            if let color { stroke.color = old.marker ? markerColor(color) : color }
            if let width, old.tool != .text { stroke.width = (old.marker ? markerWidth(width) : width)*old.scale }
            return stroke
        }
        guard selection.contains(where: {
            let old = mark($0).stroke, new = restyled(old)
            return old.color != new.color || old.width != new.width
        }) else { return }
        select(swap(restyled))
    }

    func duplicateSelection() {
        guard !selection.isEmpty, !isBusy else { return }
        let step = 16/zoom, stamp = clock()
        let copies = selection.map { layer -> Stroke in
            var stroke = mark(layer).stroke
            stroke.samples = stroke.samples.map { Sample(CGPoint(x: $0.point.x+step, y: $0.point.y+step), stamp, $0.nib) }
            stroke.typed = false
            return stroke
        }
        let surface = surface, size = bounds.size, camera = view
        immediately { copies.forEach(add) }
        let layers = Array(marks.suffix(copies.count))
        layers.forEach(describe)
        // add() makes one step per mark. Undo should take them all.
        done.removeLast(copies.count)
        done.append(.group(layers))
        publish(copies.map { copy in { copy.message(surface: surface, size: size, view: camera, ms: stamp) } })
        gathered = true
        self.copies = layers
        select(layers)
    }

    /// Repeated arrow keys merge into one step.
    func nudge(_ x: CGFloat, _ y: CGFloat) {
        guard !selection.isEmpty, !isBusy else { return }
        let by = CGPoint(x: (x/zoom*64).rounded()/64, y: (y/zoom*64).rounded()/64)
        let now = CACurrentMediaTime()
        if now-lastNudge < 0.8, undone.isEmpty, case .move(let layers, let before)? = done.last,
           layers.elementsEqual(selection, by: ===) {
            done[done.count-1] = .move(layers, CGPoint(x: before.x+by.x, y: before.y+by.y))
        } else {
            done.append(.move(selection, by))
            undone.removeAll()
        }
        lastNudge = now
        shift(selection, by: by)
    }

    // MARK: View and image

    /// Show the selection, or everything drawn, with room for the controls.
    func fit() {
        guard !screen, !isBusy, bounds.width > 200, bounds.height > 260 else { return }
        let r = area(selection.isEmpty ? marks : selection)
        guard !r.isNull else { home(); return }
        let scale = min((bounds.width-140)/max(r.width,1), (bounds.height-200)/max(r.height,1), 2)
        view.zoom = min(6, max(0.2, scale))
        // The dock covers the bottom of the paper.
        view.origin = CGPoint(x: r.midX-bounds.width/2/zoom, y: r.midY-(bounds.height/2-35)/zoom)
        changeView(to: view.origin)
    }

    /// The selection, or the whole drawing, at twice its size on clean paper.
    func picture() -> CGImage? {
        let layers = selection.isEmpty ? marks : selection
        let r = area(layers).insetBy(dx: -24, dy: -24)
        guard !layers.isEmpty, !r.isNull else { return nil }
        let scale = min(2, 6000/max(r.width, r.height))
        let w = Int((r.width*scale).rounded(.up)), h = Int((r.height*scale).rounded(.up))
        guard w > 0, h > 0, let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                                      bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
        context.setFillColor(paperColor.cgColor)
        context.fill(CGRect(x: 0, y: 0, width: w, height: h))
        context.translateBy(x: 0, y: CGFloat(h))
        context.scaleBy(x: scale, y: -scale)
        context.translateBy(x: -r.minX, y: -r.minY)
        // Fresh layers, so nothing depends on the visible view or its zoom.
        let page = CALayer()
        page.isGeometryFlipped = false
        immediately {
            for layer in layers { page.addSublayer(inkLayer(mark(layer).stroke, screen: false, scale: scale)) }
            page.layoutIfNeeded()
            page.sublayers?.forEach { $0.displayIfNeeded() }
        }
        page.render(in: context)
        return context.makeImage()
    }
}

extension SketchApp {
    @objc func fitDrawing() { if !active.screen { paper.fit() } }
    @objc func copyAsImage() { copyPicture(to: .general) }

    func selectAllMarks() {
        if active.tool != .grab { choose(.grab) }
        active.selectAll()
    }

    func copyPicture(to pasteboard: NSPasteboard) {
        active.commitText()
        guard !active.isBusy, let image = active.picture(),
              let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else {
            note("Draw something to copy first.")
            return
        }
        // Like the handoff, a picture of the board stays on this Mac.
        pasteboard.prepareForNewContents(with: .currentHostOnly)
        note(pasteboard.setData(png, forType: .png) ?
            (active.selection.isEmpty ? "Copied the drawing as an image." : "Copied the selection as an image.") : "Couldn’t use the clipboard.")
    }

    /// A small preview for the page list, from the saved picture of that page.
    func pageThumbnail(_ path: String?) -> NSImage? {
        guard let path, let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: 224] as CFDictionary)
        else { return nil }
        return NSImage(size: NSSize(width: 96, height: 60), flipped: false) { rect in
            let card = NSBezierPath(roundedRect: rect.insetBy(dx: 1, dy: 1), xRadius: 6, yRadius: 6)
            NSGraphicsContext.saveGraphicsState()
            card.addClip()
            paperColor.setFill(); rect.fill()
            let scale = max(rect.width/CGFloat(image.width), rect.height/CGFloat(image.height))
            let w = CGFloat(image.width)*scale, h = CGFloat(image.height)*scale
            NSImage(cgImage: image, size: .zero).draw(in: NSRect(x: rect.midX-w/2, y: rect.midY-h/2, width: w, height: h))
            NSGraphicsContext.restoreGraphicsState()
            hairline.setStroke(); card.stroke()
            return true
        }
    }
}
