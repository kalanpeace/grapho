import AppKit
import QuartzCore

func immediately(_ work: () -> Void) {
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    work()
    CATransaction.commit()
}

private func midpoint(_ a:CGPoint,_ b:CGPoint) -> CGPoint {
    CGPoint(x:(a.x+b.x)*0.5,y:(a.y+b.y)*0.5)
}

func inkPath(for stroke: Stroke) -> CGPath {
    if stroke.variable { return inkOutline(stroke.samples, width: stroke.width, scale: stroke.scale, smooth: stroke.smooth) }
    let p = CGMutablePath()
    let a = stroke.samples.first!.point, b = stroke.samples.last!.point
    switch stroke.tool {
    case .box:
        let box = CGRect(x: min(a.x,b.x), y: min(a.y,b.y), width: abs(b.x-a.x), height: abs(b.y-a.y))
        let r = stroke.corner
        p.addRoundedRect(in: box, cornerWidth: r, cornerHeight: r)
    case .arrow:
        p.move(to: a); p.addLine(to: b)
        for wing in stroke.head(a, b) { p.move(to: b); p.addLine(to: wing) }
    default:
        p.move(to: a)
        if stroke.tool == .pen && !stroke.smooth {
            stroke.samples.dropFirst().forEach { p.addLine(to: $0.point) }
        } else if stroke.tool == .pen && stroke.samples.count > 2 {
            for i in 1..<(stroke.samples.count-1) {
                let corner=stroke.samples[i].point
                p.addQuadCurve(to:midpoint(corner,stroke.samples[i+1].point),control:corner)
            }
            p.addLine(to:b)
        } else if stroke.samples.count>1 { p.addLine(to:b) }
        if stroke.samples.count == 1 { p.addLine(to: CGPoint(x: a.x+0.01, y: a.y)) }
    }
    return p
}

private let penColors = Dictionary(uniqueKeysWithValues: (palette + ["#ED513A"]).map { ($0, NSColor(hex:$0)) })
private let instantPath: [String: CAAction] = ["path": NSNull()]

func inkLayer(_ stroke: Stroke, screen: Bool, scale: CGFloat) -> CALayer {
    let color = penColors[stroke.color] ?? NSColor(hex:stroke.color)
    if stroke.tool == .text {
        return LabelLayer(stroke, color: color, screen: screen, scale: scale)
    }
    let layer = CAShapeLayer()
    layer.path = inkPath(for: stroke)
    layer.strokeColor = stroke.variable ? nil : color.cgColor
    layer.fillColor = stroke.variable ? color.cgColor : (stroke.tool == .box ? color.withAlphaComponent(0.08).cgColor : nil)
    layer.lineCap = .round
    layer.lineJoin = .round
    layer.lineWidth = stroke.width
    layer.contentsScale = scale
    // One group opacity, so a stroke never darkens where it crosses itself.
    if stroke.marker { layer.opacity = markerOpacity; return layer }
    if screen {
        // A white keyline keeps black ink black on a dark application.
        let backing = CAShapeLayer()
        backing.path = layer.path
        backing.strokeColor = NSColor.white.withAlphaComponent(0.85).cgColor
        backing.lineWidth = stroke.variable ? 1.5 : stroke.width + 1.5
        backing.fillColor = nil
        backing.lineCap = .round; backing.lineJoin = .round
        backing.addSublayer(layer)
        return backing
    }
    return layer
}

// Core Animation requests layout just before committing the layer tree.
// This stays idle between strokes, without a timer or a display link.
private final class PaperLayer: CALayer {
    var beforeDisplay: (() -> Void)?
    // This unmanaged drawing layer has no layout delegate or constraints.
    override func layoutSublayers() { beforeDisplay?() }
}

/// What a layer shows. Hits, cuts and moves use this, never its pixels.
final class Mark {
    var stroke: Stroke
    var box: CGRect
    lazy var runs = stroke.runs
    lazy var ink = labelInk(stroke)

    init(_ stroke: Stroke) {
        self.stroke = stroke
        // Arrowheads can reach past both ends of the arrow.
        let wings = stroke.tool == .arrow ? (12*stroke.scale + stroke.width*1.5)*0.5 : 0
        box = stroke.bounds.insetBy(dx: -wings, dy: -wings)
    }
}

// Undo reverses a whole drag at once, including each mark's place and pieces.
struct Erased { let layer: CALayer, index: Int, pieces: [CALayer] }
/// A deletion remembered after its page was saved and closed.
struct Removed { let stroke: Stroke, name: String?, index: Int, pieces: Int }
/// `after` is how many marks the page had once these were gone.
struct Removal { let marks: [Removed], after: Int }
/// What a page needs to go on with undo and redo when it is opened again.
struct PageMemory { let removals: [Removal], undrawn: [[CALayer]], count: Int }
enum Edit {
    case mark(CALayer)
    case erase([Erased])
    case removed(Removal)
    case again([CALayer])
    case move([CALayer], CGPoint)
    case group([CALayer])
    case label(CALayer, Stroke, Stroke)
}

let eraserSizes: [(name: String, radius: CGFloat)] = [("Thin",8),("Medium",16),("Wide",28)]

private func eraserCursor(_ radius: CGFloat) -> NSCursor {
    let side = 2*radius + 4
    let image = NSImage(size: CGSize(width: side, height: side), flipped: false) { rect in
        // Draw the ring over a light edge, visible on dark applications too.
        let ring = NSBezierPath(ovalIn: rect.insetBy(dx: 2, dy: 2))
        NSColor.white.withAlphaComponent(0.4).setFill()
        ring.fill()
        NSColor.white.setStroke(); ring.lineWidth = 3; ring.stroke()
        graphite.setStroke(); ring.lineWidth = 1.25; ring.stroke()
        return true
    }
    return NSCursor(image: image, hotSpot: CGPoint(x: side/2, y: side/2))
}

final class Canvas: NSView {
    let screen: Bool
    private let backing = PaperLayer()
    var board: CALayer { backing }
    private var penDirty = false
    private var nextCorner = 2
    private let dots = CAShapeLayer()
    private var gridSize = CGSize.zero
    private var boardScale: CGFloat = 1
    private var wasAtHome = true
    private var gridSpacing: CGFloat = 0
    private var lastScale: CGFloat = 0
    // Only a transient agent layer listens here. A user action or view change
    // invalidates that layer before the next packet can arrive.
    var invalidateDraft: (() -> Void)?
    /// The user took back ink an agent had drawn. Its drawing must not go on.
    var agentUndone: ((String) -> Void)?
    var revised: (() -> Void)?
    var penCommitted: (() -> Void)?
    private(set) var revision = 0 { didSet { revised?(); invalidateDraft?(); showSelection() } }
    /// Marks chosen with the Select tool, always a subset of `marks`.
    var selection: [CALayer] = []
    var marquee: (from: CGPoint, to: CGPoint, kept: [CALayer])?
    let selectionOutline = CAShapeLayer()
    var selectionBar: NSView?
    var clickedInside: [CALayer]?
    /// Several marks chosen on purpose move together. After a plain click, the
    /// next press looks at what is under it, such as a label inside a box.
    var gathered = false
    /// The marks Duplicate made last.
    var copies: [CALayer] = []
    var lastNudge: TimeInterval = 0
    var copyImage: () -> Void = {}
    var clearPage: () -> Void = {}
    /// False while the page is saving, or while the app underneath is in use.
    var accepts: () -> Bool = { true }
    var chooseAll: () -> Void = {}
    var marks: [CALayer] = []
    var done: [Edit] = []
    var undone: [Edit] = []
    // Positions are in paper units, so scrolling during a drag is part of it.
    private var eraserAt: CGPoint?
    private var eraserTap: CGPoint?
    private final class Cut {
        let mark: Mark
        var runs: [InkRun]
        var touched = false
        init(_ mark: Mark) { self.mark = mark; runs = mark.runs }
    }
    private var cuts: [ObjectIdentifier: Cut] = [:]
    // Mirror the journal, where an undo names an erased mark by its position.
    private var erasedInk: [CALayer] = []
    var eraserRadius = eraserSizes[1].radius { didSet { window?.invalidateCursorRects(for: self) } }
    /// Delete every mark the tip touches, instead of only the part under it.
    var erasesWhole = false
    var moving: (layers: [CALayer], from: CGPoint, by: CGPoint)?
    private var dragging: Bool { pending != nil || eraserAt != nil || moving != nil || marquee != nil }
    // Bind metadata to its layer, so undo/redo and group removal stay in sync.
    var latestTarget: Message? {
        guard let mark = marks.last(where: { $0.name == nil }) else { return nil }
        guard var target = mark.value(forKey:"graphoTarget") as? Message else { return nil }
        // A mouse or remote trackpad can lift between segments. Use the
        // pointer's complete target, keeping the final segment's timestamp.
        if target["kind"] as? String == "pen", target["loop"] as? Bool != true,
           let loop = latestLoop {
            target["bounds"] = [loop.minX,loop.minY,loop.width,loop.height]
            target["center"] = [loop.midX,loop.midY]
            target["loop"] = true
        }
        return target
    }
    private var pending: Stroke?
    private var wet = CALayer()
    private var segmented = false
    private var samples: [Sample] = []
    private var tipPath = CGMutablePath()
    private var tip: CAShapeLayer?
    private var halo: CAShapeLayer?
    private var segmentCount = 0
    var view = Viewport()
    private var viewUpdate: DispatchWorkItem?
    private var gesture = ScreenGesture()
    private var mouseDrawing = false
    /// A press that placed a label. It starts a mark only if it becomes a drag.
    private var placing: (at: CGPoint, flags: NSEvent.ModifierFlags)?
    private var editor: LabelEditor?
    var reachedEdge: () -> Void = {}
    var tool = Tool.pen { didSet { if tool != .grab { select([]) } } }
    var color = palette[0]
    var width: CGFloat = 3
    var assist = true
    var naturalInk = true
    var drawAndHold = true
    private var ribbonStart = 0
    var ledger: Ledger?
    /// Lets a check read the rows that go to the board.
    var rowsSent: (([Message]) -> Void)?
    /// A saved page is loading. Its marks come first in the journal, so nothing
    /// else may be drawn until they are here.
    var restoring = false
    var clock: () -> Int = { 0 }
    var changed: () -> Void = {}
    /// A drag or label started or ended. Nothing has been saved by this yet.
    var activity: () -> Void = {}
    var status: (String) -> Void = { _ in }
    var hasInk: Bool { !marks.isEmpty || pending != nil }
    var canUndo: Bool { dragging || !done.isEmpty }
    var canRedo: Bool { !undone.isEmpty }
    var zoom: CGFloat { view.zoom }
    var isAtHome: Bool { view.origin == .zero && view.zoom == 1 }
    var editing: Bool { editor != nil }
    var surface: String { screen ? "screen" : "sketch" }
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override var isOpaque: Bool { !screen }

