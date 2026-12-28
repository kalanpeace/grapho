import AppKit
import QuartzCore

extension SketchApp {
    func verifyInkControls() {
        let original = (paper.tool, paper.color, paper.width, paper.eraserRadius)
        choose(.pen)
        let panel = InkPanel(self)
        func checkLayout(_ view: NSView) {
            for child in view.subviews {
                precondition(view.bounds.contains(child.frame))
            }
        }
        let controls = panel.view.subviews
        checkLayout(panel.view)
        let buttons = controls.compactMap { $0 as? NSButton }
        let colors = buttons.filter { $0.toolTip == "Blue" || $0.toolTip == "Black" }
        let widths = buttons.filter { $0.toolTip?.hasSuffix(" pt") == true }
        let hold = buttons.first { $0.title == "Draw and hold" }!
        let feel = controls.compactMap { $0 as? NSSegmentedControl }.first!
        precondition(colors.count == 2 && widths.count == 3)
        func chooseFeel(_ n: Int) {
            feel.selectedSegment = n
            precondition(feel.sendAction(feel.action, to: feel.target))
        }
        colors[1].performClick(nil); widths[2].performClick(nil)
        chooseFeel(1); hold.performClick(nil)
        for canvas in [paper,overlay] {
            precondition(canvas.color == palette[1] && canvas.width == 6 && !canvas.naturalInk && !canvas.drawAndHold)
        }
        hold.performClick(nil); chooseFeel(0)
        colors[0].performClick(nil); widths[1].performClick(nil)
        choose(.eraser)
        let eraser = InkPanel(self)
        checkLayout(eraser.view)
        let sizes = eraser.view.subviews.compactMap { $0 as? NSButton }.filter { $0.toolTip?.hasSuffix(" eraser") == true }
        precondition(sizes.count == 3)
        sizes[2].performClick(nil)
        precondition(overlay.eraserRadius == eraserSizes[2].radius && paper.eraserRadius == overlay.eraserRadius)
        let reach = eraser.view.subviews.compactMap { $0 as? NSSegmentedControl }.first!
        for whole in [true, false] {
            reach.selectedSegment = whole ? 1 : 0
            precondition(reach.sendAction(reach.action, to: reach.target))
            precondition(paper.erasesWhole == whole && overlay.erasesWhole == whole)
        }
        for canvas in [paper,overlay] {
            precondition(canvas.naturalInk && canvas.drawAndHold)
            canvas.color = original.1; canvas.width = original.2; canvas.eraserRadius = original.3
        }
        choose(original.0)
        print("Native controls verified for both surfaces, including Natural, Uniform, hold and eraser size.")
    }

