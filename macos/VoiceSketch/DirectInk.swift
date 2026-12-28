import AppKit
import QuartzCore

// Ink an agent draws for real, over the same private socket as suggestions.
// It never moves the pointer, takes focus or waits for the user's pen. Each
// drawing is one named group, so an undo takes back what it drew
// since the person's last change and stops the rest.
extension SketchApp {
    @objc func toggleDirectInk() {
        drawsDirectly.toggle()
        if !isTesting { UserDefaults.standard.set(!drawsDirectly, forKey: "ReviewAllAgentInk") }
        syncAgentMenus()
        note(drawsDirectly ? "Agents can draw directly. ⌘Z takes a drawing back." :
            "Agents can only suggest marks. You keep or dismiss each one.")
    }

    /// `error` ends the drawing. `refused` is about one mark, so others can follow.
    func drawInk(_ body: Message, link: CanvasLink) -> Message {
        let sheet = active
        guard canvasLink === link, link.active, let ledger, directory != nil, !finishing, !switching,
              !disconnected, !sheet.restoring, sheet.window?.attachedSheet == nil else {
            return ["error": "The board is closed or busy."]
        }
        guard drawsDirectly else { return ["error": "Direct drawing was turned off in Grapho."] }
        guard body["board"] as? String == link.token else {
            return ["error": "The surface changed. Start again on this one."]
        }
        guard let group = body["group"] as? String, !group.isEmpty, group.utf8.count <= 64,
              link.proposal?.id != group else { return ["error": "Invalid drawing."] }
        // The person already took it all back, so a replacement can go ahead.
        if body.count == 3, body["undo"] as? Bool == true, sheet.count(of: group) == 0 { return ["drawn": 0] }
        let stopped = link.stoppedInk.contains(group)
        guard link.inkCount < 4000 else { return ["error": "Start a new page before drawing more."] }

        if body["undo"] != nil {
            // Take back only this drawing, and only while it is on top.
            guard body.count == 3, body["undo"] as? Bool == true, !sheet.isBusy,
                  sheet.undoGroup == group else { return ["refused": "Only this drawing can be undone, while nothing is above it."] }
            sheet.edit("undo")
            if !stopped { link.stoppedInk.remove(group) }
            return ["drawn": sheet.count(of: group)]
        }
        guard !stopped else { return ["error": "The user removed this drawing."] }
        do {
            guard Set(body.keys) == ["board","group","marks","color","width"],
                  let records = body["marks"] as? [Message], (1...12).contains(records.count),
                  let color = body["color"] as? String, palette.contains(color),
                  let width = body["width"] as? NSNumber, (1...12).contains(width.doubleValue) else {
                throw fail("Invalid mark.")
            }
            let strokes = try sheet.agentInk(records, color: color, width: width.doubleValue)
            if let avoid = reservedControls, strokes.contains(where: {
                $0.runs(into: avoid)
            }) { throw fail("Keep clear of the Screen controls in the avoid rectangle.") }
            // Count from the last mark, unless something else changed the page.
            let known = link.inkTally.flatMap { $0.group == group && $0.revision == sheet.revision ? $0.count : nil }
            let rows = sheet.applySuggestion(strokes, batch: group)
            ledger.submit(["action": "batch", "marks": rows])
            link.inkCount += strokes.count
            sheet.reveal(last: strokes.count, after: &link.inkFree)
            let drawn = known.map { $0 + strokes.count } ?? sheet.count(of: group)
            link.inkTally = (group, sheet.revision, drawn)
            var answer: Message = ["drawn": drawn]
            let r = sheet.paperRect, view = CGRect(x: r[0], y: r[1], width: r[2], height: r[3])
            if strokes.contains(where: { !view.contains($0.bounds) }) { answer["outside_view"] = true }
            return answer
        } catch { return ["refused": error.localizedDescription] }
    }
}