    init(screen: Bool = false) {
        self.screen = screen
        super.init(frame: .zero)
        wantsLayer = true
        layer?.masksToBounds = true
        if !screen {
            dots.fillColor = NSColor(hex: "#E1E0DA").cgColor
            layer?.addSublayer(dots)
        }
        backing.beforeDisplay = { [weak self] in self?.publishPen() }
        layer?.addSublayer(board)
        prepareSelection()
        allowedTouchTypes = screen ? [.indirect] : []
        wantsRestingTouches = false
    }
    required init?(coder: NSCoder) { fatalError() }

    override func resetCursorRects() {
        let cursor: NSCursor = hand || grabbing ? .openHand : tool == .grab ? .arrow : tool == .text ? .iBeam :
            tool == .eraser ? eraserCursor(eraserRadius) : .crosshair
        addCursorRect(bounds, cursor: cursor)
    }

    override func layout() {
        super.layout()
        updateGrid()
    }

    private func updateGrid() {
        guard !screen, !bounds.isEmpty else { return }
        let spacing = 23 * zoom / pow(2, round(log2(zoom)))
        let scale = window?.backingScaleFactor ?? 2
        immediately {
            if gridSize != bounds.size || gridSpacing != spacing || scale != lastScale {
                gridSize = bounds.size; gridSpacing = spacing; lastScale = scale
                let grid = CGMutablePath()
                // Extend by a cell on each edge. Panning only shifts this
                // cached layer by the fractional remainder of a cell.
                for x in stride(from: -spacing, to: bounds.maxX + spacing, by: spacing) {
                    for y in stride(from: -spacing, to: bounds.maxY + spacing, by: spacing) {
                        grid.addEllipse(in: CGRect(x:x-0.8, y:y-0.8, width:1.6, height:1.6))
                    }
                }
                dots.contentsScale = scale
                dots.path = grid
            }
            dots.position = CGPoint(
                x: (-view.origin.x * zoom).truncatingRemainder(dividingBy: spacing),
                y: (-view.origin.y * zoom).truncatingRemainder(dividingBy: spacing))
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        if screen {
            // Leave one alpha step so transparent areas still receive pen input.
            NSColor(white: 1, alpha: 1 / 255).setFill()
            dirtyRect.fill(using: .copy)
        } else {
            paperColor.setFill(); dirtyRect.fill()
        }
    }

    func begin(_ local: CGPoint, pointing: Bool = false, alone: Bool = false) {
        guard !dragging, !restoring else { return }
        invalidateDraft?()
        defer { activity() }
        let marking = tool == .marker && !pointing
        let mode: Tool = marking ? .pen : pointing && tool != .grab ? .laser : tool
        let point = view.world(local)
        if mode == .text {
            if let existing = label(at: point) { open(existing, at: local) } else { open(at: point) }
            return
        }
        if mode == .eraser {
            eraserAt = point
            eraserTap = erasesWhole ? point : nil
            erase(from: point, to: point)
            return
        }
        if mode == .grab {
            beginSelect(at: point, adding: pointing, alone: alone)
            return
        }
        let isLaser = mode == .laser
        pending = Stroke(tool: mode, samples: [Sample(point,clock())],
                         color: isLaser ? "#ED513A" : marking ? markerColor(color) : color,
                         width: paperUnits(isLaser ? 6 : marking ? markerWidth(width) : width), scale: paperUnits(1))
        pending!.marker = marking
        if mode == .pen && naturalInk && !marking { pending!.samples[0].nib = 116 }
        samples = pending!.samples
        ribbonStart = 0
        if mode == .pen { samples.reserveCapacity(32) }
        nextCorner = 2
        segmented = false
        immediately { installTip(at: point, first: true) }
        if marks.isEmpty { changed() }
    }

    /// A chosen screen size in paper units, so new marks look the same at any zoom.
    func paperUnits(_ points: CGFloat) -> CGFloat {
        zoom == 1 ? points : (points/zoom*10000).rounded()/10000
    }
    var labelFontSize: CGFloat { paperUnits(22) }

    private func installTip(at point: CGPoint, first: Bool = false) {
        guard var stroke = pending else { return }
        stroke.samples = [Sample(point, 0, stroke.variable ? samples[ribbonStart].nib : 0)]
        let root = inkLayer(stroke, screen: screen, scale: window?.backingScaleFactor ?? 2)
        if first {
            wet = root
            board.addSublayer(root)
        } else {
            segmented = true
            root.opacity = 1
            wet.addSublayer(root)
        }
        let lined = screen && !stroke.marker
        tip = (lined ? root.sublayers?.first : root) as? CAShapeLayer
        halo = lined ? root as? CAShapeLayer : nil
        tip?.actions = instantPath
        halo?.actions = instantPath
        tipPath = CGMutablePath()
        tipPath.move(to: point)
        segmentCount = 1
    }

    // One wakeup per pause, never a timer per mouse event. A preview stays
    // local to this drag. Moving three points restores the freehand original.
    private var holdTimer: Timer?
    private var holdAnchor: CGPoint?
    private var lastMotion: TimeInterval = 0
    private var held: (stroke: Stroke, layer: CALayer)?
    private let pause: TimeInterval = 0.46

    func armHold() {
        guard drawAndHold, pending?.tool == .pen, let tip = samples.last else { return }
        holdAnchor = tip.point
        lastMotion = CACurrentMediaTime()
        scheduleHold(pause)
    }

    private func scheduleHold(_ delay: TimeInterval) {
        let timer = Timer(timeInterval: delay, repeats: false) { [weak self] _ in
            guard let self else { return }
            self.holdTimer = nil
            let remaining = self.pause - (CACurrentMediaTime() - self.lastMotion)
            if remaining > 0 { self.scheduleHold(remaining) }
            else { self.previewHold() }
        }
        holdTimer = timer
        RunLoop.main.add(timer, forMode: .common)
    }

    private func clearHold() {
        holdTimer?.invalidate(); holdTimer = nil
        holdAnchor = nil
        if let preview = held {
            immediately { preview.layer.removeFromSuperlayer(); wet.isHidden = false }
            held = nil
        }
    }

    @discardableResult
    func previewHold() -> Bool {
        guard drawAndHold, held == nil, var shape = pending, shape.tool == .pen,
              (3...4096).contains(samples.count) else { return false }
        shape.samples = samples
        shape.assist(zoom: zoom)
        if !shape.assisted {
            let box = shape.bounds, points = samples.map(\.point)
            let loop = isLoop(points, in: box, unit: 1/zoom)
            guard shape.fitHeld(in: box, loop: loop, zoom: zoom) else { return false }
        }
        let layer = inkLayer(shape, screen: screen, scale: window?.backingScaleFactor ?? 2)
        immediately { wet.isHidden = true; board.addSublayer(layer) }
        held = (shape, layer)
        return true
    }

    func move(_ local: CGPoint) {
        if let last = eraserAt {
            let next = view.world(local)
            eraserAt = next
            if let tap = eraserTap, hypot(next.x-tap.x, next.y-tap.y)*zoom > 4 { eraserTap = nil }
            erase(from: last, to: next)
            return
        }
        if moving != nil { drag(to: view.world(local)); return }
        if marquee != nil { stretchMarquee(to: view.world(local)); return }
        if let last = grip {
            pan(from: last, to: local)
            grip = local
            return
        }
        guard let previous = samples.last, let mode = pending?.tool else { return }
        let p = view.world(local)
        if let anchor = holdAnchor {
            if hypot(p.x-anchor.x,p.y-anchor.y)*zoom > 3 {
                if held != nil { immediately { held?.layer.removeFromSuperlayer(); wet.isHidden = false }; held = nil }
                holdAnchor = p
                lastMotion = CACurrentMediaTime()
                if holdTimer == nil { scheduleHold(pause) }
            } else if held != nil { return }
        }
        let dx = p.x - previous.point.x, dy = p.y - previous.point.y
        if (dx*dx + dy*dy)*zoom*zoom < 0.35*0.35 { return }
        let sample = Sample(p, clock())
        if previous.nib == 0 { samples.append(sample) }
        else { Sample.appendInk(sample, to: &samples, zoom: zoom) }
        let next: CGPath
        switch mode {
        case .pen:
            // Keep every input timestamp. Only the visible path can wait
            // until the current Core Animation transaction is displayed.
            if !penDirty {
                penDirty = true
                backing.setNeedsLayout()
            }
            return
        case .laser:
            if segmentCount >= 64 {
                let start = tipPath.currentPoint
                immediately { installTip(at:start) }
            }
            segmentCount += 1
            tipPath.addLine(to:p)
            next = tipPath
        default:
            var stroke = pending!
            stroke.samples = [samples[0], sample]
            next = inkPath(for:stroke)
        }
        tip?.path = next
        halo?.path = next
    }

    // Render only samples added since the previous commit. The temporary
    // tangent reaches the cursor. Never bake it into a sealed segment.
    private func publishPen() {
        guard penDirty, let last = samples.last else { return }
        penDirty = false
        if last.nib != 0, let stroke = pending {
            // Bound the moving preview. Collapse to one smooth outline at pen-up.
            if segmentCount >= 32 {
                ribbonStart += segmentCount - 1
                immediately { installTip(at: samples[ribbonStart].point) }
            }
            let live = inkOutline(samples, from: ribbonStart, width: stroke.width, scale: stroke.scale, smooth: true)
            segmentCount = samples.count - ribbonStart
            tip?.path = live; halo?.path = live
            return
        }
        // Split only between frames. Even a large burst needs just one new
        // layer. Once sealed, a section is never copied by later frames.
        if segmentCount >= 64 {
            tip?.path = tipPath
            halo?.path = tipPath
            let start = tipPath.currentPoint
            immediately { installTip(at:start) }
        }
        let path = tipPath
        let end = samples.count
        for i in nextCorner..<end {
            let control = samples[i-1].point
            path.addQuadCurve(to:midpoint(control, samples[i].point), control:control)
        }
        segmentCount += end - nextCorner
        nextCorner = end
        let live = path.mutableCopy()!
        live.addLine(to:last.point)
        tip?.path = live
        halo?.path = live
    }

    func mark(_ layer: CALayer) -> Mark { layer.value(forKey: "graphoMark") as! Mark }

    // Rub out only what the tip passes over. The original layers stay in place,
    // hidden, until the drag ends. Only layers in marks are candidates, so
    // previews and pointer trails are never touched.
    private func erase(from: CGPoint, to: CGPoint) {
        if erasesWhole { eraseWhole(from: from, to: to); return }
        let radius = eraserRadius/zoom, speck = 2/zoom
        var found = false
        immediately {
            for layer in marks {
                let mark = mark(layer), key = ObjectIdentifier(layer)
                let tip = Sweep(from, to, reach: radius + (mark.stroke.tool == .text ? 0 : mark.stroke.width/2))
                guard mark.box.insetBy(dx: -0.001, dy: -0.001).intersects(tip.area) else { continue }
                let cut = cuts[key] ?? Cut(mark)
                cuts[key] = cut
                if mark.stroke.tool == .text {
                    // Letters are not cut in half. A label goes when the tip
                    // crosses its ink, never for touching the space around it.
                    guard !cut.touched, tip.touches(mark.ink) else { continue }
                    cut.touched = true
                    layer.isHidden = true
                    found = true
                    continue
                }
                for i in cut.runs.indices.reversed() {
                    guard let parts = cut.runs[i].cut(tip, speck: speck) else { continue }
                    found = true
                    if !cut.touched {
                        cut.touched = true
                        layer.isHidden = true
                        for j in cut.runs.indices where j != i { cut.runs[j].layer = show(cut.runs[j], of: mark, over: layer) }
                    }
                    cut.runs[i].layer?.removeFromSuperlayer()
                    cut.runs.replaceSubrange(i...i, with: parts.map { part in
                        var part = part
                        part.layer = show(part, of: mark, over: layer)
                        return part
                    })
                }
            }
        }
        if found { changed() }
    }

    // Touched marks fade while the button is down and go when it is let up.
    // As with Select, a box takes the labels centered in it.
    private func fade(_ layer: CALayer) {
        let cut = cuts[ObjectIdentifier(layer)] ?? Cut(mark(layer))
        guard !cut.touched else { return }
        cut.touched = true; cut.runs = []
        cuts[ObjectIdentifier(layer)] = cut
        layer.opacity *= 0.2
    }
    /// A tap in a box, or on its word, means the whole box, as with Select.
    private func tapErase() {
        guard let tap = eraserTap, let hit = clicked(at: tap) else { return }
        let touched = marks.filter { cuts[ObjectIdentifier($0)]?.touched == true }
        guard touched.isEmpty || touched.contains(where: { old in hit.contains { $0 === old } }) else { return }
        immediately { hit.forEach(fade) }
    }
    private func eraseWhole(from: CGPoint, to: CGPoint) {
        var found = false
        immediately {
            for layer in marks where cuts[ObjectIdentifier(layer)]?.touched != true {
                let mark = mark(layer), text = mark.stroke.tool == .text
                let tip = Sweep(from, to, reach: eraserRadius/zoom + (text ? 0 : mark.stroke.width/2))
                guard mark.box.insetBy(dx: -0.001, dy: -0.001).intersects(tip.area),
                      text ? tip.touches(mark.ink) : mark.runs.contains(where: { $0.touches(tip) }) else { continue }
                fade(layer)
                if mark.stroke.tool == .box { labels(of: layer).forEach(fade) }
                found = true
            }
        }
        if found { changed() }
    }

    private func show(_ run: InkRun, of mark: Mark, over layer: CALayer) -> CALayer {
        let piece = inkLayer(mark.stroke.piece(run), screen: screen, scale: window?.backingScaleFactor ?? 2)
        board.insertSublayer(piece, above: layer)
        return piece
    }

    func insert(_ layer: CALayer, at index: Int) {
        if index < marks.count { board.insertSublayer(layer, below: marks[index]) }
        else { board.addSublayer(layer) }
        marks.insert(layer, at: index)
    }

    // Each row describes one change to the stack of visible marks. Apply it
    // here and in the journal together, so their positions always agree.
    typealias Rows = [() -> Message]
    func row(_ action: String, _ index: Int, _ more: Message = [:]) -> () -> Message {
        let event = (["action": action, "surface": surface, "at": index, "ms": clock()] as Message)
            .merging(more) { _, new in new }
        return { event }
    }
    func take(_ index: Int, pieces: Int, _ rows: inout Rows) {
        let layer = marks.remove(at: index)
        layer.removeFromSuperlayer()
        erasedInk.append(layer)
        rows.append(row("erase", index, pieces > 0 ? ["cut": pieces] : [:]))
    }
    private func bring(_ layer: CALayer, to index: Int, _ rows: inout Rows) {
        let place = erasedInk.lastIndex { $0 === layer }!
        let back = erasedInk.count-1-place
        erasedInk.remove(at: place)
        insert(layer, at: index)
        rows.append(row("restore", index, back > 0 ? ["from": back] : [:]))
    }
    /// A mark that takes the place of an erased one, for a cut or a new color.
    func pieceRow(_ piece: CALayer, at index: Int, piece replaces: Bool = true) -> () -> Message {
        let stroke = mark(piece).stroke, batch = piece.name
        let surface = surface, size = bounds.size, camera = view, stamp = clock()
        return {
            var row = stroke.message(surface: surface, size: size, view: camera, ms: stamp)
            if replaces { row["piece"] = true }
            row["at"] = index
            if let batch { row["source"] = "agent"; row["agent_batch"] = batch }
            return row
        }
    }
    /// Draw a mark from an earlier visit again. It is not new ink from the
    /// person, so Follow must not answer it. The journal says so by naming the
    /// erased mark that this one replaces, which is a copy made for that here.
    /// Without its own copy it would seem to be cut from an unrelated mark.
    /// An agent must never see the copy before it is erased, so keep the rows
    /// together.
    private func drawAgain(_ layer: CALayer, at index: Int) -> Rows {
        // The old times belong to the earlier journal's clock.
        let now = clock(), old = mark(layer)
        old.stroke.samples = old.stroke.samples.map { Sample($0.point, now, $0.nib) }
        old.runs = old.stroke.runs
        // Like reopened words, these must not count as a new typed request.
        old.stroke.typed = false
        if layer.value(forKey: "graphoTarget") != nil { describe(layer) }
        erasedInk.append(CALayer())
        insert(layer, at: index)
        return [pieceRow(layer, at: index, piece: false), row("erase", index), pieceRow(layer, at: index)]
    }
    func publish(_ rows: Rows) { publish(groups: rows.map { [$0] }) }
    private func publish(groups: [Rows]) {
        revision += 1
        rowsSent?(groups.joined().map { $0() })
        ledger?.submit(groups: groups)
        changed()
    }

    // Ink already rubbed out stays out if the drag is interrupted.
    private func endErase() {
        guard eraserAt != nil else { return }
        eraserAt = nil
        let cuts = cuts
        self.cuts.removeAll()
        var rows = Rows(), steps = [Erased]()
        immediately {
            for index in marks.indices.reversed() {
                let layer = marks[index]
                guard let cut = cuts[ObjectIdentifier(layer)], cut.touched else { continue }
                let pieces = cut.runs.map { run -> CALayer in
                    let piece = run.layer!, stroke = cut.mark.stroke.piece(run)
                    piece.setValue(Mark(stroke), forKey: "graphoMark")
                    piece.name = layer.name
                    if layer.value(forKey: "graphoTarget") != nil { describe(piece) }
                    return piece
                }
                layer.isHidden = false
                layer.opacity = cut.mark.stroke.marker ? markerOpacity : 1
                take(index, pieces: pieces.count, &rows)
                for (i, piece) in pieces.enumerated() {
                    insert(piece, at: index+i)
                    rows.append(pieceRow(piece, at: index+i))
                }
                steps.append(Erased(layer: layer, index: index, pieces: pieces))
            }
        }
        guard !steps.isEmpty else { return }
        done.append(.erase(steps))
        undone.removeAll()
        publish(rows)
    }

    // MARK: Grab

    private func label(at point: CGPoint) -> CALayer? {
        marks.last { mark($0).stroke.tool == .text && mark($0).box.insetBy(dx: -4/zoom, dy: -4/zoom).contains(point) }
    }

    /// The top mark under the pointer. The inside of a box only counts when
    /// nothing else is there. A box takes along the labels centered in it.
    func grabbed(at point: CGPoint, among choice: [CALayer]? = nil) -> [CALayer]? {
        let reach = 6/zoom, marks = choice ?? marks
        let hit = marks.last { layer in
            let mark = mark(layer)
            if mark.stroke.tool == .text { return mark.box.insetBy(dx: -reach, dy: -reach).contains(point) }
            let tip = Sweep(point, point, reach: reach+mark.stroke.width/2)
            return mark.box.intersects(tip.area) && mark.runs.contains { $0.touches(tip) }
        } ?? marks.filter { mark($0).stroke.tool == .box && mark($0).box.contains(point) }
            .min { mark($0).box.width*mark($0).box.height < mark($1).box.width*mark($1).box.height }
        guard let hit else { return nil }
        guard mark(hit).stroke.tool == .box else { return [hit] }
        return [hit] + labels(of: hit)
    }
    /// The word in the middle of a box stands for the box, to click or to drag.
    func clicked(at point: CGPoint) -> [CALayer]? {
        guard let hit = grabbed(at: point) else { return nil }
        guard mark(hit[0]).stroke.tool == .text, let box = titled(hit[0]) else { return hit }
        return [box] + hit
    }
    /// The box this label names. One of several notes in a big frame names nothing.
    private func titled(_ label: CALayer) -> CALayer? {
        let center = CGPoint(x: mark(label).box.midX, y: mark(label).box.midY)
        return marks.first { box in
            let area = mark(box).box
            guard mark(box).stroke.tool == .box, abs(center.x-area.midX) < area.width/3,
                  abs(center.y-area.midY) < area.height/3 else { return false }
            let inside = labels(of: box)
            return inside.count == 1 && inside[0] === label
        }
    }
    /// A label belongs to the smallest box around its center. Between boxes of
    /// one size, such as a copy lying over the original, it is the one just below.
    private func labels(of box: CALayer) -> [CALayer] {
        let area = mark(box).box
        let boxes = marks.enumerated().filter { mark($1).stroke.tool == .box }
        return marks.enumerated().filter { index, layer in
            let label = mark(layer), center = CGPoint(x: label.box.midX, y: label.box.midY)
            guard label.stroke.tool == .text, area.contains(center) else { return false }
            let around = boxes.filter { mark($1).box.contains(center) }
            func size(_ layer: CALayer) -> CGFloat { mark(layer).box.width*mark(layer).box.height }
            let least = around.map { size($1) }.min()!*1.05
            let near = around.filter { size($1) <= least }
            return (near.last { $0.offset < index } ?? near.first!).element === box
        }.map(\.element)
    }

    private func drag(to point: CGPoint) {
        guard let from = moving?.from, let before = moving?.by, let layers = moving?.layers else { return }
        // Multiples of 1/64 add and subtract exactly, so undo lands precisely.
        let by = CGPoint(x: ((point.x-from.x)*64).rounded()/64, y: ((point.y-from.y)*64).rounded()/64)
        moving!.by = by
        immediately {
            for layer in layers {
                layer.position = CGPoint(x: layer.position.x+by.x-before.x, y: layer.position.y+by.y-before.y)
            }
        }
        showSelection()
    }

    private func endMove(cancel: Bool) {
        guard let move = moving else { return }
        moving = nil
        immediately {
            for layer in move.layers {
                layer.position = CGPoint(x: layer.position.x-move.by.x, y: layer.position.y-move.by.y)
            }
        }
        window?.invalidateCursorRects(for: self)
        // A click is not a move.
        guard !cancel, hypot(move.by.x,move.by.y)*zoom >= 2 else {
            if !cancel, let clickedInside { gathered = false; select(clickedInside) }
            showSelection()
            return
        }
        done.append(.move(move.layers, move.by))
        undone.removeAll()
        shift(move.layers, by: move.by)
    }

    func shift(_ layers: [CALayer], by d: CGPoint) {
        var rows = Rows()
        immediately {
            for layer in layers {
                let old = mark(layer)
                old.stroke.samples = old.stroke.samples.map { Sample(CGPoint(x: $0.point.x+d.x, y: $0.point.y+d.y), $0.ms, $0.nib) }
                redraw(layer, old.stroke)
                rows.append(row("move", marks.firstIndex { $0 === layer }!, ["by": [d.x,d.y]]))
            }
        }
        publish(rows)
    }

    /// Show a changed mark in its existing layer. History refers to the layer.
    private func redraw(_ layer: CALayer, _ stroke: Stroke) {
        layer.setValue(Mark(stroke), forKey: "graphoMark")
        if layer.value(forKey: "graphoTarget") != nil { describe(layer) }
        if let label = layer as? LabelLayer { label.show(stroke); return }
        let path = inkPath(for: stroke)
        (layer as? CAShapeLayer)?.path = path
        (layer.sublayers?.first as? CAShapeLayer)?.path = path
    }

    func end(cancel: Bool = false) {
        mouseDrawing = false
        defer { activity() }
        if !cancel { tapErase() }
        eraserTap = nil
        endErase()
        endMove(cancel: cancel)
        endMarquee(cancel: cancel)
        releaseGrab()
        guard var stroke = pending else { return }
        let snap = held?.stroke
        clearHold()
        // A box or arrow is its two ends, wherever the pointer went between.
        stroke.samples = stroke.tool == .box || stroke.tool == .arrow ? [samples[0],samples.last!] : samples
        samples = []
        // A quick stroke can finish before layout. Commit its entire path
        // synchronously. A segmented stroke is replaced by add() below.
        if let snap { stroke = snap }
        else if penDirty && !cancel && !segmented && stroke.variable {
            let outline = inkPath(for: stroke)
            tip?.path = outline; halo?.path = outline
        } else if penDirty && !cancel && !segmented {
            // Extend the already drawn path in place. No temporary tangent
            // or second path copy is needed once the pen is up.
            let path = tipPath
            for i in nextCorner..<stroke.samples.count {
                let control = stroke.samples[i-1].point
                path.addQuadCurve(to:midpoint(control,stroke.samples[i].point),control:control)
            }
            path.addLine(to:stroke.samples.last!.point)
            tip?.path = path
            halo?.path = path
        }
        penDirty = false
        pending = nil; tip = nil; halo = nil
        // A click with the box or arrow tool is not a shape.
        let speck = (stroke.tool == .box || stroke.tool == .arrow) &&
            hypot(stroke.bounds.width, stroke.bounds.height)*zoom < 4
        if cancel || speck {
            wet.removeFromSuperlayer()
            changed()
            return
        }
        let updateControls = marks.isEmpty || done.isEmpty || !undone.isEmpty
        if stroke.tool == .laser {
            let trail = wet
            CATransaction.begin()
            CATransaction.setAnimationDuration(0.34)
            CATransaction.setCompletionBlock { trail.removeFromSuperlayer() }
            trail.opacity = 0
            CATransaction.commit()
        } else {
            if assist && !stroke.assisted { stroke.assist(zoom: zoom) }
            if !stroke.assisted && !segmented {
                // Reuse the visible shape. In long strokes, collapse the temporary
                // sections to a single path so scrolling cost stays bounded.
                commit(wet, stroke)
            } else {
                immediately {
                    wet.removeFromSuperlayer()
                    add(stroke)
                }
            }
        }
        save(stroke)
        if updateControls { changed() }
    }

    func add(_ stroke: Stroke) {
        let item = inkLayer(stroke, screen: screen, scale: window?.backingScaleFactor ?? 2)
        // An agent can draw while the person's pen is down. Their open stroke
        // is saved later, so it stays on top here as well.
        if pending != nil, wet.superlayer === board { board.insertSublayer(item, below: wet) }
        else { board.addSublayer(item) }
        commit(item, stroke)
    }

    private func commit(_ layer: CALayer, _ stroke: Stroke) {
        layer.setValue(Mark(stroke), forKey: "graphoMark")
        undone.removeAll()
        marks.append(layer)
        done.append(.mark(layer))
    }

    func save(_ stroke: Stroke) {
        revision += 1
        if stroke.tool != .laser, let layer = marks.last { describe(layer) }
        if stroke.tool == .pen { penCommitted?() }
        let surface = surface, size = bounds.size, camera = view, stamp = clock()
        let row = { stroke.message(surface: surface, size: size, view: camera, ms: stamp) }
        rowsSent?([row()])
        ledger?.send(row)
    }

    func describe(_ layer: CALayer) {
        let stroke = mark(layer).stroke, r = stroke.bounds
        var info: Message = ["kind": stroke.tool.rawValue, "bounds": [r.minX,r.minY,r.width,r.height],
                             "center": [r.midX,r.midY], "ms": stroke.samples.last?.ms ?? clock()]
        if stroke.tool == .arrow, let end = stroke.samples.last { info["tip"] = [end.point.x,end.point.y] }
        if stroke.tool == .text { info["text"] = stroke.text }
        if stroke.tool == .pen {
            info["loop"] = stroke.samples.count <= 4096 &&
                isLoop(stroke.samples.map(\.point), in:r, unit:stroke.scale)
        }
        layer.setValue(info, forKey: "graphoTarget")
    }

    func edit(_ command: String, reason: String? = nil) {
        commitText()
        gesture.reset(); mouseDrawing = false
        if command == "undo", pending != nil || moving != nil || marquee != nil { end(cancel: true); return }
        end(cancel: true)
        var count=1
        switch command {
        case "undo":
            guard let last = done.popLast() else { return }
            undone.append(last)
            switch last {
            case .erase(let items):
                var rows = Rows()
                immediately {
                    for item in items.reversed() {
                        for _ in item.pieces { take(item.index, pieces: 0, &rows) }
                        bring(item.layer, to: item.index, &rows)
                    }
                }
                publish(rows)
                return
            case .removed(let removal):
                bringBack(removal)
                return
            case .move(let layers, let by):
                shift(layers, by: CGPoint(x: -by.x, y: -by.y))
                return
            case .label(let layer, let old, _):
                relabel(layer, old)
                return
            case .again: return // Redoing one leaves an ordinary step to undo.
            case .group(let layers):
                marks.removeLast(layers.count)
                layers.forEach { $0.removeFromSuperlayer() }
                count = layers.count
            case .mark(let item):
                marks.removeLast()
                item.removeFromSuperlayer()
                // An accepted idea is one step. It is contiguous in history.
                while let group=item.name, case .mark(let prior)? = done.last, prior.name==group {
                    undone.append(done.removeLast())
                    marks.removeLast()
                    prior.removeFromSuperlayer();count += 1
                }
                if let group = item.name { agentUndone?(group) }
            }
        case "redo":
            guard let next = undone.popLast() else { return }
            done.append(next)
            switch next {
            case .erase(let items):
                var rows = Rows()
                immediately {
                    for item in items {
                        take(item.index, pieces: item.pieces.count, &rows)
                        for (i, piece) in item.pieces.enumerated() { bring(piece, to: item.index+i, &rows) }
                    }
                }
                publish(rows)
                return
            case .removed: return // Undoing one leaves an ordinary erase to redo.
            case .again(let layers):
                done[done.count-1] = layers.count == 1 ? .mark(layers[0]) : .group(layers)
                var groups = [Rows]()
                immediately {
                    for layer in layers { groups.append(drawAgain(layer, at: marks.count)) }
                }
                publish(groups: groups)
                return
            case .move(let layers, let by):
                shift(layers, by: by)
                return
            case .label(let layer, _, let new):
                relabel(layer, new)
                return
            case .group(let layers):
                immediately { layers.forEach { board.addSublayer($0); marks.append($0) } }
                count = layers.count
            case .mark(let item):
                immediately {
                    board.addSublayer(item); marks.append(item)
                    while let group=item.name, case .mark(let layer)? = undone.last, layer.name==group {
                        done.append(undone.removeLast())
                        board.addSublayer(layer); marks.append(layer);count += 1
                    }
                }
            }
        case "clear":
            Set(marks.compactMap(\.name)).forEach { agentUndone?($0) }
            marks.forEach { $0.removeFromSuperlayer() }
            marks.removeAll(); done.removeAll(); undone.removeAll(); erasedInk.removeAll()
        default: return
        }
        var event: Message = ["action": command, "surface": surface, "ms": clock()]
        if let reason { event["reason"] = reason }
        revision += 1
        for _ in 0..<count { ledger?.submit(event) }
        changed()
    }

    // MARK: Deletions from an earlier visit to a page

    /// The latest deletions, with what was drawn after them. Opening a page
    /// again starts a new journal, so its undo steps would be lost otherwise.
    var removals: [Removal] {
        var found = [Removal](), left = marks.count
        for edit in done.reversed() where found.count < 20 {
            switch edit {
            case .erase(let items):
                found.append(Removal(marks: items.map {
                    Removed(stroke: mark($0.layer).stroke, name: $0.layer.name, index: $0.index, pieces: $0.pieces.count)
                }, after: left))
                left += items.count-items.reduce(0) { $0+$1.pieces.count }
            case .removed(let removal): found.append(removal)
            case .mark: left -= 1
            case .group(let layers): left -= layers.count
            case .move, .label, .again: break // These keep every mark's place.
            }
        }
        return found.reversed()
    }
    /// Marks taken back by undo can still be redone. Other redo steps change
    /// marks that will be loaded again, and take no drawing with them.
    var memory: PageMemory {
        PageMemory(removals: removals, undrawn: undone.compactMap {
            switch $0 {
            case .mark(let layer): return [layer]
            case .group(let layers), .again(let layers): return layers
            default: return nil
            }
        }, count: marks.count)
    }
    /// Only for the page it was taken from, with the same marks on it.
    func remember(_ memory: PageMemory) {
        // Holding the paper to pan it while the page loads is fine.
        guard marks.count == memory.count, !restoring, !dragging, !editing else { return }
        if !memory.removals.isEmpty { recall(memory.removals) }
        undone = memory.undrawn.map(Edit.again)
        changed()
    }
    /// Each mark on the page is one step. The latest deletion goes below the
    /// marks drawn after it, and older ones wait until it is undone.
    private func recall(_ removals: [Removal]) {
        done = removals.dropLast().map(Edit.removed)
        let split = min(removals.last?.after ?? 0, marks.count)
        done += marks[..<split].map(Edit.mark)
        if let last = removals.last { done.append(.removed(last)) }
        done += marks[split...].map(Edit.mark)
    }
    /// The new journal has never seen these marks, so they are drawn again.
    private func bringBack(_ removal: Removal) {
        // Drawing clears the journal's own redo steps, so marks undone before
        // this one are drawn again too if they are redone. Rewording one of
        // those again must not count as a new typed request either.
        let later = undone.dropLast().map { edit -> Edit in
            switch edit {
            case .mark(let layer): return .again([layer])
            case .group(let layers): return .again(layers)
            case .label(let layer, var old, var new):
                old.typed = false; new.typed = false
                return .label(layer, old, new)
            default: return edit
            }
        }
        var groups = [Rows](), steps = [Erased]()
        immediately {
            for item in removal.marks.reversed() {
                let pieces = Array(marks[item.index..<item.index+item.pieces])
                var rows = Rows()
                for _ in pieces { take(item.index, pieces: 0, &rows) }
                groups += rows.map { [$0] }
                let layer = inkLayer(item.stroke, screen: screen, scale: (window?.backingScaleFactor ?? 2)*max(1,zoom))
                layer.setValue(Mark(item.stroke), forKey: "graphoMark")
                layer.name = item.name
                describe(layer)
                groups.append(drawAgain(layer, at: item.index))
                steps.insert(Erased(layer: layer, index: item.index, pieces: pieces), at: 0)
            }
        }
        recall(done.compactMap { if case .removed(let earlier) = $0 { return earlier } else { return nil } })
        undone = later + [.erase(steps)]
        publish(groups: groups)
    }

    func restore(_ rows: [Message]) {
        restoring = false
        revision += 1
        immediately {
            for row in rows {
                if let mark=Stroke.restored(row) { add(mark);marks.last?.name=row["agent_batch"] as? String }
            }
        }
        if let state = rows.last?["view"] as? [Double], state.count == 3 {
            view = Viewport(origin: CGPoint(x: state[0], y: state[1]), zoom: state[2])
            transform()
        }
        changed()
    }

    func reset() {
        restoring = false
        select([])
        revision = 0
        editor?.removeFromSuperview(); editor = nil
        cancelInput()
        hand = false; grabbing = false; releaseGrab()
        viewUpdate?.cancel()
        viewUpdate = nil
        board.sublayers = nil
        view = Viewport()
        boardScale = 1
        wasAtHome = true
        marks.removeAll(); done.removeAll(); undone.removeAll(); erasedInk.removeAll()
        immediately { board.setAffineTransform(.identity) }
        updateGrid()
        needsDisplay = true
    }

    // MARK: Labels

    private func open(at point: CGPoint) {
        present(Stroke(tool: .text, samples: [Sample(point,clock())], color: color, width: paperUnits(width),
                       scale: paperUnits(1), fontSize: labelFontSize), replacing: nil)
    }
    private func open(_ layer: CALayer, at local: CGPoint) {
        // Keep the words inside the box they name, and in its middle if they were there.
        let box = titled(layer).map { mark($0).box }, words = mark(layer)
        let middle = box.map { hypot($0.midX-words.box.midX, $0.midY-words.box.midY) < words.stroke.fontSize/3 } ?? false
        select([])
        immediately { layer.isHidden = true }
        present(words.stroke, replacing: layer, inside: middle ? box : nil, right: box.map { $0.maxX - 12/zoom })
        if let field = editor?.textView {
            let offset = field.characterIndexForInsertion(at: field.convert(local, from: self))
            field.setSelectedRange(NSRange(location: offset, length: 0))
        }
    }
    /// A double-click inside a box writes its label, centered.
    private func write(inBoxAt point: CGPoint, at local: CGPoint) -> Bool {
        guard let box = marks.filter({ mark($0).stroke.tool == .box && mark($0).box.contains(point) })
            .min(by: { mark($0).box.width*mark($0).box.height < mark($1).box.width*mark($1).box.height }) else { return false }
        end(cancel: true)
        // Only the box's own word opens from here, not a note elsewhere in it.
        let inside = labels(of: box)
        if let word = inside.first(where: { titled($0) === box }) { open(word, at: local); return true }
        guard inside.isEmpty else { return false }
        let area = mark(box).box
        guard area.width > 3*labelFontSize else { return false }
        select([])
        present(Stroke(tool: .text, samples: [Sample(CGPoint(x: area.minX, y: area.midY),clock())], color: mark(box).stroke.color,
                       width: paperUnits(width), scale: paperUnits(1), fontSize: labelFontSize), replacing: nil, inside: area)
        return true
    }
    private func present(_ stroke: Stroke, replacing layer: CALayer?, inside box: CGRect? = nil, right edge: CGFloat? = nil) {
        invalidateDraft?()
        // Type up to the visible right edge. Close to it, leave room for words.
        let right = edge ?? box.map { $0.maxX - 12/zoom } ?? view.origin.x + (bounds.width-14)/zoom
        let next = LabelEditor(stroke, replacing: layer, rightEdge: right,
                               room: box.map { $0.width - 12*stroke.scale },
                               color: penColors[stroke.color] ?? NSColor(hex: stroke.color), screen: screen)
        next.done = { [weak self, weak next] in if self?.editor === next { self?.commitText() } }
        next.refused = { [weak self] in self?.status("A label holds \(labelLimit) characters. Nothing was removed.") }
        next.center = box.map { CGPoint(x: $0.midX, y: $0.midY) }
        editor = next
        addSubview(next)
        next.place(view)
        window?.makeFirstResponder(next.textView)
        changed()
    }
    var labelEditor: LabelEditor? { editor }

    @objc func commitText() {
        guard let closing = editor else { return }
        editor = nil
        closing.textView.unmarkText()
        let (text, soft) = closing.result
        closing.removeFromSuperview()
        window?.makeFirstResponder(self)
        if let layer = closing.original {
            immediately { layer.isHidden = false }
            let old = closing.template
            if text.isEmpty {
                var rows = Rows()
                let index = marks.firstIndex { $0 === layer }!
                immediately { take(index, pieces: 0, &rows) }
                done.append(.erase([Erased(layer: layer, index: index, pieces: [])]))
                undone.removeAll()
                publish(rows)
            } else if text != old.text {
                var next = old
                next.text = text; next.soft = soft
                if closing.center != nil {
                    // Multiples of 1/64 add and subtract exactly, as in a drag.
                    func step(_ d: CGFloat) -> CGFloat { (d*64).rounded()/64 }
                    let from = old.samples[0].point, to = closing.settled(text)
                    next.samples = [Sample(CGPoint(x: from.x+step(to.x-from.x), y: from.y+step(to.y-from.y)), old.samples[0].ms)]
                }
                // One pasted, copied or agent-written word keeps the whole label
                // from counting as the person's own request.
                next.typed = old.typed && !closing.pasted
                done.append(.label(layer, old, next))
                undone.removeAll()
                relabel(layer, next)
            } else { changed() }
            return
        }
        if text.isEmpty { changed(); return }
        var label = closing.template
        label.samples = [Sample(closing.settled(text),clock())]
        label.text = text; label.soft = soft
        label.typed = !closing.pasted
        immediately { add(label) }
        save(label)
        changed()
    }

    private func relabel(_ layer: CALayer, _ next: Stroke) {
        var stroke = mark(layer).stroke
        let from = stroke.samples[0].point, to = next.samples[0].point
        stroke.text = next.text; stroke.soft = next.soft; stroke.samples = next.samples
        stroke.typed = next.typed
        immediately { redraw(layer, stroke) }
        let b = stroke.bounds
        var more: Message = ["text": stroke.text, "extent": [b.minX,b.minY,b.maxX,b.maxY]]
        if !stroke.soft.isEmpty { more["soft"] = stroke.soft }
        if stroke.typed { more["typed"] = true }
        let index = marks.firstIndex { $0 === layer }!
        // One row each. A batch may not hold an edit.
        if from != to { publish([row("move", index, ["by": [to.x-from.x,to.y-from.y]])]) }
        publish([row("edit", index, more)])
    }

    // Redraw visible letters for the zoom once it has settled.
    private func sharpenLabels() {
        let scale = (window?.backingScaleFactor ?? 2)*max(1,zoom)
        let area = CGRect(origin: view.origin, size: CGSize(width: bounds.width/zoom, height: bounds.height/zoom))
        immediately {
            for layer in marks where mark(layer).box.intersects(area) { (layer as? LabelLayer)?.sharpen(scale) }
        }
    }

    private func transform() {
        revision += 1
        immediately {
            board.setAffineTransform(CGAffineTransform(scaleX: zoom, y: zoom)
                .translatedBy(x: -view.origin.x, y: -view.origin.y))
        }
        editor?.place(view)
        let previousZoom = boardScale
        updateGrid()
        viewUpdate?.cancel()
        let work = DispatchWorkItem { [weak self] in self?.flushView() }
        viewUpdate = work
        DispatchQueue.main.asyncAfter(deadline: .now()+0.12, execute: work)
        if previousZoom != zoom || wasAtHome != isAtHome {
            boardScale = zoom
            wasAtHome = isAtHome
            changed()
        }
    }
    func flushView() {
        guard viewUpdate != nil else { return }
        viewUpdate?.cancel(); viewUpdate = nil
        sharpenLabels()
        ledger?.submit(["action": "view", "size": [bounds.width,bounds.height], "view": view.value])
    }
    func changeView(to origin: CGPoint) {
        view.origin = origin
        transform()
    }
    func resetTestView() {
        viewUpdate?.cancel()
        viewUpdate = nil
        view = Viewport()
        immediately { board.setAffineTransform(.identity) }
        updateGrid()
    }
    func home() { view = Viewport(); transform() }
    /// Buttons and keys zoom around the middle of the visible paper.
    func zoom(by factor: CGFloat) {
        magnify(by: factor, at: CGPoint(x: bounds.midX, y: bounds.midY))
    }
    func magnify(by factor: CGFloat, at point: CGPoint) {
        guard !screen, !dragging, factor.isFinite, factor > 0 else { return }
        view.magnify(by: factor, at: point)
        // Repeated steps land back on exactly 100%.
        if abs(view.zoom - 1) < 0.005 { view.magnify(by: 1/view.zoom, at: point); view.zoom = 1 }
        transform()
    }
    override func scrollWheel(with event: NSEvent) {
        guard !screen else { return }
        let point = convert(event.locationInWindow, from: nil)
        if event.modifierFlags.contains(.command) {
            let step = event.scrollingDeltaY * (event.hasPreciseScrollingDeltas ? 0.01 : 0.1)
            if step != 0 { magnify(by: exp(max(-0.5, min(step, 0.5))), at: point) }
            return
        }
        let factor: CGFloat = event.hasPreciseScrollingDeltas ? 1 : 16
        scroll(by: CGPoint(x: event.scrollingDeltaX*factor, y: event.scrollingDeltaY*factor), pointer: point)
    }
    /// Ink, the eraser and a held mark stay under the pointer as paper moves.
    func scroll(by delta: CGPoint, pointer: CGPoint) {
        changeView(to: CGPoint(x: view.origin.x - delta.x/zoom, y: view.origin.y - delta.y/zoom))
        if dragging { move(pointer) }
    }
    override func magnify(with event: NSEvent) {
        guard !screen, !dragging else { return }
        view.magnify(by: 1+event.magnification, at: convert(event.locationInWindow, from: nil))
        transform()
    }

    /// Hand tool for the paper only. Keep pan gestures out of the ink history.
    var hand = false { didSet { window?.invalidateCursorRects(for: self) } }
    var grabbing = false { didSet { window?.invalidateCursorRects(for: self) } }
    private var grip: CGPoint?
    private var middleDrag = false
    private func grab(_ point: CGPoint, middle: Bool) {
        guard !screen, !dragging else { return }
        invalidateDraft?()
        commitText()
        grip = point
        middleDrag = middle
        NSCursor.closedHand.set()
    }
    func pan(from point: CGPoint, to next: CGPoint) {
        guard !screen else { return }
        changeView(to: CGPoint(x: view.origin.x+(point.x-next.x)/zoom,
                               y: view.origin.y+(point.y-next.y)/zoom))
    }
    private func dragPaper(_ event: NSEvent) {
        guard let grip else { return }
        let p = convert(event.locationInWindow, from: nil)
        pan(from: grip, to: p)
        self.grip = p
    }
    func releaseGrab() {
        guard grip != nil else { return }
        grip = nil
        flushView()
        window?.invalidateCursorRects(for: self)
    }
    override func otherMouseDown(with event: NSEvent) {
        if event.buttonNumber == 2 { grab(convert(event.locationInWindow, from: nil), middle: true) }
    }
    override func otherMouseDragged(with event: NSEvent) {
        if middleDrag && event.buttonNumber == 2 { dragPaper(event) }
    }
    override func otherMouseUp(with event: NSEvent) {
        if middleDrag && event.buttonNumber == 2 { releaseGrab() }
    }
    override func selectAll(_ sender: Any?) { if accepts() { chooseAll() } }
    override func rightMouseDown(with event: NSEvent) {
        guard !editing, accepts() else { return }
        // During a drag it cancels that drag, and never an earlier step.
        if isBusy {
            let steps = done.count
            if pending != nil || moving != nil || marquee != nil { edit("undo") }
            else { end(cancel: true); if done.count > steps { edit("undo") } }
            return
        }
        NSMenu.popUpContextMenu(contextMenu(at: view.world(convert(event.locationInWindow, from: nil))), with: event, for: self)
    }
    override func mouseDown(with event: NSEvent) {
        let pos = convert(event.locationInWindow, from: nil)
        placing = nil
        if grabbing || hand { grab(pos, middle: false); return }
        stopTouch()
        // Clicking away only places the label, and dragging draws too. The second half of the
        // double-click that opened it leaves it open.
        // The press moved the keyboard to the paper, so give it back.
        if editing {
            if event.clickCount < 2 {
                commitText()
                if tool != .text { placing = (pos, event.modifierFlags) }
            } else { window?.makeFirstResponder(editor?.textView) }
            return
        }
        window?.makeFirstResponder(self)
        if event.clickCount == 2, tool == .grab, let label = label(at: view.world(pos)) { open(label, at: pos); return }
        if event.clickCount == 2, tool == .grab || tool == .box, write(inBoxAt: view.world(pos), at: pos) { return }
        press(pos, event.modifierFlags)
    }
    private func press(_ pos: CGPoint, _ flags: NSEvent.ModifierFlags) {
        begin(pos, pointing: flags.contains(.shift), alone: flags.contains(.command))
        mouseDrawing = dragging
        armHold()
    }
    override func mouseDragged(with event: NSEvent) {
        if grip != nil && !middleDrag { dragPaper(event); return }
        let pos = convert(event.locationInWindow, from: nil)
        if let start = placing, !editing, hypot(pos.x-start.at.x, pos.y-start.at.y) >= 3 {
            placing = nil
            press(start.at, start.flags)
        }
        if mouseDrawing { move(pos) }
    }
    override func mouseUp(with event: NSEvent) {
        placing = nil
        if grip != nil && !middleDrag { releaseGrab(); return }
        if mouseDrawing {
            mouseDrawing = false
            let p = convert(event.locationInWindow, from: nil)
            let crossed = pending != nil && !screen && !bounds.contains(p)
            move(p); end()
            if crossed { reachedEdge() }
        }
    }

    private func global(_ point: CGPoint) -> CGPoint? {
        guard let window, let screen = NSScreen.screens.first else { return nil }
        let p = window.convertPoint(toScreen: convert(point, to: nil))
        return CGPoint(x: p.x, y: screen.frame.maxY - p.y)
    }
    private var pointer: CGPoint {
        guard let window else { return CGPoint(x:bounds.midX, y:bounds.midY) }
        return convert(window.mouseLocationOutsideOfEventStream, from:nil)
    }

    // Do not hide, detach or capture the system pointer. Only reposition it
    // on the frontmost drawing overlay, never while another app has focus.
    private func follow(_ tip: CGPoint) {
        guard screen, NSApp.isActive, window?.isKeyWindow == true, window?.ignoresMouseEvents == false,
              let location = global(tip) else { return }
        CGWarpMouseCursorPosition(location)
    }

    func cancelInput() {
        placing = nil
        gesture.reset()
        end(cancel: true)
    }

    func stopTouch() {
        if gesture.drawing { end(cancel: true) }
        gesture.reset()
    }

    func receive(_ contacts: [ScreenGesture.Finger], pointing: Bool = false,
                 cancelled: Bool = false, testAnchor: CGPoint? = nil) {
        guard screen, window?.ignoresMouseEvents != true, tool != .text, !editing, !mouseDrawing else { return }
        let action = gesture.accept(contacts, pointer: testAnchor ?? pointer,
                                    bounds: bounds.insetBy(dx:1,dy:1), cancelled: cancelled)
        func track(_ point: CGPoint) {
            if testAnchor == nil { follow(point) }
        }
        switch action {
        case .none: break
        case .begin(let anchor,let tip):
            begin(anchor, pointing: pointing)
            move(tip)
            armHold()
            // Publish the anchor before the system cursor follows it.
            publishPen()
            track(tip)
        case .aim(let tip): track(tip)
        case .draw(let tip): move(tip); track(tip)
        case .finish: end()
        case .cancel: end(cancel: true)
        }
    }

    private func touches(_ event: NSEvent) {
        guard screen, window?.isKeyWindow == true, window?.ignoresMouseEvents == false, NSApp.isActive else { return }
        let contacts = event.touches(matching: .touching, in: self).compactMap { touch -> ScreenGesture.Finger? in
            guard !touch.isResting, let id = touch.identity as? AnyHashable else { return nil }
            return .init(id: id, position: touch.normalizedPosition, size: touch.deviceSize)
        }
        receive(contacts, pointing: event.modifierFlags.contains(.shift))
    }
    override func touchesBegan(with event: NSEvent) { touches(event) }
    override func touchesMoved(with event: NSEvent) { touches(event) }
    override func touchesEnded(with event: NSEvent) { touches(event) }
    override func touchesCancelled(with event: NSEvent) { stopTouch() }
}

// The Edit menu acts on the page unless a label is being typed.
extension Canvas: NSMenuItemValidation {
    @objc func undo(_ sender: Any?) { if accepts() { edit("undo") } }
    @objc func redo(_ sender: Any?) { if accepts() { edit("redo") } }
    @objc func copy(_ sender: Any?) { if accepts() { copyImage() } }
    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        guard accepts() else { return false }
        switch item.action {
        case #selector(undo(_:)): return canUndo
        case #selector(redo(_:)): return canRedo
        case #selector(copy(_:)): return !selection.isEmpty
        case #selector(selectAll(_:)): return !marks.isEmpty
        default: return true
        }
    }
}