    func verifyNaturalInk() {
        for screen in [false,true] {
            let canvas = Canvas(screen: screen)
            canvas.frame = CGRect(x: 0,y: 0,width: 850,height: 600)
            canvas.assist = false
            var now = 0
            canvas.clock = { now }
            window.contentView!.addSubview(canvas)
            defer { canvas.removeFromSuperview() }
            let points = (0...256).map { i -> CGPoint in
                let noise: CGFloat = [0.4,0.35,-0.25,-0.45,0.3,0.2,-0.4][i%7]
                return CGPoint(x: 90 + CGFloat(2*i), y: 180+noise)
            }
            func draw(natural: Bool) -> Stroke {
                canvas.naturalInk = natural
                now = 0
                canvas.begin(points[0])
                for i in 1..<points.count {
                    now += i < 128 ? 20 : 2
                    canvas.move(points[i])
                    if i % 13 == 0 || i == 256 {
                        CATransaction.flush()
                        let root = canvas.board.sublayers!.last as! CAShapeLayer
                        let current = root.sublayers?.last as? CAShapeLayer ?? root
                        precondition(current.path?.currentPoint == points[i])
                    }
                }
                canvas.end()
                let stroke = canvas.inventory.last!.stroke
                precondition(stroke.samples.first!.point == points.first && stroke.samples.last!.point == points.last)
                let path = (canvas.inventory.last!.layer as! CAShapeLayer).path
                canvas.add(stroke)
                precondition(path != nil && path == (canvas.inventory.last!.layer as! CAShapeLayer).path)
                canvas.edit("undo")
                return stroke
            }
            let old = draw(natural: false)
            canvas.edit("clear")
            let ink = draw(natural: true)
            precondition(ink.samples.map(\.point) == points)
            precondition(!old.variable && ink.variable && old.samples.map(\.ms) == ink.samples.map(\.ms))
            precondition(ink.samples[120].nib > ink.samples[240].nib + 36)
            // Compare the actual flattened quadratic centerlines, not raw input noise.
            func rms(_ s: Stroke) -> Double {
                let line = s.runs[0].samples
                let error = line.reduce(0.0) { sum, p in sum + pow(Double(p.point.y)-180,2) }
                return sqrt(error / Double(line.count))
            }
            precondition(rms(ink) < rms(old) * 0.90)
            if !screen {
                print(String(format: "Pen fixture: centerline RMS %.4f -> %.4f pt, slow/fast nib %d/%d.", rms(old),rms(ink),ink.samples[120].nib,ink.samples[240].nib))
            }
            canvas.tool = .eraser
            canvas.begin(CGPoint(x: 350, y: 180)); canvas.end()
            precondition(canvas.inventory.count == 2 && canvas.inventory.allSatisfy { $0.stroke.variable })
            canvas.edit("undo")
            precondition(canvas.inventory.first!.stroke.samples.map(\.nib) == ink.samples.map(\.nib))
            canvas.edit("clear")
            canvas.tool = .pen
            func start(_ path: [CGPoint]) {
                canvas.begin(path[0])
                canvas.armHold()
                path.dropFirst().forEach(canvas.move)
            }
            let circle = (0...32).map { i -> CGPoint in
                let angle = CGFloat(i) * .pi / 16
                return CGPoint(x: 300+82*cos(angle),y: 180+61*sin(angle))
            }
            let revision = canvas.revision
            start(circle)
            precondition(canvas.previewHold() && canvas.inventory.isEmpty && canvas.revision == revision)
            canvas.end()
            precondition(canvas.revision == revision+1 && canvas.inventory[0].stroke.assisted)
            precondition(canvas.latestTarget?["loop"] as? Bool == true)
            canvas.edit("undo")
            precondition(!canvas.hasInk)
            canvas.edit("redo")
            precondition(canvas.latestLoop != nil)
            canvas.edit("clear")
            start(circle)
            precondition(canvas.previewHold())
            canvas.move(CGPoint(x: 440,y: 210)); canvas.end()
            precondition(canvas.inventory[0].stroke.variable && !canvas.inventory[0].stroke.assisted)
            canvas.edit("clear")
            let line = [CGPoint(x: 20,y: 20), CGPoint(x: 75,y: 22), CGPoint(x: 140,y: 20)]
            start(line)
            precondition(canvas.previewHold())
            canvas.end(cancel: true)
            precondition(!canvas.hasInk && (canvas.board.sublayers ?? []).isEmpty)
            canvas.drawAndHold = false
            start(line)
            precondition(!canvas.previewHold())
            canvas.end()
            let saved = canvas.inventory[0].stroke
            var row = saved.message(surface: "sketch",size: canvas.bounds.size,view: Viewport(),ms: now)
            precondition(Stroke.restored(row)!.samples.map(\.nib) == saved.samples.map(\.nib))
            row["nib"] = "AAAA"
            precondition(!Stroke.restored(row)!.variable)
            canvas.drawAndHold = true
            canvas.edit("clear")
            let corner = [CGPoint(x: 40,y: 40),CGPoint(x: 100,y: 40),CGPoint(x: 100,y: 100)]
            start(corner)
            precondition(!canvas.previewHold())
            canvas.end()
            precondition(canvas.inventory[0].stroke.samples.map(\.point) == corner)
            canvas.edit("clear")
            start(corner + [CGPoint(x: 40,y: 100),corner[0]])
            precondition(canvas.previewHold())
            canvas.end()
            precondition(canvas.inventory[0].stroke.tool == .box)
            start(line)
            if screen { precondition(canvas.previewHold()) }
            else { RunLoop.current.run(until: Date().addingTimeInterval(0.60)) }
            canvas.end()
            let fitted = canvas.inventory.last!.stroke
            precondition(fitted.assisted && fitted.samples.map(\.point) == [line.first!,line.last!])
        }
        print("Natural ink, eraser, hold, cancel, undo and circle targeting verified on paper and screen.")
    }
}