private extension Stroke {
    /// A bent or slanted line can pass beside the controls while the rectangle
    /// around it covers them, so follow the line itself.
    func runs(into area: CGRect) -> Bool {
        guard tool == .pen || tool == .arrow, samples.count > 1 else {
            return bounds.insetBy(dx: -width, dy: -width).intersects(area)
        }
        let near = area.insetBy(dx: -width/2-1, dy: -width/2-1)
        var lines = zip(samples, samples.dropFirst()).map { ($0.point, $1.point) }
        if tool == .arrow {
            let a = samples[0].point, b = samples.last!.point
            lines += head(a, b).map { (b, $0) }
        }
        return lines.contains { p, q in
            // The part of this stretch that lies between each pair of sides.
            var low: CGFloat = 0, high: CGFloat = 1
            for (from, by, least, most) in [(p.x, q.x-p.x, near.minX, near.maxX), (p.y, q.y-p.y, near.minY, near.maxY)] {
                if by == 0 {
                    if from < least || from > most { return false }
                    continue
                }
                let s = (least-from)/by, t = (most-from)/by
                low = max(low, min(s, t)); high = min(high, max(s, t))
            }
            return low <= high
        }
    }
}

extension Canvas {
    /// The drawing that undo would take back next. A later move or recolor by
    /// the person is not one, even with agent ink on top.
    var undoGroup: String? {
        if case .mark(let layer)? = done.last { return layer.name }
        return nil
    }
    func count(of group: String) -> Int { marks.reduce(0) { $0 + ($1.name == group ? 1 : 0) } }

    /// Paper can scroll while an agent draws, so ink there may leave the view.
    /// Screen has no such place. Everything is checked before any of it is added.
    func agentInk(_ records: [Message], color: String, width: CGFloat) throws -> [Stroke] {
        let invalid = fail("Use finite coordinates near the visible page.")
        let r = paperRect
        let view = CGRect(x: r[0], y: r[1], width: r[2], height: r[3])
        let area = screen ? view : view.insetBy(dx: -4*view.width, dy: -4*view.height)
        func number(_ value: Any?) throws -> CGFloat {
            guard let n = value as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(), n.doubleValue.isFinite else { throw invalid }
            return n.doubleValue
        }
        func point(_ x: Any?, _ y: Any?) throws -> CGPoint {
            let p = CGPoint(x: try number(x), y: try number(y))
            guard area.contains(p) else { throw screen ? fail("Stay inside the screen.") : invalid }
            return p
        }
        let unit = paperUnits(1), stamp = clock()
        var result = [Stroke]()
        for record in records {
            func stroke(_ tool: Tool, _ samples: [Sample], text: String = "") -> Stroke {
                Stroke(tool: tool, samples: samples, color: color, width: paperUnits(width), text: text,
                       scale: unit, fontSize: labelFontSize)
            }
            let kind = record["kind"] as? String
            if kind == "pen" {
                guard record.count == 2, let pairs = record["points"] as? [[Any]], (2...512).contains(pairs.count),
                      pairs.allSatisfy({ $0.count == 2 }) else { throw fail("Use 2 to 512 [x,y] points.") }
                var line = [CGPoint]()
                for pair in pairs {
                    let p = try point(pair[0], pair[1])
                    if line.last != p { line.append(p) }
                }
                guard line.count > 1 else { throw fail("Nothing to draw there.") }
                result.append(stroke(.pen, naturalInk ? penSamples(line, ms: stamp) : line.map { Sample($0, stamp) }))
                continue
            }
            let a = try point(record["x"], record["y"])
            var label: Stroke?
            if let value = record["text"] {
                guard let text = value as? String, !text.trimmingCharacters(in: .whitespaces).isEmpty, text.count <= 100,
                      text.utf8.count <= 400, text.rangeOfCharacter(from: .controlCharacters) == nil else {
                    throw fail("Use one line of up to 100 characters.")
                }
                label = stroke(.text, [Sample(a, stamp)], text: text)
            }
            switch kind {
            case "label":
                guard let label else { throw invalid }
                guard !screen || view.contains(label.bounds) else { throw fail("That text runs off the screen.") }
                result.append(label)
            case "box", "arrow":
                let b = try point(record["x2"], record["y2"])
                let shape = stroke(kind == "box" ? .box : .arrow, [Sample(a, stamp), Sample(b, stamp)])
                guard hypot(b.x-a.x, b.y-a.y) > 4*unit else { throw fail("That mark is too small to see.") }
                guard kind == "arrow" || min(shape.bounds.width, shape.bounds.height) >= 12*unit else {
                    throw fail("That box is too small.")
                }
                result.append(shape)
                if var label, kind == "box" {
                    let size = label.bounds.size, box = shape.bounds
                    guard size.width + 12*unit <= box.width, size.height + 6*unit <= box.height else {
                        throw fail("Make the box at least \(Int((size.width+12*unit).rounded(.up))) × \(Int((size.height+6*unit).rounded(.up))) for that label.")
                    }
                    label.samples = [Sample(CGPoint(x: box.midX-size.width/2, y: box.midY-size.height/2), stamp)]
                    result.append(label)
                }
            default: throw invalid
            }
        }
        return result
    }

