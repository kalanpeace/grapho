import AppKit

// Geometry for a partial eraser. A touched mark becomes straight runs along
// its visible curve. Only those runs are ever cut, at the edge of the tip.
extension Stroke {
    /// Length of both sides of an arrowhead at the size this mark was drawn.
    func head(_ a: CGPoint, _ b: CGPoint) -> [CGPoint] {
        let theta = atan2(b.y-a.y, b.x-a.x)
        let len = min(12*scale + width*1.5, hypot(b.y-a.y,b.x-a.x)*0.45)
        return [theta-0.52, theta+0.52].map { CGPoint(x: b.x-len*cos($0), y: b.y-len*sin($0)) }
    }

    var corner: CGFloat {
        let box = bounds
        return min(7*scale, min(box.width,box.height)/2)
    }

    /// Lines that follow the visible ink within a twentieth of a point.
    var runs: [InkRun] {
        guard let first = samples.first, let last = samples.last else { return [] }
        switch tool {
        case .text, .laser, .eraser, .grab, .marker: return []
        case .arrow:
            let wings = head(first.point, last.point)
            return [InkRun([first,last]), InkRun([Sample(wings[0],last.ms), last, Sample(wings[1],last.ms)])]
        case .box:
            let r = bounds, c = corner
            var points = [CGPoint]()
            for (x, y, start) in [(r.minX+c,r.minY+c,2), (r.maxX-c,r.minY+c,3), (r.maxX-c,r.maxY-c,0), (r.minX+c,r.maxY-c,1)] {
                for step in 0...8 {
                    let angle = (CGFloat(start) + CGFloat(step)/8) * .pi/2
                    points.append(CGPoint(x: x+c*cos(angle), y: y+c*sin(angle)))
                }
            }
            points.append(points[0])
            let span = Double(last.ms-first.ms) / Double(points.count-1)
            return [InkRun(points.enumerated().map { Sample($1, first.ms+Int((span*Double($0)).rounded())) }, closed: true)]
        case .pen:
            guard smooth, samples.count > 2 else { return [InkRun(samples)] }
            var samples = self.samples
            if variable {
                for i in 1..<(samples.count-1) {
                    let value = samples[i]
                    let p = value.displayed(between: self.samples[i-1].point, and: self.samples[i+1].point, scale: scale)
                    samples[i] = Sample(p, value.ms, value.nib)
                }
            }
            var line = [first]
            line.reserveCapacity(samples.count+16)
            var from = first
            for i in 1..<(samples.count-1) {
                let c = samples[i], next = samples[i+1]
                let to = Sample(between(c.point,next.point,0.5), (c.ms+next.ms)/2, c.nibBetween(next, 0.5))
                // Most samples are so close that one line per curve is enough.
                let bend = hypot(from.point.x-2*c.point.x+to.point.x, from.point.y-2*c.point.y+to.point.y)
                let count = max(1, min(32, Int((bend/(0.2*scale)).squareRoot().rounded(.up))))
                for step in 1..<max(count,1) {
                    let t = CGFloat(step)/CGFloat(count)
                    let p = between(between(from.point,c.point,t), between(c.point,to.point,t), t)
                    let ms = Double(from.ms)*(1-t)*(1-t) + 2*Double(c.ms)*t*(1-t) + Double(to.ms)*t*t
                    line.append(Sample(p, Int(ms.rounded()), from.nibBetween(to, t)))
                }
                line.append(to)
                from = to
            }
            line.append(last)
            return [InkRun(line)]
        }
    }

    /// One line left over from this mark. Its points are already final.
    func piece(_ run: InkRun) -> Stroke {
        Stroke(tool: .pen, samples: run.samples, color: color, width: width, smooth: false, marker: marker, scale: scale)
    }
}

func between(_ a: CGPoint, _ b: CGPoint, _ t: CGFloat) -> CGPoint {
    CGPoint(x: a.x+(b.x-a.x)*t, y: a.y+(b.y-a.y)*t)
}

/// A round tip dragged along one straight line.
struct Sweep {
    let a: CGPoint, b: CGPoint, reach: CGFloat
    let area: CGRect
    private let dx: CGFloat, dy: CGFloat, length: CGFloat

    init(_ a: CGPoint, _ b: CGPoint, reach: CGFloat) {
        self.a = a; self.b = b; self.reach = reach
        let length = hypot(b.x-a.x, b.y-a.y)
        self.length = length
        dx = length > 0 ? (b.x-a.x)/length : 0
        dy = length > 0 ? (b.y-a.y)/length : 0
        area = CGRect(x: min(a.x,b.x), y: min(a.y,b.y), width: abs(b.x-a.x), height: abs(b.y-a.y))
            .insetBy(dx: -reach, dy: -reach)
    }