extension Canvas {
    /// Visible marks from back to front, for diagnostics.
    var inventory: [(layer: CALayer, stroke: Stroke)] { marks.map { ($0, mark($0).stroke) } }
    /// Something is off the page already, but is only saved when the drag ends.
    var isErasing: Bool { eraserAt != nil && cuts.values.contains { $0.touched } }
    /// The page no longer shows the old words of an open label. They are saved
    /// until it closes.
    var isRewording: Bool {
        guard let editor, editor.original != nil else { return false }
        return editor.result.text != editor.template.text
    }
    var isBusy: Bool { restoring || dragging || grip != nil || editing || mouseDrawing }
    var paperRect: [Double] {
        [view.origin.x,view.origin.y,bounds.width/zoom,bounds.height/zoom]
    }

    // Use the same raw samples and closure tolerance for discovery and pointing.
    // An overdrawn ellipse can end a little past its start. Area and travel
    // still rule out retraced lines and scribbles.
    private func isLoop(_ points:[CGPoint], in r:CGRect, unit:CGFloat) -> Bool {
        let short = min(r.width,r.height)
        // Judge the gap by width and height, as the saved timeline does. A wide
        // circle often runs well past its start.
        guard points.count >= 8, short >= 10*unit, let a = points.first, let b = points.last,
              hypot(b.x-a.x,b.y-a.y) <= max(10*unit,short*0.42) ||
              hypot((b.x-a.x)/r.width,(b.y-a.y)/r.height) <= 0.32 else { return false }
        var area:CGFloat = 0, prev = b, length:CGFloat = 0
        for p in points {
            area += (p.x-prev.x)*(p.y+prev.y)
            length += hypot(p.x-prev.x,p.y-prev.y)
            prev = p
        }
        return abs(area)/2 >= r.width*r.height*0.42 && length <= (r.width+r.height)*2.6
    }

