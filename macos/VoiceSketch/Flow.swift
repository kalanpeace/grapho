import AppKit

// The sender fixes the rectangle and total number of steps before showing
// the first label. Each subsequent packet contains the complete prefix.
struct FlowSpec {
    let steps: [String]
    let area: CGRect
    let count: Int

    init(_ value: Any, partial: Bool = false) throws {
        let keys: Set<String> = partial ? ["steps","area","count"] : ["steps","area"]
        guard let flow = value as? Message, Set(flow.keys) == keys,
              let steps = flow["steps"] as? [String], (1...5).contains(steps.count),
              steps.allSatisfy({
                  $0.utf8.count <= 400 && $0.count <= 100 &&
                  !$0.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty &&
                  $0.rangeOfCharacter(from:.controlCharacters.union(.newlines)) == nil
              }) else { throw fail("Use flow with an area and 2 to 5 short, single-line step names.") }
        if partial {
            guard let n = flow["count"] as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID(),
                  (2...5).contains(n.intValue), n.doubleValue == Double(n.intValue), steps.count <= n.intValue else {
                throw fail("A draft needs a total of 2 to 5 steps and at least one step name.")
            }
            count = n.intValue
        } else {
            guard steps.count >= 2 else { throw fail("Use 2 to 5 steps in a flow.") }
            count = steps.count
        }
        self.steps = steps
        guard let a = flow["area"] as? [NSNumber], a.count == 4,
              a.allSatisfy({ CFGetTypeID($0) != CFBooleanGetTypeID() && abs($0.doubleValue) < 1_000_000 }),
              a[2].doubleValue > 0, a[3].doubleValue > 0 else {
            throw fail("Use flow area [left,top,width,height] with positive width and height.")
        }
        area = CGRect(x:a[0].doubleValue, y:a[1].doubleValue, width:a[2].doubleValue, height:a[3].doubleValue)
    }
}

extension Canvas {
    // Expand to ordinary labeled boxes and arrows. The same suggestion validator,
    // preview, undo group and saved stroke format handle either input.
    func flowLayout(_ flow: FlowSpec, streaming: Bool = false) throws -> ([Message], CGRect) {
        let area = flow.area, steps = flow.steps, count = flow.count
        let v = paperRect
        guard CGRect(x:v[0],y:v[1],width:v[2],height:v[3]).contains(area) else {
            throw fail("Keep the whole flow area in the current viewport.")
        }

        // Measure at the actual paper font size. Share extra space evenly across
        // nodes and gaps, then center the row instead of stretching long arrows.
        let unit = 1 / zoom
        let edge = 4 * unit   // Stroke and Screen keyline.
        let sizes = steps.map { labelSize($0, labelFontSize) }
        var widths = sizes.map { max(44 * unit, $0.width + 20 * unit) }
        if streaming {
            // Reserve an equal slot for each future box. Fall back to measured
            // widths only when a long label cannot fit in a regular slot.
            let slot = min(180 * unit, (area.width - 2 * edge - CGFloat(count - 1) * 60 * unit) / CGFloat(count))
            if widths.allSatisfy({ $0 <= slot }) {
                widths = Array(repeating:slot, count:count)
            } else {
                widths += Array(repeating:44 * unit, count:count - steps.count)
            }
        }
        let minGap = 36 * unit
        let minWidth = widths.reduce(0,+) + CGFloat(count - 1) * minGap + 2 * edge
        let minHeight = sizes[0].height + 16 * unit + 2 * edge
        guard area.width >= minWidth, area.height >= minHeight else {
            throw fail("These steps need a flow area at least \(Int(ceil(minWidth))) × \(Int(ceil(minHeight))). Use shorter names or a larger area.")
        }
        let extra = min(40 * unit, (area.width - minWidth) / CGFloat(2 * count - 1))
        let gap = minGap + extra
        let width = minWidth - 2 * edge + extra * CGFloat(2 * count - 1)
        let height = min(64 * unit, area.height - 2 * edge)
        let frame = CGRect(x:area.midX - width/2, y:area.midY - height/2, width:width, height:height)
        var boxes = [Message](), arrows = [Message]()
        var x = frame.minX
        for (index, step) in steps.enumerated() {
            let right = x + widths[index] + extra
            boxes.append(["kind":"box", "text":step, "x":x, "y":frame.minY, "x2":right, "y2":frame.maxY])
            if index < steps.count - 1 {
                arrows.append(["kind":"arrow", "x":right + 7 * unit, "y":frame.midY,
                               "x2":right + gap - 7 * unit, "y2":frame.midY])
            }
            x = right + gap
        }
        return (boxes + arrows, frame.insetBy(dx:-edge, dy:-edge))
    }
}
