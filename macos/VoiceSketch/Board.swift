import AppKit

typealias Message = [String: Any]
func fail(_ message: String) -> NSError {
    NSError(domain: "VoiceSketch", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
}

// Serialize and acknowledge commands off the event thread. Only completed marks
// cross this pipe. One ordered stream keeps undo and Finish behind the last mark.
final class Ledger {
    private let queue = DispatchQueue(label: "VoiceSketch.board", qos: .userInitiated, autoreleaseFrequency: .workItem)
    private let child = Process()
    private let input = Pipe(), output = Pipe()
    private var error: Error?
    var onError: (String) -> Void = { _ in }
    var onDisconnect: (String) -> Void = { _ in }

    // Commands the worker has not confirmed. It confirms a change only once
    // that change is written to the draft on disk.
    private(set) var waiting = 0
    var onProgress: () -> Void = {}

    var workerPID: pid_t { child.processIdentifier }

    func open(_ ready: @escaping (Message) -> Void) {
        queue.async {
            do {
                let resources = Bundle.main.resourceURL!
                self.child.executableURL = resources.appendingPathComponent("voice-sketch-worker")
                self.child.arguments = ["--native"]
                self.child.standardInput = self.input
                self.child.standardOutput = self.output
                try self.child.run()
                let reply = try self.readReply()
                if let reason = reply["error"] as? String { throw fail(reason) }
                DispatchQueue.main.async { ready(reply) }
            } catch { self.failed(error) }
        }
    }

    private func readReply() throws -> Message {
        var data = Data()
        repeat {
            var descriptor = pollfd(fd: output.fileHandleForReading.fileDescriptor, events: Int16(POLLIN), revents: 0)
            var status: Int32
            repeat { status = poll(&descriptor, 1, 30_000) } while status < 0 && errno == EINTR
            if status == 0 { throw fail("The board service took over 30 seconds. Check the saved folder before retrying.") }
            guard status > 0 else { throw fail("The board connection closed.") }
            let chunk = output.fileHandleForReading.availableData
            if chunk.isEmpty { throw fail("The local board service closed. Reopen Grapho.") }
            data.append(chunk)
        } while data.last != 10
        guard let value = try JSONSerialization.jsonObject(with: data) as? Message else {
            throw fail("Invalid response from the board service.")
        }
        return value
    }

    private func failed(_ error: Error) {
        self.error = error
        try? input.fileHandleForWriting.close()
        DispatchQueue.main.async { self.onDisconnect(error.localizedDescription) }
    }

    // Coalesce marks only if the writer is already busy. Never wait for
    // another stroke. An edit or command closes the batch immediately.
    private final class Batch { var items: [() -> Message] = [] }
    private var collecting: Batch?
    private let lock = NSLock()

    func send(_ stroke: @escaping () -> Message) {
        lock.lock()
        defer { lock.unlock() }
        if let collecting, collecting.items.count < 32 {
            collecting.items.append(stroke)
            return
        }
        let batch = Batch()
        batch.items = [stroke]
        collecting = batch
        enqueue({
            self.lock.lock()
            if self.collecting === batch { self.collecting = nil }
            self.lock.unlock()
            if batch.items.count == 1 { return batch.items[0]() }
            return ["action":"batch", "marks":batch.items.map { $0() }]
        }, then: nil)
    }

    /// Publish related changes together, in order. Packing long strokes stays
    /// off the event thread.
    func submit(rows: [() -> Message]) { submit(groups: rows.map { [$0] }) }
    /// The rows of one group always arrive together, however many there are.
    func submit(groups: [[() -> Message]]) {
        var parts = [[() -> Message]]()
        for group in groups {
            if let last = parts.last, last.count+group.count <= 200 { parts[parts.count-1] += group }
            else { parts.append(group) }
        }
        for part in parts where !part.isEmpty {
            lock.lock()
            collecting = nil
            enqueue({
                part.count == 1 ? part.first!() : ["action":"batch", "marks":part.map { $0() }]
            }, then: nil)
            lock.unlock()
        }
    }

    private func enqueue(_ payload: @escaping () -> Message, then: ((Message) -> Void)?) {
        waiting += 1
        if waiting == 1 { onProgress() }
        queue.async {
            defer {
                DispatchQueue.main.async {
                    self.waiting -= 1
                    if self.waiting == 0 { self.onProgress() }
                }
            }
            if self.error != nil { return }
            do {
                var bytes = try JSONSerialization.data(withJSONObject: payload(), options: [.withoutEscapingSlashes])
                bytes.append(10)
                try self.input.fileHandleForWriting.write(contentsOf: bytes)
                let reply = try self.readReply()
                if reply["fatal"] as? Bool == true {
                    throw fail(reply["error"] as? String ?? "The local board closed.")
                }
                if let reason = reply["error"] as? String {
                    DispatchQueue.main.async { self.onError(reason) }
                } else if let then {
                    DispatchQueue.main.async { then(reply) }
                }
            } catch { self.failed(error) }
        }
    }
    func submit(_ message: Message, then: ((Message) -> Void)? = nil) {
        lock.lock()
        collecting = nil
        enqueue({ message }, then: then)
        lock.unlock()
    }
}

let palette = ["#20242A", "#2068D6", "#D04535", "#147A63"]
extension NSColor {
    convenience init(hex: String) {
        let n = Int(hex.dropFirst(), radix: 16) ?? 0
        self.init(srgbRed: CGFloat(n >> 16)/255, green: CGFloat(n >> 8 & 255)/255,
                  blue: CGFloat(n & 255)/255, alpha: 1)
    }
}

enum Tool: String {
    case pen, eraser, grab, box, arrow, text, laser
    /// A highlighter. Its ink is saved as a pen stroke with `marker`.
    case marker
}

struct Sample {
    let point: CGPoint
    let ms: Int
    var nib: UInt8
    init(_ point: CGPoint, _ ms: Int, _ nib: UInt8 = 0) {
        self.point = point; self.ms = ms; self.nib = nib
    }
    var row: [Double] { [point.x, point.y, Double(ms)] }
}

struct Viewport {
    var origin = CGPoint.zero
    var zoom: CGFloat = 1
    var value: [CGFloat] { [origin.x, origin.y, zoom] }
    func world(_ point: CGPoint) -> CGPoint {
        CGPoint(x: point.x / zoom + origin.x, y: point.y / zoom + origin.y)
    }
    mutating func magnify(by factor: CGFloat, at point: CGPoint) {
        let fixed = world(point)
        zoom = min(6, max(0.2, zoom * factor))
        origin = CGPoint(x: fixed.x - point.x/zoom, y: fixed.y - point.y/zoom)
    }
}

struct Stroke {
    var tool: Tool
    var samples: [Sample]
    var color: String
    var width: CGFloat
    var text = ""
    /// The person typed these words here. Pasted, copied, agent-written and
    /// reopened words never count, so Follow can't take them for a request.
    var typed = false
    var assisted = false
    var smooth = true
    /// Wide, see-through highlighter ink.
    var marker = false
    // One screen point at the zoom where this mark was made, in paper units.
    var scale: CGFloat = 1
    var fontSize: CGFloat = 22
    // Lines of text that continue the line before, wrapped at the edge.
    var soft: [Int] = []
    var bounds: CGRect {
        if tool == .text {
            return CGRect(origin: samples[0].point, size: labelSize(text, fontSize))
        }
        var minX = CGFloat.infinity, minY = minX, maxX = -minX, maxY = -minX
        for p in samples {
            minX = min(minX, p.point.x); maxX = max(maxX, p.point.x)
            minY = min(minY, p.point.y); maxY = max(maxY, p.point.y)
        }
        return CGRect(x: minX, y: minY, width: maxX-minX, height: maxY-minY)
    }

    func message(surface: String, size: CGSize, view: Viewport, ms: Int) -> Message {
        let b = bounds
        var msg: Message = ["action": tool == .laser ? "point" : "draw",
                            "tool": tool.rawValue, "surface": surface, "color": color,
                            "width": width, "view": view.value, "ms": ms,
                            "size": [size.width, size.height],
                            "extent": [b.minX, b.minY, b.maxX, b.maxY]]
        if samples.count < 16 {
            msg["points"] = samples.map(\.row)
        } else {
            // Local pipe only. Avoid bridging thousands of NSNumbers per
            // stroke. The archive and live reader still see normal JSON.
            var raw = [UInt64]()
            raw.reserveCapacity(samples.count * 3)
            for s in samples {
                raw.append(Double(s.point.x).bitPattern.littleEndian)
                raw.append(Double(s.point.y).bitPattern.littleEndian)
                raw.append(UInt64(s.ms).littleEndian)
            }
            msg["samples_le"] = raw.withUnsafeBytes { Data($0).base64EncodedString() }
        }
        if tool == .pen { msg["smooth"] = smooth }
        if marker { msg["marker"] = true }
        if variable { msg["nib"] = Data(samples.map(\.nib)).base64EncodedString() }
        if scale != 1 { msg["scale"] = scale }
        if assisted { msg["assisted"] = true }
        if tool == .text { msg["text"] = text; msg["font_px"] = fontSize; if typed { msg["typed"] = true } }
        if !soft.isEmpty { msg["soft"] = soft }
        return msg
    }

    static func restored(_ row: Message) -> Stroke? {
        guard let raw = row["tool"] as? String, let tool = Tool(rawValue: raw),
              let points = row["points"] as? [[Double]], !points.isEmpty,
              points.allSatisfy({ $0.count == 3 }) else { return nil }
        let ends = tool == .box || tool == .arrow ? [points[0],points.last!] : points
        var samples = ends.map { Sample(CGPoint(x: $0[0], y: $0[1]), Int($0[2])) }
        if tool == .pen, let encoded = row["nib"] as? String,
           encoded.utf8.count == (samples.count + 2) / 3 * 4,
           let bytes = Data(base64Encoded: encoded), bytes.count == samples.count,
           bytes.allSatisfy({ (64...160).contains($0) }) {
            for i in samples.indices { samples[i].nib = bytes[i] }
        }
        func positive(_ key: String, _ fallback: CGFloat) -> CGFloat {
            (row[key] as? CGFloat).flatMap { $0.isFinite && $0 > 0 ? $0 : nil } ?? fallback
        }
        var stroke = Stroke(tool: tool, samples: samples, color: row["color"] as? String ?? palette[0],
                      width: row["width"] as? CGFloat ?? 3, text: row["text"] as? String ?? "",
                      smooth: row["smooth"] as? Bool ?? true, scale: positive("scale",1),
                      fontSize: positive("font_px",22), soft: row["soft"] as? [Int] ?? [])
        stroke.marker = tool == .pen && row["marker"] as? Bool == true
        return stroke
    }

    // Mirror the shared rectangle helper. Test closure, all corners, edge
    // distances, winding and perimeter so a handwritten O stays freehand.
    mutating func assist(zoom: CGFloat) {
        guard tool == .pen, !marker, samples.count >= 5 else { return }
        let b = bounds, w = b.width, h = b.height
        let first = samples[0], last = samples.last!
        guard min(w, h) * zoom >= 26,
              hypot(first.point.x-last.point.x, first.point.y-last.point.y) <= max(7/zoom, 0.21*min(w,h)) else { return }
        var prev = last.point, area: CGFloat = 0, length: CGFloat = 0, corners = 0
        let count = min(samples.count, 96)
        for i in 0..<count {
            let p = samples[Int((Double(i * (samples.count-1))/Double(count-1)).rounded())].point
            let dx = min(p.x-b.minX, b.maxX-p.x)/w, dy = min(p.y-b.minY, b.maxY-p.y)/h
            let midX = (p.x+prev.x)/2, midY = (p.y+prev.y)/2
            if min(dx, dy) > 0.14 || min(min(midX-b.minX, b.maxX-midX)/w, min(midY-b.minY, b.maxY-midY)/h) > 0.16 { return }
            if dx <= 0.14 && dy <= 0.14 {
                corners |= 1 << ((p.x > b.midX ? 1 : 0) + (p.y > b.midY ? 2 : 0))
            }
            area += (prev.x-b.minX)*(p.y-b.minY) - (prev.y-b.minY)*(p.x-b.minX)
            length += hypot(p.x-prev.x, p.y-prev.y)
            prev = p
        }
        guard corners == 15, (0.83...1.08).contains(abs(area)/(2*w*h)),
              (0.88...1.35).contains(length/(2*(w+h))) else { return }
        tool = .box; assisted = true
        samples = [Sample(b.origin, first.ms), Sample(CGPoint(x: b.maxX, y: b.maxY), last.ms)]
    }
}
