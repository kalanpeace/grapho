import AppKit

extension SketchApp {
    func verifySelection(_ output: URL) {
        func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: y) }
        func mark(_ tool: Tool, _ a: CGPoint, _ b: CGPoint? = nil, text: String = "") -> Stroke {
            Stroke(tool: tool, samples: [a, b].compactMap { $0 }.map { Sample($0, 0) }, color: palette[0], width: 3, text: text)
        }
        for screen in [false, true] {
            let test = Canvas(screen: screen)
            test.frame = CGRect(x: 0, y: 0, width: 900, height: 600)
            // The marks below are spaced for the smallest tip.
            test.eraserRadius = eraserSizes[0].radius
            [mark(.pen, at(60,60), at(200,60)), mark(.box, at(100,120), at(300,220)), mark(.text, at(120,150), text: "Inside"),
             mark(.arrow, at(400,100), at(500,100))].forEach(test.add)
            test.tool = .grab
            let layers = test.inventory.map(\.layer)
            func places() -> [CGPoint] { test.inventory.map { $0.stroke.samples[0].point } }
            func chosen() -> [Int] { test.selection.map { s in test.inventory.firstIndex { $0.layer === s }! } }
            func drag(_ from: CGPoint, _ to: CGPoint, adding: Bool = false) {
                test.begin(from, pointing: adding); test.move(to); test.end()
            }
            func click(_ p: CGPoint, adding: Bool = false) { test.begin(p, pointing: adding); test.end() }
            let start = places()
            // Around marks, and touching their ink counts.
            drag(at(40,40), at(320,240)); precondition(chosen() == [0,1,2])
            drag(at(440,60), at(460,140)); precondition(chosen() == [3])
            // Started outside, it can pass through the arrow's empty bounds.
            drag(at(600,400), at(620,420)); precondition(chosen().isEmpty)
            drag(at(600,130), at(420,160)); precondition(chosen().isEmpty)
            drag(at(440,60), at(460,140))
            // Shift adds and removes. Escape-like cancel restores the old choice.
            click(at(130,60)); precondition(chosen() == [0])
            click(at(450,100), adding: true); precondition(chosen() == [0,3])
            // Only the chosen marks are outlined, not what lies between them.
            func outlined(_ x: CGFloat, _ y: CGFloat) -> Bool { test.selectionOutline.path!.contains(at(x,y)) }
            precondition(outlined(130,60) && outlined(450,100) && !outlined(300,80))
            click(at(130,60), adding: true); precondition(chosen() == [3])
            precondition(outlined(450,100) && !outlined(130,60))
            test.begin(at(600,400), pointing: true); test.move(at(20,20)); test.end(cancel: true)
            precondition(chosen() == [3] && !test.isBusy)
            // Move together from the empty space between them, then undo once.
            test.selectAll(); drag(at(350,80), at(360,100))
            precondition(zip(places(), start).allSatisfy { $0 == at($1.x+10,$1.y+20) } && chosen().count == 4)
            test.edit("undo"); precondition(places() == start)
            // Nudges merge.
            test.nudge(1,0); test.nudge(10,0); precondition(places()[0].x == start[0].x+11)
            test.edit("undo"); precondition(places() == start)
            // Duplicate is one step, on top, and selected.
            click(at(100,170)); precondition(chosen() == [1,2])
            test.duplicateSelection()
            precondition(test.inventory.count == 6 && chosen() == [4,5] && places()[4] == at(116,136))
            test.edit("undo"); precondition(test.inventory.map(\.layer) == layers && test.selection.isEmpty)
            test.edit("redo"); precondition(test.inventory.count == 6)
            test.edit("undo")
            // Color and width keep place and order.
            test.selectAll(); test.restyle(color: palette[2])
            precondition(test.inventory.allSatisfy { $0.stroke.color == palette[2] } && chosen().count == 4 && places() == start)
            precondition(test.board.sublayers! == test.inventory.map(\.layer))
            test.restyle(width: 6)
            precondition(test.inventory.map(\.stroke.width) == [6,6,3,6])
            test.edit("undo"); test.edit("undo")
            precondition(test.inventory.map(\.layer) == layers && test.inventory[0].stroke.color == palette[0])
            // Delete, and get everything back in order.
            drag(at(40,40), at(320,240)); test.deleteSelection()
            precondition(test.inventory.count == 1 && test.selection.isEmpty)
            test.edit("undo"); precondition(test.inventory.map(\.layer) == layers && test.board.sublayers! == layers)
            // Clearing the page is one step too, and stops an agent still drawing.
            var stopped = [String]()
            test.agentUndone = { stopped.append($0) }
            layers[3].name = "drawing"
            precondition(test.clearAll() && !test.hasInk && test.selection.isEmpty && stopped == ["drawing"])
            precondition(!test.clearAll())
            test.edit("undo"); precondition(test.inventory.map(\.layer) == layers && test.board.sublayers! == layers)
            test.edit("redo"); precondition(!test.hasInk)
            test.edit("undo"); layers[3].name = nil; test.agentUndone = nil
            // A right-click changes nothing until something is chosen from its menu.
            func pick(_ name: String, _ p: CGPoint) {
                let menu = test.contextMenu(at: p)
                precondition(test.inventory.map(\.layer) == layers)
                menu.performActionForItem(at: menu.items.firstIndex { $0.title == name }!)
            }
            for tool in [Tool.grab, .pen] {
                test.tool = tool
                pick("Delete", at(130,60))
                precondition(test.inventory.map(\.layer) == Array(layers.dropFirst()) && test.selection.isEmpty && test.tool == tool)
                test.edit("undo"); precondition(test.inventory.map(\.layer) == layers)
            }
            precondition(test.contextMenu(at: at(600,400)).items.contains { $0.title == "Clear page" && $0.isEnabled })
            // The whole-mark eraser: only ink it touches, and a box with its label.
            test.tool = .eraser; test.erasesWhole = true
            test.begin(at(200,200)); test.move(at(210,200))
            precondition(layers.allSatisfy { $0.opacity == 1 })
            test.move(at(210,220))
            precondition(layers[1].opacity < 0.5 && layers[2].opacity < 0.5 && layers[0].opacity == 1 && test.inventory.count == 4)
            test.end(); precondition(test.inventory.map(\.layer) == [layers[0], layers[3]])
            test.edit("undo")
            precondition(test.inventory.map(\.layer) == layers && layers.allSatisfy { $0.opacity == 1 && !$0.isHidden })
            // A tap inside a box or on its word takes the box. Dragging through does not.
            let title = test.inventory[2].stroke.bounds
            for p in [at(250,200), at(title.midX,title.midY)] {
                click(p); precondition(test.inventory.map(\.layer) == [layers[0], layers[3]])
                test.edit("undo"); precondition(test.inventory.map(\.layer) == layers)
            }
            drag(at(250,200), at(260,205)); click(at(600,400)); precondition(test.inventory.count == 4)
            test.erasesWhole = false; test.tool = .grab
            func texts() -> [String] { test.inventory.map { "\($0.stroke.tool)\($0.stroke.samples[0].point)" } }
            // A copy over the original keeps its own label, and leaves the other.
            click(at(100,170)); test.duplicateSelection(); test.select([])
            click(at(130,236)); precondition(chosen() == [4,5])
            click(at(100,170)); precondition(chosen() == [1,2])
            test.edit("undo"); precondition(test.inventory.map(\.layer) == layers)
            // Clicking the word in a box chooses the box. Dragging a copy where the
            // original's edge shows through moves only the copy.
            let word = test.inventory[2].stroke.bounds
            click(at(word.midX,word.midY)); precondition(chosen() == [1,2])
            click(at(word.midX,word.midY), adding: true); precondition(chosen().isEmpty)
            click(at(word.midX,word.midY), adding: true); precondition(chosen() == [1,2])
            // Dragging the word moves the box as well, chosen or not. Command, or a
            // word already chosen by itself, moves only the word.
            let center = at(word.midX,word.midY), aside = at(word.midX+20,word.midY+10), home = texts()
            func moved() -> [Int] { let now = texts(); return now.indices.filter { now[$0] != home[$0] } }
            for first in [false, true] {
                test.select([])
                if first { click(center) }
                drag(center, aside); precondition(moved() == [1,2] && chosen() == [1,2])
                test.edit("undo"); precondition(texts() == home)
            }
            test.begin(center, alone: true); test.move(aside); test.end()
            precondition(moved() == [2] && chosen() == [2])
            test.edit("undo"); test.select([])
            test.begin(center, alone: true); test.end(); precondition(chosen() == [2])
            drag(center, aside); precondition(moved() == [2])
            test.edit("undo"); precondition(texts() == home)
            click(center); precondition(chosen() == [1,2])
            test.duplicateSelection()
            let edge = test.inventory[1].stroke.bounds, before = texts()
            test.begin(at(edge.maxX,edge.midY+20)); test.move(at(edge.maxX+90,edge.midY+20)); test.end()
            precondition(Array(texts().prefix(4)) == Array(before.prefix(4)) && texts()[4] != before[4] && texts()[5] != before[5])
            test.edit("undo"); test.edit("undo"); precondition(test.inventory.map(\.layer) == layers); test.select([])
            // A chosen frame drawn around a mark later does not hold on to it.
            test.tool = .box; drag(at(380,60), at(560,140)); test.tool = .grab
            click(at(470,60), adding: true); precondition(chosen() == [4])
            let framed = texts()
            drag(at(450,100), at(450,300))
            precondition(texts()[3] != framed[3] && texts()[4] == framed[4])
            test.edit("undo"); test.edit("undo"); precondition(test.inventory.map(\.layer) == layers); test.select([])
            // A click with the box or arrow tool leaves no speck.
            for tool in [Tool.box, .arrow] { test.tool = tool; click(at(600,400)) }
            precondition(test.inventory.count == 4)
            // Reopened, a page can still take back what was deleted, step by step.
            test.tool = .grab
            let full = texts()
            test.tool = .eraser; test.begin(at(130,40)); test.move(at(130,80)); test.end()
            let cut = texts()
            test.tool = .grab; click(at(450,100)); test.deleteSelection()
            let last = texts(), left = test.memory
            precondition(left.removals.count == 2)
            let again = Canvas(screen: screen)
            again.frame = test.frame
            test.inventory.forEach { again.add($0.stroke) }
            again.remember(PageMemory(removals: left.removals, undrawn: [], count: 99)); precondition(again.removals.isEmpty)
            again.remember(left); precondition(again.removals.count == 2)
            func now() -> [String] { again.inventory.map { "\($0.stroke.tool)\($0.stroke.samples[0].point)" } }
            again.edit("undo"); precondition(now() == cut)
            again.edit("redo"); precondition(now() == last)
            again.edit("undo"); again.edit("undo"); precondition(now() == full)
            again.edit("undo"); precondition(now() == Array(full.dropLast()) && again.board.sublayers!.count == 3)
            again.edit("redo"); precondition(now() == full)
            test.edit("undo"); test.edit("undo"); precondition(texts() == full)
            // Marks drawn between and after deletions keep their turn, on
            // every visit, and nothing undone on the way is lost.
            func draw(_ x: CGFloat) { test.tool = .box; test.begin(at(x,300)); test.move(at(x+40,340)); test.end() }
            var states = [full]
            test.mark(layers[2]).stroke.typed = true
            test.selectAll(); test.deleteSelection(); states.append(texts())
            draw(100); states.append(texts())
            draw(200); states.append(texts())
            test.tool = .grab; click(at(100,320)); test.deleteSelection(); states.append(texts())
            draw(300); states.append(texts())
            var visit = test
            for _ in 0..<2 {
                let next = Canvas(screen: screen), kept = visit.memory
                precondition(kept.removals.map(\.after) == [0,1])
                next.frame = test.frame
                visit.inventory.forEach { next.add($0.stroke) }
                next.remember(kept)
                visit = next
            }
            func seen() -> [String] { visit.inventory.map { "\($0.stroke.tool)\($0.stroke.samples[0].point)" } }
            // Typed words brought back here are not a new request to Follow.
            var words: [Message] = []
            visit.rowsSent = { words += $0.filter { $0["text"] != nil } }
            for state in states.dropLast().reversed() { visit.edit("undo"); precondition(seen() == state) }
            precondition(!words.isEmpty && words.allSatisfy { $0["typed"] == nil })
            for state in states.dropFirst() { visit.edit("redo"); precondition(seen() == state) }
            // Undone marks can be redone after another visit too.
            visit.edit("undo")
            let back = Canvas(screen: screen), rest = visit.memory
            back.frame = test.frame
            visit.inventory.forEach { back.add($0.stroke) }
            back.remember(rest); visit = back
            precondition(seen() == states[states.count-2] && visit.canRedo)
            visit.edit("redo"); precondition(seen() == states.last!)
            for state in states.dropLast().reversed() { visit.edit("undo"); precondition(seen() == state) }
            for _ in 1..<states.count { test.edit("undo") }
            precondition(texts() == full)
            // A right-click during an eraser drag keeps every earlier step.
            let secondary = NSEvent.mouseEvent(with: .rightMouseDown, location: .zero, modifierFlags: [], timestamp: 0,
                                               windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
            draw(500); let kept = texts()
            test.tool = .eraser; test.begin(at(700,500)); test.rightMouseDown(with: secondary); precondition(texts() == kept)
            test.begin(at(500,320)); test.move(at(505,320)); test.rightMouseDown(with: secondary); precondition(texts() == kept)
            test.edit("undo"); precondition(texts() == full)
            test.selectAll(); test.tool = .pen; precondition(test.selection.isEmpty)

            // Highlighter: wide, uniform, never a box, and still cut by the eraser.
            test.tool = .marker
            test.begin(at(60,300))
            for p in [at(200,300),at(200,360),at(60,360),at(60,302)] { test.move(p) }
            test.end()
            let ink = test.inventory.last!
            precondition(ink.stroke.tool == .pen && ink.stroke.marker && ink.stroke.width == 18 && !ink.stroke.variable)
            precondition(ink.layer.opacity == markerOpacity && ink.stroke.color == "#FFC928")
            var row = ink.stroke.message(surface: "sketch", size: .zero, view: Viewport(), ms: 0)
            row["points"] = ink.stroke.samples.map(\.row)
            precondition(Stroke.restored(row)!.marker)
            test.tool = .eraser; test.begin(at(130,280)); test.move(at(130,320)); test.end()
            precondition(test.inventory.last!.stroke.marker)

            let image = test.picture()!
            precondition(image.width > 800 && image.height > 500)
            if !screen {
                try! NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])!
                    .write(to: output.appendingPathComponent("copied-image.png"))
                test.fit()
                let r = test.paperRect
                precondition(r[0] < 60 && r[1] < 60 && r[0]+r[2] > 500 && test.zoom > 1)
                test.edit("clear"); test.fit(); precondition(test.isAtHome && test.picture() == nil)
            }
        }
        // A private pasteboard, never the person's clipboard.
        let board = NSPasteboard(name: .init("grapho-check-\(UUID().uuidString)"))
        paper.add(mark(.pen, at(60,60), at(200,90)))
        copyPicture(to: board)
        precondition(board.data(forType: .png) != nil)
        board.releaseGlobally()
        paper.reset(); note("", delay: 0)
        let help = shortcutsView {}
        help.frame.size = help.fittingSize
        help.layoutSubtreeIfNeeded()
        func whole(_ view: NSView) -> Bool {
            let r = view.convert(view.bounds, to: help)
            guard !(view is NSTextField) || view.frame.width >= view.intrinsicContentSize.width && r.maxX <= help.bounds.maxX-20 else { return false }
            return view.subviews.allSatisfy(whole)
        }
        precondition(whole(help), "Shortcut text is clipped")
        let bitmap = help.bitmapImageRepForCachingDisplay(in: help.bounds)!
        help.cacheDisplay(in: help.bounds, to: bitmap)
        try! bitmap.representation(using: .png, properties: [:])!.write(to: output.appendingPathComponent("shortcuts.png"))
        print("Selection: marquee, shift, move, nudge, duplicate, restyle, delete, highlighter, fit and image verified.")
    }
}
