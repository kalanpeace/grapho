import AppKit

extension Sample {
    // 128 is the selected pen width. Zero retains the original uniform path.
    func nibBetween(_ other: Sample, _ t: CGFloat) -> UInt8 {
        UInt8((CGFloat(nib) + CGFloat(Int(other.nib) - Int(nib)) * t).rounded())
    }

    /// Store speed as a width, leaving coordinates and time untouched.
    static func appendInk(_ sample: Sample, to line: inout [Sample], zoom: CGFloat) {
        let i = line.count - 1
        let b = line[i], c = sample.point
        let dx = c.x - b.point.x, dy = c.y - b.point.y
        let distance = (dx*dx + dy*dy).squareRoot() * zoom
        let speed = distance / CGFloat(max(1, sample.ms - b.ms))
        let target = 144 - min(62, speed * 72)
        var tip = sample
        tip.nib = UInt8((CGFloat(b.nib) * 0.73 + target * 0.27).rounded())
        line.append(tip)
    }

    // Visual correction only. Never shift a circle's bounds in the agent feed.
    // Work normal to the chord, in view points, preserving corners and gaps.
    func displayed(between a: CGPoint, and c: CGPoint, scale: CGFloat) -> CGPoint {
        let x = c.x-a.x, y = c.y-a.y, dx = c.x-point.x, dy = c.y-point.y
        let length2 = x*x + y*y
        guard length2 > 0, length2 <= 144*scale*scale else { return point }
        let t = (dx*x + dy*y) / length2
        let ex = dx-x*t, ey = dy-y*t
        guard t > 0.15 && t < 0.85, ex*ex + ey*ey <= 1.44*scale*scale,
              (point.x-a.x)*dx + (point.y-a.y)*dy > 0 else { return point }
        return CGPoint(x: point.x+ex*0.45, y: point.y+ey*0.45)
    }
}

extension Stroke {
    var variable: Bool { tool == .pen && (samples.first?.nib ?? 0) != 0 }
}

/// Rounded ribbon with the same quadratic interpolation as the centerline.
/// The outline also drives the thin white backing on Screen. See render.rs.
func inkOutline(_ samples: [Sample], from start: Int = 0, width: CGFloat, scale: CGFloat, smooth: Bool) -> CGPath {
    let path = CGMutablePath()
    let last = samples.count-1, end = samples[last].point
    if start == last {
        let r = width * CGFloat(samples[last].nib) / 256
        path.addEllipse(in: CGRect(x: end.x-r, y: end.y-r, width: 2*r, height: 2*r))
        path.move(to: end)
        return path
    }
    var sides = [(CGPoint, CGPoint)]()
    sides.reserveCapacity(last-start+1)
    var a = samples[start].point, p = a
    for i in start...last {
        let b: CGPoint
        if smooth && i+1 < last {
            b = samples[i+1].displayed(between: samples[i].point, and: samples[i+2].point, scale: scale)
        } else { b = samples[min(i+1,last)].point }
        let dx = b.x-a.x, dy = b.y-a.y
        let factor = width * CGFloat(samples[i].nib) / (256 * max(0.00001, (dx*dx + dy*dy).squareRoot()))
        let x = -dy * factor, y = dx * factor
        sides.append((CGPoint(x: p.x+x, y: p.y+y), CGPoint(x: p.x-x, y: p.y-y)))
        a = p; p = b
    }
    func edge(_ control: CGPoint, _ next: CGPoint) {
        if smooth {
            path.addQuadCurve(to: CGPoint(x: (control.x+next.x)/2, y: (control.y+next.y)/2), control: control)
        } else { path.addLine(to: control) }
    }
    func cap(_ a: CGPoint, _ b: CGPoint) {
        let x = (a.y-b.y)/2, y = (b.x-a.x)/2
        let middle = CGPoint(x: (a.x+b.x)/2+x, y: (a.y+b.y)/2+y)
        path.addQuadCurve(to: middle, control: CGPoint(x: a.x+x, y: a.y+y))
        path.addQuadCurve(to: b, control: CGPoint(x: b.x+x, y: b.y+y))
    }
    let n = sides.count - 1
    path.move(to: sides[0].0)
    for i in 1..<n { edge(sides[i].0, sides[i+1].0) }
    path.addLine(to: sides[n].0)
    cap(sides[n].0, sides[n].1)
    for i in (1..<n).reversed() { edge(sides[i].1, sides[i-1].1) }
    path.addLine(to: sides[0].1)
    cap(sides[0].1, sides[0].0)
    path.closeSubpath()
    path.move(to: end)
    return path
}

extension Stroke {
    // Fit only a deliberately held line or single closed ellipse. Preserve
    // direction, start angle and time span so "this circle" still resolves.
    mutating func fitHeld(in box: CGRect, loop: Bool, zoom: CGFloat) -> Bool {
        let a = samples[0], b = samples.last!
        let dx = b.point.x-a.point.x, dy = b.point.y-a.point.y
        let length = hypot(dx,dy)
        if loop {
            let rx = box.width/2, ry = box.height/2
            guard min(rx,ry)*zoom >= 12, length <= max(8/zoom, 0.55*min(rx,ry)) else { return false }
            var sweep: CGFloat = 0, travel: CGFloat = 0, start: CGFloat = 0, previous: CGFloat = 0
            for (i,s) in samples.enumerated() {
                let x = (s.point.x-box.midX)/rx, y = (s.point.y-box.midY)/ry
                guard abs(hypot(x,y)-1) <= 0.19 else { return false }
                let angle = atan2(y,x)
                if i == 0 { start = angle } else {
                    let change = (angle-previous).remainder(dividingBy: 2 * .pi)
                    guard abs(change) < 1.15 else { return false }
                    sweep += change; travel += abs(change)
                }
                previous = angle
            }
            guard abs(sweep) >= 5.8, travel < 7.5 else { return false }
            let step: CGFloat = (sweep < 0 ? -2 : 2) * .pi / 64
            samples = (0...64).map { index in
                let angle = start + CGFloat(index % 64) * step
                let p = CGPoint(x: box.midX + rx*cos(angle), y: box.midY + ry*sin(angle))
                return Sample(p, a.ms + Int(Double(b.ms-a.ms) * Double(index) / 64))
            }
        } else {
            guard length*zoom >= 36 else { return false }
            let tolerance = min(9/zoom, max(2.5/zoom, 0.045*length))
            var previous: CGFloat = 0
            for s in samples {
                let x = s.point.x-a.point.x, y = s.point.y-a.point.y
                let along = (dx*x+dy*y)/length
                guard abs(dx*y-dy*x) <= tolerance*length, along >= previous-tolerance else { return false }
                previous = max(along, previous)
            }
            samples = [Sample(a.point,a.ms), Sample(b.point,b.ms)]
        }
        smooth = false
        assisted = true
        return true
    }
}