    // Use the pen's own width rule, as if a hand slowed into each bend. The
    // journal keeps the actual time. Only the width comes from this pace.
    private func penSamples(_ line: [CGPoint], ms: Int) -> [Sample] {
        var ink = [Sample(line[0], 0, 116)]
        var time: CGFloat = 0
        for i in 1..<line.count {
            let a = line[i-1], b = line[i], c = line[min(i+1, line.count-1)]
            let size = hypot(b.x-a.x, b.y-a.y), next = hypot(c.x-b.x, c.y-b.y)
            let bend = next > 0 ? 1 - ((b.x-a.x)*(c.x-b.x) + (b.y-a.y)*(c.y-b.y))/(size*next) : 0
            // Points per millisecond at each end, in a bend and along a line.
            let ends = min(1, CGFloat(min(i, line.count-1-i))/6)
            time += size*zoom / ((0.25 + 0.55*ends) / (1 + 6*bend))
            Sample.appendInk(Sample(b, Int(time.rounded())), to: &ink, zoom: zoom)
        }
        return ink.map { Sample($0.point, ms, $0.nib) }
    }

    /// Show new ink being drawn, one mark after another. It is already on the
    /// page and saved. A long queue plays faster, never late.
    func reveal(last count: Int, after free: inout CFTimeInterval) {
        guard !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let now = CACurrentMediaTime()
        var start = max(now, min(free, now + 0.35))
        for layer in marks.suffix(count) {
            let stroke = mark(layer).stroke
            guard stroke.tool == .pen else { continue }
            let trail = CGMutablePath()
            trail.addLines(between: stroke.samples.map(\.point))
            let length = zip(stroke.samples, stroke.samples.dropFirst()).reduce(0) {
                $0 + hypot($1.1.point.x-$1.0.point.x, $1.1.point.y-$1.0.point.y)
            } * zoom
            let duration = min(0.32, 0.06 + length/3200)
            let mask = CAShapeLayer()
            immediately {
                mask.path = trail
                mask.fillColor = nil
                mask.strokeColor = NSColor.black.cgColor
                mask.lineCap = .round; mask.lineJoin = .round
                mask.lineWidth = stroke.width*2 + 6*stroke.scale
                layer.mask = mask
            }
            CATransaction.begin()
            CATransaction.setCompletionBlock { [weak layer, weak mask] in
                if let layer, let mask, layer.mask === mask { immediately { layer.mask = nil } }
            }
            let trace = CABasicAnimation(keyPath: "strokeEnd")
            trace.fromValue = 0; trace.toValue = 1
            trace.beginTime = layer.convertTime(start, from: nil)
            trace.duration = duration
            trace.fillMode = .backwards
            trace.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            mask.add(trace, forKey: "pen")
            CATransaction.commit()
            start += duration * 0.8
        }
        free = start
    }
}