    /// The part of the line from p to q under the tip, as fractions. The swept
    /// shape is convex, so this is always a single interval.
    func covered(_ p: CGPoint, _ q: CGPoint) -> (CGFloat, CGFloat)? {
        if max(p.x,q.x) < area.minX || min(p.x,q.x) > area.maxX ||
           max(p.y,q.y) < area.minY || min(p.y,q.y) > area.maxY { return nil }
        let vx = q.x-p.x, vy = q.y-p.y
        let size = vx*vx + vy*vy
        var low = CGFloat.infinity, high = -CGFloat.infinity
        func disc(_ c: CGPoint) {
            let fx = p.x-c.x, fy = p.y-c.y
            let inside = fx*fx + fy*fy - reach*reach
            guard size > 1e-18 else {
                if inside <= 0 { low = 0; high = 1 }
                return
            }
            let half = fx*vx + fy*vy
            let root = half*half - size*inside
            guard root > 0 else { return }
            let s = root.squareRoot()
            let start = max(0, (-half-s)/size), end = min(1, (-half+s)/size)
            if start < end { low = min(low,start); high = max(high,end) }
        }
        disc(a)
        if length > 0 {
            disc(b)
            // The straight middle, along and across the direction of travel.
            var start: CGFloat = 0, end: CGFloat = 1
            func clip(_ origin: CGFloat, _ slope: CGFloat, _ lower: CGFloat, _ upper: CGFloat) {
                if abs(slope) < 1e-12 {
                    if origin < lower || origin > upper { end = -1 }
                    return
                }
                let one = (lower-origin)/slope, two = (upper-origin)/slope
                start = max(start, min(one,two)); end = min(end, max(one,two))
            }
            let fx = p.x-a.x, fy = p.y-a.y
            clip(fx*dx+fy*dy, vx*dx+vy*dy, 0, length)
            clip(fy*dx-fx*dy, vy*dx-vx*dy, -reach, reach)
            if start < end || (start == end && size <= 1e-18) { low = min(low,start); high = max(high,end) }
        }
        return low < high ? (low,high) : nil
    }
}

extension Sweep {
    /// For filled shapes such as letters.
    func touches(_ ink: CGPath) -> Bool {
        guard ink.boundingBoxOfPath.intersects(area) else { return false }
        let path = CGMutablePath()
        path.move(to: a); path.addLine(to: CGPoint(x: b.x, y: b.y == a.y && b.x == a.x ? b.y+reach*0.001 : b.y))
        let trail = path.copy(strokingWithWidth: reach*2, lineCap: .round, lineJoin: .round, miterLimit: 1)
        return !trail.intersection(ink).isEmpty
    }
}

struct InkRun {
    let samples: [Sample]
    let closed: Bool
    let box: CGRect
    var layer: CALayer?

    init(_ samples: [Sample], closed: Bool = false) {
        self.samples = samples
        self.closed = closed
        var minX = CGFloat.infinity, minY = minX, maxX = -minX, maxY = -minX
        for s in samples {
            minX = min(minX,s.point.x); maxX = max(maxX,s.point.x)
            minY = min(minY,s.point.y); maxY = max(maxY,s.point.y)
        }
        box = CGRect(x: minX, y: minY, width: maxX-minX, height: maxY-minY)
    }

    func touches(_ tip: Sweep) -> Bool {
        guard box.insetBy(dx: -0.001, dy: -0.001).intersects(tip.area) else { return false }
        if samples.count == 1 { return tip.covered(samples[0].point, samples[0].point) != nil }
        return (1..<samples.count).contains { tip.covered(samples[$0-1].point, samples[$0].point) != nil }
    }

    /// What is left after one movement of the tip. Nil means nothing was touched.
    func cut(_ tip: Sweep, speck: CGFloat) -> [InkRun]? {
        guard touches(tip) else { return nil }
        guard samples.count > 1 else { return [] }
        var parts = [[Sample]](), line = [samples[0]]
        func close() {
            if line.count > 1 { parts.append(line) }
            line.removeAll(keepingCapacity: true)
        }
        for i in 1..<samples.count {
            let p = samples[i-1], q = samples[i]
            guard let (start,end) = tip.covered(p.point,q.point) else {
                if line.isEmpty { line.append(p) }
                line.append(q)
                continue
            }
            func at(_ t: CGFloat) -> Sample {
                Sample(between(p.point,q.point,t), p.ms+Int((Double(q.ms-p.ms)*t).rounded()), p.nibBetween(q, t))
            }
            if start > 0 {
                if line.isEmpty { line.append(p) }
                line.append(at(start))
            }
            close()
            if end < 1 { line = [at(end), q] }
        }
        close()
        // A closed outline has no seam. Join both sides of its starting point.
        if closed, parts.count > 1, parts[0][0].point == samples[0].point,
           parts.last!.last!.point == samples.last!.point {
            let tail = parts.removeLast()
            parts[0] = tail + parts[0].dropFirst()
        }
        return parts.compactMap { part in
            var length: CGFloat = 0
            for i in 1..<part.count where length < speck {
                length += hypot(part[i].point.x-part[i-1].point.x, part[i].point.y-part[i-1].point.y)
            }
            return length < speck ? nil : InkRun(part)
        }
    }
}
