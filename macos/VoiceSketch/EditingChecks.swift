import AppKit
import QuartzCore

// Editing checks on private canvases and an isolated test board. They use the
// same entry points as the pointer and keyboard. Test-only, like Diagnostics.
extension SketchApp {
    private func sheet(screen: Bool = false) -> Canvas {
        let test = Canvas(screen: screen)
        test.frame = CGRect(x: 0, y: 0, width: 900, height: 600)
        // The marks in these checks are spaced for the smallest tip.
        test.eraserRadius = eraserSizes[0].radius
        return test
    }
    private func drag(_ canvas: Canvas, _ tool: Tool, _ points: [CGPoint]) {
        canvas.tool = tool
        canvas.begin(points[0])
        points.dropFirst().forEach(canvas.move)
        canvas.end()
    }
    private func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: y) }
    private func near(_ a: CGFloat, _ b: CGFloat, _ slack: CGFloat = 0.02) -> Bool { abs(a-b) <= slack }
    private func box(_ x: CGFloat, _ y: CGFloat = 100, _ side: CGFloat = 100) -> Stroke {
        Stroke(tool: .box, samples: [Sample(at(x,y),0),Sample(at(x+side,y+side),40)], color: palette[0], width: 3)
    }
    private func text(_ value: String, _ x: CGFloat, _ y: CGFloat) -> Stroke {
        Stroke(tool: .text, samples: [Sample(at(x,y),0)], color: palette[0], width: 3, text: value)
    }
    private func line(_ y: CGFloat, from: CGFloat = 100, to: CGFloat = 500) -> Stroke {
        Stroke(tool: .pen, samples: stride(from: from, through: to, by: 5).map { Sample(at($0,y), Int($0)*10) },
               color: palette[2], width: 4)
    }

    func verifyEraser() {
        setvbuf(stdout, nil, _IOLBF, 0)
        for screen in [false, true] {
            // A new canvas starts with the middle size, which clears 32 points plus the ink.
            let fresh = Canvas(screen: screen)
            fresh.frame = CGRect(x: 0, y: 0, width: 900, height: 600)
            precondition(fresh.eraserRadius == 16 && eraserSizes.map(\.radius) == [8,16,28])
            fresh.add(line(100))
            drag(fresh, .eraser, [at(302,60),at(302,140)])
            let gap = fresh.inventory.map(\.stroke)
            precondition(gap.count == 2 && near(gap[0].samples.last!.point.x,284) && near(gap[1].samples[0].point.x,320))

            let test = sheet(screen: screen)
            func layers() -> [CALayer] { test.inventory.map(\.layer) }
            func strokes() -> [Stroke] { test.inventory.map(\.stroke) }
            func inOrder() -> Bool { test.board.sublayers ?? [] == layers() }

            // Through the middle of a pen stroke. The gap is the tip plus the
            // width of the ink, at interpolated points between two samples.
            test.add(line(100))
            let whole = layers()
            drag(test, .eraser, [at(302,60),at(302,140)])
            var cut = strokes()
            precondition(cut.count == 2 && inOrder() && cut.allSatisfy { $0.tool == .pen && $0.width == 4 && $0.color == palette[2] && !$0.smooth })
            precondition(near(cut[0].samples.last!.point.x,292) && near(cut[1].samples[0].point.x,312))
            precondition(cut[0].samples[0].point == at(100,100) && cut[1].samples.last!.point == at(500,100))
            precondition(cut.allSatisfy { $0.samples.allSatisfy { near($0.point.y,100) && near(CGFloat($0.ms),$0.point.x*10,26) } })
            test.edit("undo")
            precondition(layers() == whole && inOrder() && !whole[0].isHidden && strokes()[0].samples.count == 81)
            test.edit("redo")
            precondition(strokes().count == 2 && inOrder())
            // Trim an end of one remainder, then undo both steps in order.
            drag(test, .eraser, [at(500,100)])
            cut = strokes()
            precondition(cut.count == 2 && near(cut[1].samples.last!.point.x,490) && near(cut[1].samples[0].point.x,312))
            test.edit("undo"); test.edit("undo")
            precondition(layers() == whole && !test.canUndo == false)

            // One side of a box. The rest stays one open line without a fill.
            test.add(box(600)); test.add(box(750)); test.add(text("A      A",100,300))
            let before = layers()
            drag(test, .eraser, [at(650,150)])
            precondition(layers() == before)
            drag(test, .eraser, [at(590,150),at(605,150)])
            cut = strokes()
            precondition(cut.count == 4 && cut[1].tool == .pen && cut[2].tool == .box && inOrder())
            let ends = [cut[1].samples[0].point, cut[1].samples.last!.point].map(\.y).sorted()
            precondition(near(ends[0],140.5) && near(ends[1],159.5) && cut[1].bounds.maxX == 700)
            let shape = (screen ? layers()[1].sublayers!.first! : layers()[1]) as! CAShapeLayer
            precondition(shape.fillColor == nil)
            test.edit("undo")
            precondition(layers() == before)
            // One fast drag crosses several marks between two events.
            drag(test, .eraser, [at(400,40),at(400,130),at(890,130)])
            precondition(strokes().filter { $0.tool == .pen }.count >= 5 && !strokes().contains { $0.tool == .box } && inOrder())
            let crossed = layers()
            test.edit("undo"); precondition(layers() == before && inOrder())
            test.edit("redo"); precondition(layers() == crossed && inOrder())
            test.edit("undo")
            // Between the letters nothing happens. Their ink removes the label.
            let label = strokes()[3].bounds
            drag(test, .eraser, [at(label.midX,label.minY-20),at(label.midX,label.maxY+20)])
            precondition(layers() == before)
            drag(test, .eraser, [at(label.minX-20,label.midY),at(label.minX+4,label.midY)])
            precondition(strokes().count == 3 && strokes().allSatisfy { $0.tool != .text })
            test.edit("undo"); precondition(layers() == before && !before[3].isHidden)

            // Sparse, curved ink keeps its exact shape on both sides of a cut.
            test.edit("clear")
            precondition(!test.hasInk && !test.canUndo && !test.canRedo)
            let curve = Stroke(tool: .pen, samples: [at(100,200),at(160,120),at(230,210),at(300,130),at(360,220),at(440,150)]
                .enumerated().map { Sample($1,$0*20) }, color: palette[1], width: 3)
            test.add(curve)
            let visible = layers()[0] as! CAShapeLayer
            let guide = visible.path!.copy(strokingWithWidth: 0.2, lineCap: .round, lineJoin: .round, miterLimit: 1)
            drag(test, .eraser, [at(265,100),at(265,240)])
            precondition(strokes().count == 2)
            for piece in strokes() {
                for i in 1..<piece.samples.count {
                    precondition(guide.contains(between(piece.samples[i-1].point,piece.samples[i].point,0.5)), "Remainder moved")
                }
            }
            // Arrow shafts split. Specks vanish instead of leaving dust.
            test.edit("clear")
            test.add(Stroke(tool: .arrow, samples: [Sample(at(100,100),0),Sample(at(300,100),9)], color: palette[0], width: 3))
            drag(test, .eraser, [at(200,80),at(200,120)])
            precondition(strokes().count == 3)
            test.edit("clear")
            test.add(Stroke(tool: .pen, samples: [Sample(at(100,100),0),Sample(at(111,100),9)], color: palette[0], width: 3))
            drag(test, .eraser, [at(100,100)])
            precondition(!test.hasInk && test.canUndo)
            test.edit("undo"); precondition(strokes().count == 1)

            // Pending ideas stay. One part of an accepted idea can be cut.
            test.edit("clear")
            let idea: [Message] = [["kind":"box","x":700,"y":300,"x2":860,"y2":380,"text":"Queue"]]
            let parts = try! test.suggestion(idea)
            let preview = test.previewSuggestion(parts)
            drag(test, .eraser, [at(690,320),at(880,320)])
            precondition(preview.superlayer === test.board && !test.hasInk)
            preview.removeFromSuperlayer()
            _ = test.applySuggestion(parts, batch: "demo")
            drag(test, .eraser, [at(760,300)])
            precondition(test.inventory.allSatisfy { $0.layer.name == "demo" } && strokes()[0].tool == .pen)
            test.edit("undo"); test.edit("undo")
            precondition(!test.hasInk)
            test.edit("redo"); test.edit("redo")
            precondition(strokes().count == 2 && !test.canRedo)
            test.edit("clear")
            if screen {
                test.add(box(100))
                test.tool = .eraser
                func touch(_ id: Int, _ x: CGFloat) -> ScreenGesture.Finger {
                    .init(id:id, position:CGPoint(x:x,y:0.5), size:CGSize(width:150,height:100))
                }
                func send(_ fingers: [ScreenGesture.Finger]) { test.receive(fingers, testAnchor: at(60,150)) }
                send([touch(1,0.2),touch(2,0.4)]); send([touch(1,0.2)]); send([touch(1,0.4)]); send([])
                precondition(strokes().allSatisfy { $0.tool == .pen } && test.canUndo)
            } else {
                // The tip follows the pointer, not the paper, at any zoom.
                test.add(line(100))
                test.zoom(by: 0.5)
                let p = test.paperRect
                func view(_ q: CGPoint) -> CGPoint { at((q.x-p[0])*0.5,(q.y-p[1])*0.5) }
                drag(test, .eraser, [view(at(300,100))])
                precondition(near(strokes()[0].samples.last!.point.x,282))
                test.home()
                for _ in 0..<5 { test.zoom(by: 1/zoomStep) }
                for _ in 0..<5 { test.zoom(by: zoomStep) }
                precondition(test.zoom == 1)
            }
        }
        // Repeated cuts of a very long stroke, including the first one.
        let test = sheet()
        test.add(Stroke(tool: .pen, samples: (0..<10_000).map { i in
            Sample(at(20+CGFloat(i%800), 300+180*sin(CGFloat(i)/37)), i)
        }, color: palette[0], width: 3))
        test.tool = .eraser
        var times = [Double]()
        func timed(_ work: () -> Void) {
            let start = DispatchTime.now().uptimeNanoseconds
            work()
            times.append(Double(DispatchTime.now().uptimeNanoseconds-start)/1e6)
        }
        timed { test.begin(at(40,300)) }
        for i in 1...200 { timed { test.move(at(40+CGFloat(i)*4, 300+90*sin(CGFloat(i)/9))) } }
        timed { test.end() }
        let pieces = test.inventory.count
        timed { test.edit("undo") }
        precondition(test.inventory.count == 1 && pieces > 50)
        let moves = times[1...200].sorted()
        print(String(format: "10,000-point stroke: first touch %.2f ms, moves median %.2f, p95 %.2f, max %.2f ms, release %.2f ms, undo %.2f ms, %d pieces.",
                     times[0], moves[100], moves[189], moves[199], times[201], times[202], pieces))
        print("Partial eraser: cuts, trims, boxes, arrows, labels, order, undo, redo, touch and zoom verified.")
    }

    func verifyGrab() {
        for screen in [false, true] {
            let test = sheet(screen: screen)
            [line(50), box(100), text("Inside",120,130), text("Outside",400,130), box(600,100,200), box(650,150,60)].forEach(test.add)
            let order = test.inventory.map(\.layer)
            func origin(_ i: Int) -> CGPoint { test.inventory[i].stroke.samples[0].point }
            let start = (0..<6).map(origin)
            let revision = test.revision
            // A click changes nothing. A box by its edge carries its label.
            drag(test, .grab, [at(100,150)])
            precondition(!screen || test.paperRect[0] == 0)
            precondition(test.revision == revision)
            drag(test, .grab, [at(100,150),at(110,160),at(130.3,170.7)])
            let by = at(origin(1).x-start[1].x, origin(1).y-start[1].y)
            precondition(near(by.x,30.3) && near(by.y,20.7) && origin(2) == at(start[2].x+by.x,start[2].y+by.y))
            precondition(origin(0) == start[0] && origin(3) == start[3] && test.inventory.map(\.layer) == order)
            precondition(order.allSatisfy { !$0.isHidden } && (order[2] as! LabelLayer).frame.contains(origin(2)))
            test.edit("undo")
            precondition((0..<6).map(origin) == start && test.canRedo)
            test.edit("redo"); precondition(origin(2) != start[2])
            test.edit("undo")
            // The word in a box takes the box along. With Command it moves alone.
            drag(test, .grab, [at(125,134),at(225,134)])
            precondition(origin(2).x == start[2].x+100 && origin(1).x == start[1].x+100)
            test.edit("undo"); precondition((0..<6).map(origin) == start)
            // Text anywhere on its frame, pen by its ink, the smallest box inside.
            test.begin(at(125,134), alone: true); test.move(at(225,134)); test.end()
            precondition(origin(2).x == start[2].x+100 && origin(1) == start[1])
            drag(test, .grab, [at(252,52),at(252,62)])
            precondition(origin(0).y == start[0].y+10)
            drag(test, .grab, [at(680,180),at(700,180)])
            precondition(origin(5).x == start[5].x+20 && origin(4) == start[4])
            // Cutting a moved mark uses its new place, and undo mixes freely.
            drag(test, .eraser, [at(720,140),at(720,160)])
            precondition(test.inventory[5].stroke.tool == .pen)
            drag(test, .grab, [test.inventory[5].stroke.samples[0].point,at(500,500)])
            for _ in 0..<5 { test.edit("undo") }
            precondition((0..<6).map(origin) == start && test.inventory.map(\.layer) == order)
            for _ in 0..<5 { test.edit("redo") }
            precondition(test.inventory[5].stroke.tool == .pen && !test.canRedo)
            for _ in 0..<5 { test.edit("undo") }
            // A cancelled move leaves no trace.
            test.tool = .grab
            test.begin(at(252,50)); test.move(at(300,200)); test.cancelInput()
            precondition(origin(0) == start[0] && test.inventory.map(\.layer) == order)
            // Empty space starts a selection. The view stays where it is.
            let view = test.paperRect
            drag(test, .grab, [at(500,400),at(470,380)])
            precondition(test.paperRect == view && test.selection.isEmpty && !test.isBusy)
        }
        print("Grab: hits, boxes with labels, clicks, order, cancel and mixed undo verified.")
    }

    // Dark pixels of a canvas, to compare the editor with the placed label.
    private func inkBounds(_ view: NSView) -> CGRect {
        view.layoutSubtreeIfNeeded()
        view.displayIfNeeded()
        CATransaction.flush()
        let map = view.bitmapImageRepForCachingDisplay(in: view.bounds)!
        view.cacheDisplay(in: view.bounds, to: map)
        var box = CGRect.null
        let data = map.bitmapData!, step = map.bitsPerPixel/8
        for y in 0..<map.pixelsHigh {
            for x in 0..<map.pixelsWide where data[y*map.bytesPerRow+x*step+1] < 110 {
                box = box.union(CGRect(x: x, y: y, width: 1, height: 1))
            }
        }
        let scale = CGFloat(map.pixelsWide)/view.bounds.width
        return CGRect(x: box.minX/scale, y: box.minY/scale, width: box.width/scale, height: box.height/scale)
    }
    private func type(_ canvas: Canvas, _ text: String) {
        for letter in text {
            let view = canvas.labelEditor!.textView
            if letter == "\n" { view.insertNewline(nil) }
            else { view.insertText(String(letter), replacementRange: view.selectedRange()) }
        }
    }

    func verifyLabels(_ output: URL) {
        let test = sheet()
        window.contentView!.addSubview(test)
        defer { test.removeFromSuperview() }
        func last() -> Stroke { test.inventory.last!.stroke }
        // Lists, indents and plain lines.
        test.tool = .text
        test.begin(at(100,100))
        precondition(test.editing && test.isBusy && !test.hasInk)
        type(test, "Plan\n- one\ntwo")
        test.labelEditor!.textView.insertTab(nil)
        type(test, "\nthree")
        test.labelEditor!.textView.insertBacktab(nil)
        type(test, "\n\nEnd 2 * 3 - 1")
        let editing = inkBounds(test)
        test.commitText()
        precondition(last().text == "Plan\n• one\n    • two\n• three\nEnd 2 * 3 - 1" && last().soft.isEmpty, last().text)
        let placed = inkBounds(test)
        precondition(near(editing.minX,placed.minX,1) && near(editing.minY,placed.minY,1) &&
                     near(editing.maxX,placed.maxX,1) && near(editing.maxY,placed.maxY,1), "Label jumped \(editing) \(placed)")
        image(output.appendingPathComponent("label-list.png"), canvas: test)
        // Undo works inside the editor before the label is placed.
        test.begin(at(500,100)); type(test, "* x")
        precondition(test.labelEditor!.textView.string == "• x")
        // Send it as the Edit menu does. The paper must not answer instead.
        func menu(_ name: String) {
            let item = NSMenuItem(title: "", action: NSSelectorFromString(name), keyEquivalent: ""), view = test.labelEditor!.textView
            precondition(window.firstResponder === view && view.validateMenuItem(item))
            precondition(window.firstResponder!.tryToPerform(item.action!, with: nil))
        }
        let before = test.inventory.count
        menu("undo:")
        precondition(test.editing && test.labelEditor!.textView.string != "• x" && test.inventory.count == before)
        menu("redo:")
        precondition(test.editing && test.labelEditor!.textView.string == "• x" && test.inventory.count == before)
        while test.labelEditor!.textView.undoManager!.canUndo { menu("undo:") }
        // With no typing left to take back, the marks on the page stay.
        precondition(!test.labelEditor!.textView.validateMenuItem(NSMenuItem(title: "", action: NSSelectorFromString("undo:"), keyEquivalent: "")))
        precondition(window.firstResponder!.tryToPerform(NSSelectorFromString("undo:"), with: nil))
        precondition(test.editing && test.inventory.count == before)
        test.commitText()
        // Nothing typed, or only an empty bullet, leaves no mark or step.
        test.edit("clear")
        test.tool = .text
        test.begin(at(500,300)); test.commitText()
        test.begin(at(500,300)); type(test, "- "); test.commitText()
        precondition(!test.hasInk && !test.canUndo)

        // One line until the visible edge, then whole words. The wrap is saved.
        for zoom: CGFloat in [0.4, 1, 2.5] {
            test.home()
            test.zoom(by: zoom)
            test.begin(at(380,200))
            let words = "- The checkout page should keep the cart when a payment fails and show why"
            type(test, words)
            let live = inkBounds(test)
            test.commitText()
            let saved = last(), lines = saved.text.components(separatedBy: "\n")
            precondition(lines.count > 1 && saved.soft == Array(1..<lines.count), saved.text)
            let edge = test.paperRect[0]+test.paperRect[2]
            precondition(saved.bounds.maxX <= edge && saved.bounds.maxX > edge - CGFloat(200)/test.zoom)
            precondition(lines.dropFirst().allSatisfy { $0.hasPrefix("  ") && !$0.trimmingCharacters(in: .whitespaces).contains("•") })
            let joined = lines.enumerated().map { $0 == 0 ? $1 : String($1.drop { $0 == " " }) }.joined()
            precondition(joined == "• " + words.dropFirst(2))
            let after = inkBounds(test)
            precondition(near(live.minX,after.minX,1) && near(live.maxX,after.maxX,1.5) && near(live.maxY,after.maxY,1), "Wrapped label jumped \(live) \(after)")
            // Reopening at another zoom neither reflows nor adds a step.
            let revision = test.inventory.count
            test.zoom(by: 1.5)
            let inside = at((saved.bounds.minX+4-test.paperRect[0])*test.zoom, (saved.bounds.minY+4-test.paperRect[1])*test.zoom)
            test.begin(inside)
            precondition(test.editing && test.labelEditor!.original === test.inventory.last!.layer)
            test.commitText()
            precondition(last().text == saved.text && last().soft == saved.soft && test.inventory.count == revision)
            test.edit("undo"); precondition(!test.hasInk)
        }
        test.home()
        // Test editing the same label with Text and Grab, across scales and surfaces.
        for screen in [false,true] {
            let c = sheet(screen: screen)
            window.contentView!.addSubview(c)
            defer { c.removeFromSuperview() }
            for zoom: CGFloat in [0.4, 1, 2.5] {
                c.home()
                c.zoom(by: zoom)
                c.tool = .text
                c.begin(at(875,200))
                type(c, "Save this note")
                let start = c.labelEditor!.anchor
                c.commitText()
                let mark = c.inventory.last!.stroke
                let right = c.paperRect[0]+c.paperRect[2]
                precondition(mark.bounds.maxX <= right && mark.text == "Save this note")
                precondition(mark.samples[0].point == start)
                let x = (start.x-c.paperRect[0])*c.zoom
                c.begin(at(x+1,211))
                precondition(c.labelEditor!.textView.selectedRange().location == 0)
                type(c, "Please ")
                c.commitText()
                let updated = c.inventory.last!.stroke
                precondition(updated.text.hasPrefix("Please ") && updated.bounds.maxX <= right)
                c.edit("undo")
                precondition(c.inventory.last!.stroke.text == mark.text)
                c.tool = .grab
                let location = c.convert(at(x+1,211), to: nil)
                let event = NSEvent.mouseEvent(with: .leftMouseDown, location: location, modifierFlags: [],
                    timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 2, pressure: 1)!
                c.mouseDown(with: event)
                precondition(c.labelEditor!.textView.selectedRange().location == 0)
                c.commitText()
                c.edit("clear")
            }
            c.home()
            c.tool = .text
            c.begin(at(100,100))
            type(c, "Sync\nOn device")
            if screen {
                // Short annotations must not obscure the rest of the application.
                c.displayIfNeeded()
                let pixels = c.bitmapImageRepForCachingDisplay(in: c.bounds)!
                c.cacheDisplay(in: c.bounds, to: pixels)
                let scale = CGFloat(pixels.pixelsWide)/c.bounds.width
                func opacity(_ x: Int) -> CGFloat {
                    pixels.colorAt(x: Int(CGFloat(x)*scale), y: Int(113*scale))!.alphaComponent
                }
                precondition(opacity(155) > 0.5 && opacity(400) < 0.05)
            }
            c.commitText()
            c.begin(at(101,139))
            precondition(c.labelEditor!.textView.selectedRange().location == 5)
            c.commitText()
        }
        // A short label stays on one line close to the edge as well.
        test.begin(at(700,200)); type(test, "Pay by card"); test.commitText()
        precondition(last().text == "Pay by card")
        // Editing is one step and keeps the mark. Emptying it erases the mark.
        let layer = test.inventory[0].layer
        test.begin(at(704,204))
        precondition(test.labelEditor!.textView.selectedRange().location == 0)
        test.labelEditor!.textView.moveToEndOfDocument(nil)
        type(test, "\nor invoice"); test.commitText()
        precondition(last().text == "Pay by card\nor invoice" && test.inventory[0].layer === layer && !layer.isHidden)
        test.edit("undo"); precondition(last().text == "Pay by card")
        test.edit("redo"); precondition(last().text.hasSuffix("invoice"))
        test.begin(at(704,204))
        test.labelEditor!.textView.selectAll(nil)
        test.labelEditor!.textView.insertText("", replacementRange: test.labelEditor!.textView.selectedRange())
        test.commitText()
        precondition(!test.hasInk && test.canUndo)
        test.edit("undo"); precondition(test.inventory.map(\.layer) == [layer] && !layer.isHidden)
        // Follow may act on typed words. Copies and pastes never count. Words
        // that Undo or Redo brings back are as typed as they were before.
        func typed() -> Bool { test.mark(test.inventory.last!.layer).stroke.typed }
        precondition(typed())
        // The rows that reach the board say the same.
        var sent: [Bool] = []
        test.rowsSent = { sent += $0.map { $0["typed"] as? Bool == true } }
        defer { test.rowsSent = nil }
        test.selectAll(); test.duplicateSelection(); test.select([])
        precondition(!typed())
        test.edit("undo"); precondition(typed())
        precondition(!sent.isEmpty && !sent.contains(true)); sent = []
        test.tool = .text
        test.begin(at(300,300)); type(test, "Add a step"); test.commitText()
        precondition(sent == [true]); sent = []
        test.begin(at(304,304)); type(test, "x"); test.commitText()
        precondition(sent == [true]); sent = []
        test.edit("undo"); test.edit("redo"); test.edit("undo")
        precondition(sent == [true,true,true] && typed())
        test.edit("undo"); sent = []
        let board = NSPasteboard(name: .init("grapho-label-check"))
        defer { board.releaseGlobally() }
        board.clearContents(); board.setString(" pasted", forType: .string)
        test.tool = .text
        test.begin(at(704,204))
        precondition(test.labelEditor!.textView.readSelection(from: board, type: .string))
        test.commitText()
        precondition(last().text.contains("pasted") && !typed())
        precondition(sent == [false])
        test.begin(at(704,204)); type(test, "x"); test.commitText()
        precondition(!typed() && !sent.contains(true))
        test.edit("undo"); precondition(!typed())
        test.edit("undo"); precondition(typed()); sent = []
        test.begin(at(300,400)); type(test, "cut")
        test.labelEditor!.textView.selectAll(nil)
        test.labelEditor!.textView.deleteToEndOfParagraph(nil)
        test.labelEditor!.textView.yank(nil)
        type(test, "!"); test.commitText()
        precondition(!typed())
        test.edit("undo")
        precondition(!sent.contains(true))
        // A typed request can ask for the circle drawn just before it.
        test.tool = .pen
        for i in 0...32 {
            let a = CGFloat(i) * .pi / 16, p = CGPoint(x: 500+70*cos(a), y: 440+50*sin(a))
            if i == 0 { test.begin(p) } else { test.move(p) }
        }
        test.end()
        precondition(test.latestLoop != nil)
        test.tool = .text
        test.begin(at(300,520)); type(test, "point at my circle"); test.commitText()
        precondition(typed() && test.latestLoop != nil && test.latestTarget?["loop"] as? Bool != true)
        test.edit("undo")
        test.begin(at(300,520))
        precondition(test.labelEditor!.textView.readSelection(from: board, type: .string))
        test.commitText()
        precondition(!typed() && test.latestLoop == nil)
        test.edit("undo"); test.edit("undo")
        // Words added to a box's label wrap in the box and stay in its middle.
        test.edit("clear")
        drag(test, .box, [at(200,200),at(400,300)])
        func press() {
            test.tool = .grab
            let event = NSEvent.mouseEvent(with: .leftMouseDown, location: test.convert(at(300,250), to: nil), modifierFlags: [],
                timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 2, pressure: 1)!
            test.mouseDown(with: event)
        }
        func middle() -> Bool { near(last().bounds.midX,300,1.5) && near(last().bounds.midY,250,1.5) }
        press(); type(test, "Middle"); test.commitText()
        let short = last()
        precondition(middle())
        press(); test.labelEditor!.textView.moveToEndOfDocument(nil)
        type(test, " and several more words"); test.commitText()
        precondition(last().text.contains("\n") && middle() && CGRect(x: 200, y: 200, width: 200, height: 100).contains(last().bounds), "\(last().bounds)")
        let long = last()
        test.edit("undo"); precondition(last().text == "Middle" && last().samples[0].point == short.samples[0].point)
        test.edit("redo"); precondition(last().text == long.text && last().samples[0].point == long.samples[0].point)
        // Later edits keep the box's width, and an empty last line counts for nothing.
        func edit(_ change: (NSTextView) -> Void) {
            press(); let view = test.labelEditor!.textView
            view.moveToEndOfDocument(nil); change(view); test.commitText()
        }
        edit { view in for _ in 0..<" and several more words".count { view.deleteBackward(nil) } }
        precondition(last().text == "Middle" && middle())
        edit { view in view.insertText(" and several more words", replacementRange: view.selectedRange()) }
        precondition(last().text == long.text && middle())
        edit { $0.insertNewline(nil) }
        precondition(last().text == long.text && middle(), "\(last().bounds)")
        test.edit("clear")
        drag(test, .box, [at(200,200),at(400,300)])
        press(); type(test, "New\n"); test.commitText()
        precondition(last().text == "New" && middle())
        // A click away only places the label. A drag places it and draws.
        func mouse(_ type: NSEvent.EventType, _ p: CGPoint) -> NSEvent {
            NSEvent.mouseEvent(with: type, location: test.convert(p, to: nil), modifierFlags: [], timestamp: 0,
                               windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        }
        for dragged in [false, true] {
            press(); test.tool = .box; type(test, "x")
            let count = test.inventory.count
            test.mouseDown(with: mouse(.leftMouseDown, at(600,400)))
            precondition(!test.editing && test.inventory.count == count)
            if dragged { test.mouseDragged(with: mouse(.leftMouseDragged, at(680,460))) }
            test.mouseUp(with: mouse(.leftMouseUp, at(680,460)))
            precondition(test.inventory.count == count+(dragged ? 1 : 0))
            if dragged {
                let box = last()
                precondition(box.tool == .box && near(box.bounds.minX,600,2) && near(box.bounds.maxX,680,2))
                test.edit("undo")
            }
            test.edit("undo")
        }
        // Words also stay between the sides of a small box, new or edited.
        for width: CGFloat in [70, 100, 140] {
            test.edit("clear")
            drag(test, .box, [at(300-width/2,200),at(300+width/2,300)])
            press(); type(test, "Pay by card"); test.commitText()
            // A wrapped line keeps the space it broke at, which nobody can see.
            // It may put the words half a space off the middle.
            func inside() -> Bool {
                let left = last().bounds.minX
                let words = last().text.components(separatedBy: "\n").map { $0.trimmingCharacters(in: .whitespaces) }
                let right = left+labelSize(words.joined(separator: "\n"), last().fontSize).width
                return left >= 300-width/2 && right <= 300+width/2 && near((left+right)/2,300,4) && near(last().bounds.midY,250,1.5)
            }
            precondition(inside(), "\(width) \(last().text) \(last().bounds)")
            edit { view in view.insertText(" now", replacementRange: view.selectedRange()) }
            precondition(inside(), "\(width) \(last().text) \(last().bounds)")
        }
        // A blank part of a box with a note in its corner opens nothing.
        test.edit("clear")
        drag(test, .box, [at(200,200),at(400,300)])
        test.tool = .text; test.begin(at(204,202)); type(test, "Note"); test.commitText()
        press(); precondition(!test.editing && test.inventory.count == 2); test.end()
        // Undone past a deletion from an earlier visit, a typed label and its new
        // wording are drawn again. Neither is a new request to Follow.
        test.edit("clear")
        let earlier = sheet(screen: false)
        earlier.add(box(100)); earlier.selectAll(); earlier.deleteSelection()
        test.remember(earlier.memory); precondition(test.canUndo)
        test.tool = .text; sent = []
        test.begin(at(300,300)); type(test, "Add X"); test.commitText()
        test.begin(at(304,304)); test.labelEditor!.textView.moveToEndOfDocument(nil)
        // The old words are off the page from the first change.
        precondition(test.editing && !test.isRewording)
        type(test, " and Y"); precondition(test.isRewording)
        test.commitText(); precondition(!test.isRewording)
        precondition(sent == [true,true] && last().text == "Add X and Y")
        for _ in 0..<3 { test.edit("undo") }
        precondition(test.inventory.count == 1 && last().tool == .box); sent = []
        for _ in 0..<3 { test.edit("redo") }
        precondition(test.inventory.count == 1 && last().text == "Add X and Y")
        test.edit("undo"); precondition(last().text == "Add X")
        precondition(!sent.isEmpty && !sent.contains(true))
        test.edit("clear"); test.tool = .text
        // A long paste is refused as a whole. Control characters are dropped.
        var warning = ""
        test.status = { warning = $0 }
        test.begin(at(100,400))
        type(test, "Keep")
        let view = test.labelEditor!.textView
        view.insertText(String(repeating: "x", count: labelLimit), replacementRange: view.selectedRange())
        precondition(view.string == "Keep" && !warning.isEmpty)
        board.clearContents()
        board.setString(String(repeating: "x", count: labelLimit), forType: .string)
        _ = view.readSelection(from: board, type: .string)
        precondition(view.string == "Keep" && !test.labelEditor!.pasted)
        view.insertText("\r\nA\tB\u{0}\u{2028}C", replacementRange: view.selectedRange())
        // Scrolling and zooming keep the open text in place on the paper.
        let point = test.labelEditor!.frame.origin
        test.scroll(by: at(0,-50), pointer: at(0,0))
        precondition(test.editing && near(test.labelEditor!.frame.minY,point.y-50))
        test.zoom(by: 2)
        precondition(test.editing)
        test.labelEditor!.textView.cancelOperation(nil)
        precondition(!test.editing && last().text == "Keep\nA    B\nC")
        print("Labels: lists, wrapping, zoom, re-editing, limits, undo and jump-free placing verified.")
    }

    private func image(_ url: URL, canvas: NSView) {
        let map = canvas.bitmapImageRepForCachingDisplay(in: canvas.bounds)!
        canvas.cacheDisplay(in: canvas.bounds, to: map)
        try! map.representation(using: .png, properties: [:])!.write(to: url)
    }

    func verifyZoomSizes() {
        for target: CGFloat in [0.2, 1, 4] {
            let test = sheet()
            test.zoom(by: target)
            let z = test.zoom
            precondition(near(z,target,0.0001))
            drag(test, .pen, [at(100,100),at(160,130),at(220,100)])
            drag(test, .arrow, [at(100,200),at(300,200)])
            drag(test, .box, [at(400,100),at(600,200)])
            drag(test, .pen, [at(400,300),at(500,302),at(598,301),at(600,350),at(599,399),at(500,400),at(401,399),at(400,350),at(401,301)])
            test.tool = .text
            test.begin(at(100,300)); type(test, "Cart"); test.commitText()
            let marks = test.inventory.map(\.stroke)
            precondition(marks.map(\.tool) == [.pen,.arrow,.box,.box,.text] && marks[3].assisted)
            precondition(marks.allSatisfy { near($0.width*z,3,0.001) && near($0.scale*z,1,0.001) })
            let wing = marks[1].head(marks[1].samples[0].point, marks[1].samples[1].point)[0]
            precondition(near(hypot(wing.x-marks[1].samples[1].point.x,wing.y-marks[1].samples[1].point.y)*z,16.5))
            precondition(near(marks[2].corner*z,7) && near(marks[4].fontSize*z,22,0.001))
            precondition(near(marks[4].bounds.height*z,26,0.01))
            // Existing marks keep scaling. The journal carries each size.
            let row = marks[4].message(surface: "sketch", size: test.bounds.size, view: Viewport(), ms: 5)
            precondition(Stroke.restored(row)!.bounds == marks[4].bounds)
            precondition((row["scale"] == nil) == (z == 1))
            // Suggestions follow the same rule, including text fit in a box.
            let r = test.paperRect
            let idea: [Message] = [["kind":"box","x":r[0]+700/z,"y":r[1]+100/z,"x2":r[0]+800/z,"y2":r[1]+150/z,"text":"Queue"]]
            let parts = try! test.suggestion(idea)
            precondition(parts.allSatisfy { near($0.width*z,3,0.001) } && near(parts[1].fontSize*z,22,0.001))
            precondition(near(test.labelFontSize*z,22,0.001))
            // Hits use the same screen distances.
            let edge = at(400,150)
            let before = marks[2].samples[0].point
            drag(test, .grab, [at(edge.x-5,edge.y),at(edge.x+15,edge.y)])
            precondition(near((test.inventory[2].stroke.samples[0].point.x-before.x)*z,20,0.1))
            drag(test, .eraser, [at(420,90),at(420,110)])
            precondition(test.inventory[2].stroke.tool == .pen && near(test.inventory[2].stroke.width*z,3,0.001))
        }
        let old: Message = ["tool":"text","points":[[1.0,2.0,3.0]],"text":"Old"]
        precondition(Stroke.restored(old)!.fontSize == 22 && Stroke.restored(old)!.scale == 1)
        print("New ink, arrowheads, corners, labels and suggestions match on screen at 20%, 100% and 400%.")
    }

    func verifyScrolling() {
        let test = sheet()
        test.assist = false
        func world(_ p: CGPoint) -> CGPoint { at(p.x/test.zoom+test.paperRect[0], p.y/test.zoom+test.paperRect[1]) }
        // The pointer stays still. The paper moves below it.
        test.tool = .pen
        test.begin(at(300,300)); test.move(at(320,300))
        for _ in 0..<10 { test.scroll(by: at(0,-12), pointer: at(320,300)) }
        precondition(test.isBusy && test.paperRect[1] == 120)
        test.magnify(by: 2, at: at(320,300))
        precondition(test.zoom == 1)
        test.move(at(340,300)); test.end()
        var ink = test.inventory[0].stroke.samples.map(\.point)
        precondition(ink[0] == at(300,300) && ink.last! == at(340,420) && ink.count == 13)
        precondition(zip(ink, ink.dropFirst()).allSatisfy { hypot($0.x-$1.x,$0.y-$1.y) <= 20.001 })
        // A box corner follows, at another zoom too.
        test.zoom(by: 2)
        test.tool = .box
        let first = world(at(200,200))
        test.begin(at(200,200)); test.move(at(260,260))
        test.scroll(by: at(-40,-80), pointer: at(260,260)); test.end()
        ink = test.inventory[1].stroke.samples.map(\.point)
        precondition(ink == [first, world(at(260,260))] && near(ink[1].y-ink[0].y,70))
        // The eraser covers the paper that passes below it.
        test.edit("clear"); test.home()
        for y in stride(from: CGFloat(320), through: 520, by: 40) { test.add(line(y)) }
        test.tool = .eraser
        test.begin(at(300,300)); test.scroll(by: at(0,-240), pointer: at(300,300)); test.end()
        precondition(test.inventory.count == 12)
        test.edit("undo"); precondition(test.inventory.count == 6)
        // A held mark stays under the pointer.
        test.home()
        test.tool = .grab
        test.begin(at(200,320)); test.scroll(by: at(0,-60), pointer: at(200,320)); test.move(at(210,320)); test.end()
        precondition(test.inventory[0].stroke.samples[0].point == at(110,380))
        test.edit("undo")
        precondition(test.inventory[0].stroke.samples[0].point == at(100,320))
        let event = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: -30, wheel2: 0, wheel3: 0)!
        let y = test.paperRect[1]
        test.begin(at(500,50))
        test.scrollWheel(with: NSEvent(cgEvent: event)!)
        test.end(cancel: true)
        precondition(test.paperRect[1] != y)
        print("Scrolling during pen, box, eraser and move keeps ink under the pointer.")
    }

    // Save, copy, switch and reopen on the isolated board through the real worker.
    func exerciseHistory(output: URL) async {
        func ping() async {
            await withCheckedContinuation { done in ledger!.submit(["action":"ping"]) { _ in DispatchQueue.main.async { done.resume() } } }
        }
        func settle(_ ready: @escaping () -> Bool) async {
            for _ in 0..<500 where !ready() { try? await Task.sleep(nanoseconds: 10_000_000) }
            precondition(ready(), "Timed out")
        }
        func boards() async -> [Message] {
            await withCheckedContinuation { done in
                ledger!.submit(["action":"history"]) { done.resume(returning: $0["boards"] as! [Message]) }
            }
        }
        func shape(_ canvas: Canvas) -> [String] {
            canvas.inventory.map { _, s in
                "\(s.tool) \(s.width) \(s.scale) \(s.fontSize) \(s.text) \(s.soft) \(s.smooth) " + s.samples.map { "\($0.point) @\($0.nib)" }.joined()
            }
        }
        func spot(_ view: NSView) -> CGRect {
            window.contentView!.layoutSubtreeIfNeeded()
            return view.convert(view.bounds, to: nil)
        }
        let fixed: [NSView] = [screenButton, canvasButton, heading, dockSlot, zoomTray]
        for width: CGFloat in [820, 1000] {
            window.setContentSize(CGSize(width: width, height: 500)); adaptToolbar()
            if canvasLink != nil { toggleCollaboration() }
            let places = fixed.map(spot)
            precondition(!finishButton.isHiddenOrHasHiddenAncestor && !historyButton.isHiddenOrHasHiddenAncestor && !canvasButton.selected)
            toggleCollaboration()
            precondition(!finishButton.isHiddenOrHasHiddenAncestor && !historyButton.isHiddenOrHasHiddenAncestor && canvasButton.selected)
            precondition(fixed.map(spot) == places, "Header moved")
            hint.stringValue = ""
            image(output.appendingPathComponent("history-\(Int(width)).png"))
            canvasLink!.proposal = .init(id: "x", records: [], strokes: [], preview: CALayer())
            refresh()
            precondition(!reviewTray.isHidden && fixed.map(spot) == places)
            image(output.appendingPathComponent("history-review-\(Int(width)).png"))
            canvasLink!.removePreview(); refresh()
        }
        precondition(historyButton.frame.height >= 36 && historyButton.toolTip == "Pages and saved boards")
        precondition(!isSaved && savedLabel.stringValue.isEmpty)

        func key(_ text: String, _ code: UInt16, _ flags: NSEvent.ModifierFlags) -> NSEvent {
            .keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber,
                      context: nil, characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: code)!
        }
        // Command-Return places an open label. It never finishes the board.
        for on in [true, false] {
            if (canvasLink != nil) != on { toggleCollaboration() }
            choose(.text)
            paper.begin(at(200,200)); type(paper, "Draft")
            precondition(handle(key("\r",36,.command)) && !paper.editing && !finishing && directory != nil)
            precondition(paper.inventory.last?.stroke.text == "Draft")
            paper.edit("undo")
        }
        toggleCollaboration()

        // Cut, move and edit through the pipe, mixed with undo and an idea.
        drag(paper, .pen, (0...24).map { at(60+CGFloat(3*$0), 246+CGFloat($0%3)) })
        precondition(paper.inventory.last!.stroke.variable)
        paper.add(box(100)); paper.save(box(100))
        paper.add(line(300)); paper.save(line(300))
        paper.add(text("Cart",120,130)); paper.save(text("Cart",120,130))
        let idea = try! paper.suggestion([["kind":"box","x":600,"y":80,"x2":760,"y2":140,"text":"Queue"]])
        ledger!.submit(["action":"batch","marks":paper.applySuggestion(idea, batch: "b")])
        drag(paper, .eraser, [at(300,280),at(300,320)])
        drag(paper, .grab, [at(100,180),at(140,200)])
        paper.edit("undo"); paper.edit("undo"); paper.edit("redo"); paper.edit("redo")
        drag(paper, .eraser, [at(590,100),at(620,100)])
        paper.edit("undo"); paper.edit("redo")
        paper.tool = .text
        let label = paper.inventory.first { $0.stroke.text == "Cart" }!.stroke.bounds
        await ping()
        paper.begin(at(label.midX,label.midY))
        paper.labelEditor!.textView.moveToEndOfDocument(nil)
        // Agents hear about an open label once its old words are off the page.
        precondition(busyAnswer(paper)["label"] == nil && busyAnswer(paper)["saving"] == nil)
        type(paper, "\n- Pay")
        precondition(busyAnswer(paper)["label"] as? Bool == true && busyAnswer(paper)["saving"] as? Bool == true)
        precondition(!isSaved && savedLabel.stringValue.isEmpty)
        paper.commitText()
        precondition(busyAnswer(paper)["label"] == nil)
        paper.zoom(by: 0.5); paper.begin(at(400,300)); type(paper, "Small"); paper.commitText()
        paper.tool = .pen
        paper.begin(at(50,50))
        precondition(!isSaved && savedLabel.stringValue.isEmpty)
        paper.end(cancel: true)
        paper.flushView()
        await ping()
        precondition(isSaved && savedLabel.stringValue == "Saved")
        image(output.appendingPathComponent("history-saved.png"))
        // The third press of a triple-click takes the focus and gives it back.
        // The label closes later if at all, so let that run before looking.
        paper.tool = .grab
        func press(_ times: Int) {
            window.makeFirstResponder(paper)
            let shown = paper.paperRect, spot = at((label.midX-shown[0])*paper.zoom, (label.midY-shown[1])*paper.zoom)
            paper.mouseDown(with: NSEvent.mouseEvent(with: .leftMouseDown, location: paper.convert(spot, to: nil),
                modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: times, pressure: 1)!)
        }
        press(2); precondition(paper.editing)
        press(3); await ping(); await ping()
        precondition(paper.editing && window.firstResponder === paper.labelEditor!.textView)
        // Focus that goes elsewhere still places the label.
        window.makeFirstResponder(paper); await ping(); await ping()
        precondition(!paper.editing)
        paper.tool = .pen
        // E chooses the eraser, and E again opens its choices.
        inkPopover.contentViewController = nil
        precondition(handle(key("e",14,[])) && paper.tool == .eraser && inkPopover.contentViewController == nil)
        precondition(handle(key("e",14,[])) && paper.tool == .eraser && inkPopover.contentViewController is InkPanel)
        // ⌘⌫ clears the page with nothing chosen.
        let whole = shape(paper)
        inkPopover.close(); choose(.grab)
        precondition(handle(key("\u{7f}",51,.command)) && !paper.hasInk)
        paper.edit("undo"); precondition(shape(paper) == whole)
        // With marks chosen, ⌫ and ⌘⌫ delete only those. With none, ⌫ keeps the page.
        precondition(handle(key("\u{7f}",51,[])) && shape(paper) == whole)
        for flags in [NSEvent.ModifierFlags.command, []] {
            paper.select([paper.inventory[0].layer])
            precondition(handle(key("\u{7f}",51,flags)) && shape(paper) == Array(whole.dropFirst()))
            paper.edit("undo"); precondition(shape(paper) == whole)
        }
        choose(.pen)
        let drawn = shape(paper), layers = paper.inventory.map(\.layer), folder = directory!

        // Copy for an agent. The board, its history and Co-draw stay as they are.
        let clipboard = NSPasteboard.withUniqueName()
        await withCheckedContinuation { done in copyOpenBoard(to: clipboard) { done.resume() } }
        let handoff = clipboard.string(forType: .string)!
        clipboard.releaseGlobally()
        precondition(handoff.contains("brief.json") && directory == folder && paper.inventory.map(\.layer) == layers)
        precondition(canvasLink != nil && paper.canUndo && !finishing)
        var saved = await boards()
        precondition(saved.count == 1)
        let sketches = folder.deletingLastPathComponent()
        let archive = sketches.appendingPathComponent(saved[0]["id"] as! String)
        let drawing = try! JSONSerialization.jsonObject(with: Data(contentsOf: archive.appendingPathComponent("drawing.json"))) as! Message
        let events = drawing["events"] as! [Message], ids = (drawing["visible_ids"] as! Message)["sketch"] as! [String]
        precondition(ids.count == drawn.count, "\(ids)")
        // The final geometry an agent reads is the geometry on the paper.
        for (id, mark) in zip(ids, paper.inventory.map(\.stroke)) {
            let e = events.first { $0["id"] as? String == id }!
            let b = e["bounds"] as? Message ?? e["from"] as? Message ?? e
            let x = b["x"] as! Double, y = b["y"] as! Double
            precondition(near(x,mark.bounds.minX,0.11) && near(y,mark.bounds.minY,0.11), "\(id) \(b) \(mark.bounds)")
            if mark.tool == .text { precondition(e["text"] as? String == mark.text) }
        }
        precondition(events.contains { $0["piece_of"] != nil } && events.contains { $0["by"] != nil })

        // New board from History saves this one and keeps the window and Co-draw.
        paper.edit("undo"); paper.edit("redo")
        replaceBoard(with: nil)
        await settle { self.directory != nil && self.directory != folder && !self.finishing && self.canvasLink != nil }
        precondition(!paper.hasInk && !paper.canUndo && historyButton.isEnabled)
        precondition(pageIndex == 1 && pageIDs.count == 2 && historyButton.label == "Page 2")
        // A name stays with its page, even an empty one, and an empty name brings the number back.
        func ready() -> Bool { directory != nil && !finishing && !paper.restoring }
        let panel = NamePanel(self)
        _ = panel.view
        precondition(panel.field.stringValue == "Page 2")
        panel.field.stringValue = "  Plan\n for\tlaunch "
        panel.viewWillDisappear()
        precondition(historyButton.label == "Plan for launch" && deletePageButton.isEnabled)
        for (command, kept) in [(#selector(NSResponder.cancelOperation(_:)), "Plan for launch"), (#selector(NSResponder.insertNewline(_:)), "Next")] {
            let panel = NamePanel(self)
            _ = panel.view
            panel.field.stringValue = "Next"
            precondition(panel.control(panel.field, textView: NSTextView(), doCommandBy: command))
            panel.viewWillDisappear()
            precondition(historyButton.label == kept)
        }
        namePage("👩‍💻 plan"); precondition(historyButton.label == "👩‍💻 plan")
        namePage(String(repeating: "W", count: 80))
        precondition(pageNames[1]!.count == 60 && historyButton.frame.height >= 36)
        for width: CGFloat in [820, 1100] {
            window.setContentSize(CGSize(width: width, height: 500)); adaptToolbar()
            image(output.appendingPathComponent("page-name-\(Int(width)).png"))
            precondition(spot(historyButton).width >= 100 && spot(historyButton).width <= 220)
        }
        window.setContentSize(CGSize(width: 1000, height: 500)); adaptToolbar()
        namePage("Plan")
        previousPage()
        await settle { ready() && self.paper.hasInk }
        precondition(historyButton.label == "Page 1")
        nextPage()
        await settle { ready() && self.pageIndex == 1 }
        precondition(historyButton.label == "Plan" && !paper.hasInk)
        // Deleting an empty page leaves nothing behind.
        deletePage()
        await settle { ready() && self.paper.hasInk }
        precondition(pageIDs.count == 1 && pageIndex == 0 && shape(paper) == drawn && deletedPage == nil)
        // Deleting the only page starts an empty one. The drawing comes back with its name.
        namePage("Checkout")
        choose(.eraser)
        deletePage()
        await settle { ready() && !self.paper.hasInk && self.deletedPage != nil }
        precondition(pageIDs.count == 1 && historyButton.label == "Page 1" && deletedPage!.title == "Checkout" && !deletePageButton.isEnabled)
        precondition(paper.tool == .pen)
        saved = await boards()
        precondition(saved[0]["name"] as? String == "Checkout" && saved[0]["id"] as? String == deletedPage!.id)
        let shelf = historyMenu(saved)
        precondition(shelf.items.contains { $0.action == #selector(restorePage) && $0.title.contains("Checkout") })
        precondition(shelf.items.first { $0.action == #selector(openSaved(_:)) }!.title.hasPrefix("Checkout"))
        note("Checkout deleted. \(bringBackNote)")
        restorePage()
        await settle { ready() && self.paper.hasInk }
        precondition(hint.stringValue.isEmpty && hint.toolTip == nil)
        // The empty page takes the drawing, instead of staying beside it.
        precondition(pageIDs.count == 1 && pageIndex == 0 && historyButton.label == "Checkout" && shape(paper) == drawn && deletedPage == nil)
        namePage("")
        precondition(historyButton.label == "Page 1")
        // Continue last sketch brings a deleted drawing back too, and leaves nothing to bring back twice.
        deletePage()
        await settle { ready() && !self.paper.hasInk && self.deletedPage != nil }
        precondition(hint.stringValue == "Page 1 deleted. \(bringBackNote)")
        resume()
        await settle { ready() && self.paper.hasInk }
        precondition(pageIDs.count == 1 && shape(paper) == drawn && deletedPage == nil && hint.stringValue.isEmpty)
        // With an empty page after it, the drawing goes and the numbers close up.
        replaceBoard(with: nil)
        await settle { ready() && !self.paper.hasInk && self.canvasLink != nil }
        precondition(pageIDs.count == 2 && historyButton.label == "Page 2")
        previousPage()
        await settle { ready() && self.paper.hasInk && self.canvasLink != nil }
        // A waiting suggestion has to be answered first.
        canvasLink!.proposal = .init(id: "x", records: [], strokes: [], preview: CALayer())
        deletePage()
        precondition(!finishing && pageIDs.count == 2 && shape(paper) == drawn)
        canvasLink!.removePreview(); refresh()
        deletePage()
        await settle { ready() && !self.paper.hasInk && self.deletedPage != nil }
        precondition(pageIDs.count == 1 && pageIndex == 0 && historyButton.label == "Page 1")
        // What undo remembers moves with its page.
        precondition(Array(pageRemovals.keys) == [0] && pageRemovals[0]!.count == 0)
        // A page with a name is in use, so the drawing gets a page of its own.
        namePage("Notes")
        restorePage()
        await settle { ready() && self.paper.hasInk }
        precondition(pageIDs.count == 2 && pageIndex == 1 && historyButton.label == "Page 2" && shape(paper) == drawn)
        previousPage()
        await settle { ready() && self.pageIndex == 0 && !self.paper.hasInk }
        precondition(historyButton.label == "Notes")
        deletePage()
        await settle { ready() && self.paper.hasInk }
        precondition(pageIDs.count == 1 && pageIndex == 0 && historyButton.label == "Page 1" && shape(paper) == drawn)
        saved = await boards()
        precondition(saved[0]["name"] is NSNull)
        // What undo remembers moves with its page.
        precondition(Array(pageRemovals.keys) == [0] && pageRemovals[0]!.count == drawn.count)
        replaceBoard(with: nil)
        await settle { ready() && !self.paper.hasInk && self.canvasLink != nil }
        precondition(pageIndex == 1 && pageIDs.count == 2)
        let second = directory!
        previousPage()
        await settle { self.directory != nil && self.directory != second && self.paper.hasInk }
        precondition(pageIndex == 0 && shape(paper) == drawn && canvasLink != nil && !sharing)
        // A page cleared and left can still be brought back, and is saved whole.
        precondition(paper.clearAll())
        // So can one that was drawn on after that.
        drag(paper, .box, [at(300,300),at(400,400)])
        let after = shape(paper)
        precondition(paper.validateMenuItem(NSMenuItem(title: "", action: #selector(Canvas.undo(_:)), keyEquivalent: "")))
        nextPage()
        // Nothing in the Edit menu changes a page while it is being saved.
        precondition(finishing && !paper.validateMenuItem(NSMenuItem(title: "", action: #selector(Canvas.undo(_:)), keyEquivalent: "")))
        paper.undo(nil); paper.redo(nil); paper.selectAll(nil)
        precondition(shape(paper) == after && paper.selection.isEmpty)
        await settle { self.pageIndex == 1 && self.directory != nil && !self.finishing && !self.paper.restoring }
        previousPage()
        await settle { self.pageIndex == 0 && self.directory != nil && !self.finishing && self.paper.canUndo }
        precondition(shape(paper) == after)
        paper.edit("undo"); precondition(!paper.hasInk)
        paper.edit("undo"); precondition(shape(paper) == drawn)
        // Redo goes through both again, and the journal follows.
        paper.edit("redo"); precondition(!paper.hasInk)
        paper.edit("redo"); precondition(shape(paper) == after)
        paper.edit("undo"); paper.edit("undo"); precondition(shape(paper) == drawn)
        let first = directory!
        nextPage()
        await settle { self.directory != nil && self.directory != first && !self.finishing }
        precondition(pageIndex == 1 && !paper.hasInk && canvasLink != nil && !speaking && !recording)
        drag(paper, .box, [at(50,50),at(150,150)])
        await ping()
        saved = await boards()
        precondition(saved.count == 4)
        // Marks brought back on a new visit are not new ink, or Follow would
        // answer an undo. Their times belong to the new journal as well.
        let visited = sketches.appendingPathComponent(saved[0]["id"] as! String)
        let kept = try! JSONSerialization.jsonObject(with: Data(contentsOf: visited.appendingPathComponent("drawing.json"))) as! Message
        let seen = Set((kept["visible_ids"] as! Message)["sketch"] as! [String])
        let back = (kept["events"] as! [Message]).filter { seen.contains($0["id"] as? String ?? "") }
        precondition(back.count == drawn.count && back.allSatisfy { $0["piece_of"] != nil })
        // Each names an erased copy of itself, never another mark.
        func looks(_ event: Message) -> NSDictionary {
            NSDictionary(dictionary: event.filter { ["type","text","bounds","path_preview","x","y","width","height","color","stroke_px"].contains($0.key) })
        }
        for mark in back {
            let source = (kept["events"] as! [Message]).first { $0["id"] as? String == mark["piece_of"] as? String }!
            precondition(!seen.contains(source["id"] as! String) && looks(source) == looks(mark), "\(mark["id"]!) \(source["id"]!)")
        }
        precondition(Set(back.map { $0["piece_of"] as! String }).count == back.count)
        let journal = try! String(contentsOf: visited.appendingPathComponent("timeline.jsonl"), encoding: .utf8)
            .split(separator: "\n").map { try! JSONSerialization.jsonObject(with: Data($0.utf8)) as! Message }
        let opened = journal.first { $0["restored_line"] != nil }!["ms"] as! Int
        precondition(journal.filter { $0["action"] as? String == "draw" }.allSatisfy { row in
            (row["points"] as! [[Double]]).allSatisfy { Int($0[2]) >= opened && Int($0[2]) <= row["ms"] as! Int }
        })
        let menu = historyMenu(saved)
        // Every saved page has a picture beside its date.
        precondition(menu.items.filter { $0.representedObject != nil }.allSatisfy { $0.image?.size == NSSize(width: 96, height: 60) })
        precondition(menu.items.filter { $0.action == #selector(openSaved(_:)) }.count == 4)
        precondition(menu.items[0].action == #selector(newBoard) && menu.items[1].action == #selector(copyForAgent) && menu.items[1].isEnabled)
        precondition(menu.items.last!.action == #selector(openFolder))
        // Reopen the page that was cleared and brought back. The one just drawn is saved, not lost.
        let current = directory!
        openSaved(menu.items.first { $0.representedObject as? String == saved[0]["id"] as? String }!)
        await settle { self.directory != nil && self.directory != current && self.paper.hasInk }
        precondition(shape(paper) == drawn, "\(shape(paper))\n\(drawn)")
        saved = await boards()
        precondition(saved.count == 5)
        // Restored marks take part in editing straight away.
        paper.home()
        let box = paper.inventory.firstIndex { $0.stroke.tool == .box }!
        let start = paper.inventory[box].stroke.samples[0].point
        drag(paper, .grab, [at(start.x,start.y+50),at(start.x+10,start.y+50)])
        precondition(paper.inventory[box].stroke.samples[0].point.x == start.x+10)
        // Command-Return with Co-draw on never reaches Finish.
        precondition(canvasLink != nil)
        toggleCollaboration()
        precondition(!finishButton.isHiddenOrHasHiddenAncestor && !historyButton.isHiddenOrHasHiddenAncestor && !canvasButton.selected)
        await ping()
        // End abruptly with the board open. test.sh checks that it was saved.
        print("History: stable header, saved state, copy without closing, new board and reopening verified.")
        fflush(stdout)
        kill(getpid(), SIGKILL)
    }
}