    // Follow only the latest human pen path. A segmented mouse drag can produce
    // several small adjoining strokes. Never jump over an unrelated mark. Words
    // typed after the circle can be the request to point at it, so skip those.
    var latestLoop: CGRect? {
        guard let index = marks.lastIndex(where: { $0.name == nil && !mark($0).stroke.typed }) else { return nil }
        var points = [CGPoint]()
        var next: Int?
        var r = CGRect.null
        for layer in marks[...index].suffix(24).reversed() {
            guard layer.name == nil, let info = layer.value(forKey:"graphoTarget") as? Message,
                  info["kind"] as? String == "pen", let time = info["ms"] as? Int,
                  let rect = info["bounds"] as? [CGFloat], rect.count == 4 else { return nil }
            r = r.union(CGRect(x:rect[0],y:rect[1],width:rect[2],height:rect[3]))
            if let next, !(0...1800).contains(next - time) { return nil }
            let stroke = mark(layer).stroke
            guard points.count + stroke.samples.count <= 4096 else { return nil }
            let part = stroke.samples.map(\.point)
            guard let end = part.last, part.count >= 2, points.count + part.count <= 4096 else { return nil }
            if let start = points.first, hypot(end.x-start.x,end.y-start.y) > 3/zoom { return nil }
            points.insert(contentsOf:part,at:0)
            next = time
            // For joined drags require a close join at both ends, too.
            // Otherwise the penultimate segment can look like a full oval.
            if points.count > part.count, let a = points.first, let b = points.last,
               hypot(a.x-b.x,a.y-b.y) > max(4/zoom, min(r.width,r.height)*0.08) { continue }
            if isLoop(points, in:r, unit:stroke.scale) { return r }
        }
        return nil
    }

    func pointer(to r:CGRect, avoiding avoid:CGRect?) throws -> Message {
        let visible = CGRect(origin:view.origin,size:CGSize(width:bounds.width/zoom,height:bounds.height/zoom))
        let gap = max(7/zoom,4)
        let pad = max(12,4/zoom)
        let directions:[CGPoint] = [CGPoint(x:-1,y:0), CGPoint(x:1,y:0), CGPoint(x:0,y:-1), CGPoint(x:0,y:1)]
        if visible.contains(r) && avoid?.intersects(r) != true {
            for len in [80/zoom,40/zoom] where len > 6 {
                for d in directions {
                    let tip = CGPoint(x:r.midX+d.x*(r.width/2+gap),y:r.midY+d.y*(r.height/2+gap))
                    let from = CGPoint(x:tip.x+d.x*len,y:tip.y+d.y*len)
                    let box = CGRect(x:min(tip.x,from.x)-pad,y:min(tip.y,from.y)-pad,
                                     width:abs(d.x)*len+2*pad,height:abs(d.y)*len+2*pad)
                    if visible.contains(box) && avoid?.intersects(box) != true {
                        return ["kind":"arrow","x":from.x,"y":from.y,"x2":tip.x,"y2":tip.y]
                    }
                }
            }
        }
        throw fail("Keep the circle in view and clear of the controls.")
    }

    // Validate the entire batch against the active surface before adding any ink.
    func suggestion(_ records: [Message]) throws -> [Stroke] {
        let visible=CGRect(origin:view.origin,size:CGSize(width:bounds.width/zoom,height:bounds.height/zoom))
        let stamp=clock()
        var strokes=[Stroke]()
        let unit = paperUnits(1)
        let invalid = fail("Use visible coordinates for pen paths, boxes, arrows and short labels.")
        func number(_ m:Message,_ name:String)throws -> CGFloat {
            guard let v=m[name] as? NSNumber, CFGetTypeID(v) != CFBooleanGetTypeID(),
                  v.doubleValue.isFinite, abs(v.doubleValue)<1_000_000 else { throw invalid }
            return v.doubleValue
        }
        var penPoints = 0
        for m in records {
            if m["kind"] as? String == "pen" {
                guard m.count == 2, let points = m["points"] as? [[NSNumber]],
                      (2...128).contains(points.count), penPoints + points.count <= 512 else {
                    throw fail("Use 2–128 [x,y] pairs per pen stroke and at most 512 points per suggestion.")
                }
                penPoints += points.count
                var samples = [Sample]()
                for pair in points {
                    guard pair.count == 2, pair.allSatisfy({
                        CFGetTypeID($0) != CFBooleanGetTypeID() && $0.doubleValue.isFinite && abs($0.doubleValue) < 1_000_000
                    }) else { throw invalid }
                    let p = CGPoint(x:pair[0].doubleValue, y:pair[1].doubleValue)
                    guard visible.contains(p) else { throw invalid }
                    if samples.last?.point != p { samples.append(Sample(p,stamp)) }
                }
                guard samples.count > 1 else { throw invalid }
                strokes.append(Stroke(tool:.pen, samples:samples, color:palette[1], width:paperUnits(3), scale:unit))
                continue
            }
            guard let kind=m["kind"] as? String, ["box","arrow","label"].contains(kind) else { throw invalid }
            var keys:Set<String>=["kind","x","y"]
            if kind != "label" {keys.formUnion(["x2","y2"])}
            if kind == "label" || (kind == "box" && m["text"] != nil) {keys.insert("text")}
            guard keys==Set(m.keys) else { throw invalid }
            let a=CGPoint(x:try number(m,"x"),y:try number(m,"y"))
            var box:CGRect?
            if kind != "label" {
                let b=CGPoint(x:try number(m,"x2"),y:try number(m,"y2"))
                let outline=Stroke(tool:kind=="box" ? .box:.arrow,samples:[Sample(a,stamp),Sample(b,stamp)],color:palette[1],width:paperUnits(3),scale:unit)
                let r=outline.bounds
                guard visible.contains(a), visible.contains(b), hypot(a.x-b.x,a.y-b.y)>4*unit else {throw invalid}
                if kind=="box" {
                    guard min(r.width,r.height)>=12*unit else {throw invalid}
                    box=r
                }
                strokes.append(outline)
            }
            if m["text"] != nil {
                guard let text=m["text"] as? String, !text.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty,
                      text.utf8.count<=400, text.count<=100, text.rangeOfCharacter(from:.controlCharacters)==nil else {throw invalid}
                var label=Stroke(tool:.text,samples:[Sample(a,stamp)],color:palette[1],width:paperUnits(3),text:text,
                                 scale:unit,fontSize:labelFontSize)
                if let box {
                    let size=label.bounds.size
                    guard size.width+12*unit <= box.width, size.height+6*unit <= box.height else {throw fail("Make the box larger so the label fits.")}
                    label.samples=[Sample(CGPoint(x:box.midX-size.width/2,y:box.midY-size.height/2),stamp)]
                }
                guard visible.contains(label.bounds) else {throw invalid}
                strokes.append(label)
            }
        }
        return strokes
    }

    // Preview layers never enter the undo stack or the live reader.
    func previewSuggestion(_ strokes: [Stroke], draft: Bool = false) -> CALayer {
        let preview = CALayer()
        let scale = (window?.backingScaleFactor ?? 2) * max(1, zoom)
        immediately {
            preview.opacity = draft ? 0.72 : 0.84
            for stroke in strokes {
                let ink = inkLayer(stroke, screen:screen, scale:scale)
                preview.addSublayer(ink)
                // Only the preview traces in. The entire path is immediately reviewable.
                if stroke.tool == .pen, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
                    let trace = CABasicAnimation(keyPath:"strokeEnd")
                    trace.fromValue = 0
                    trace.toValue = 1
                    trace.duration = 0.08
                    trace.timingFunction = CAMediaTimingFunction(name:.easeOut)
                    ink.add(trace,forKey:"pen")
                    ink.sublayers?.forEach { $0.add(trace,forKey:"pen") }
                }
            }
            board.addSublayer(preview)
        }
        if !draft { revision += 1 }
        return preview
    }

    func applySuggestion(_ group:[Stroke],batch:String)->[Message] {
        let stamp=clock()
        var rows=[Message]()
        immediately {
            for var stroke in group {
                // Time kept ink at the human's decision, after intervening edits.
                stroke.samples = stroke.samples.map { Sample($0.point, stamp, $0.nib) }
                add(stroke)
                marks.last?.name=batch
                var row=stroke.message(surface:surface,size:bounds.size,view:view,ms:stamp)
                row["source"]="agent"; row["agent_batch"]=batch
                rows.append(row)
            }
        }
        revision += 1
        changed()
        return rows
    }
}
