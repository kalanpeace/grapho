import AppKit

// Films the real app for the landing page. build.sh compiles this into a
// separate copy. It is never part of an installed or released Grapho.
//
// The app stays offscreen on an isolated board. Commands arrive as JSON lines
// on stdin and drive the same entry points as a pointer, a key or the
// microphone. Agents connect from outside through the usual tools. A pointer
// is drawn on top, since a window image has none.
extension SketchApp {
    func film(to path: String) {
        let camera = Camera(self, path)
        Camera.shared = camera
        Thread.detachNewThread {
            while let line = readLine() {
                guard let body = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? Message else { continue }
                let gate = DispatchSemaphore(value: 0)
                Task { @MainActor in
                    await camera.run(body)
                    print(body["id"] as? String ?? "ok"); fflush(stdout)
                    gate.signal()
                }
                gate.wait()
            }
            Task { @MainActor in camera.finish() }
        }
    }
}

@MainActor
final class Camera {
    static var shared: Camera?
    let app: SketchApp
    let encoder = Process(), pipe = Pipe()
    let size = CGSize(width: 1600, height: 1040)
    let began = CACurrentMediaTime()
    var frames = 0
    var clock: Timer?
    var pointer: CGPoint?
    var pressed = false
    var backdrop: CGImage?
    let context: CGContext

    init(_ app: SketchApp, _ path: String) {
        self.app = app
        // The same shape as the display, so every film matches.
        app.window.setContentSize(CGSize(width: 1000, height: 650))
        context = CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: Int(size.width)*4,
                            space: CGColorSpace(name: CGColorSpace.sRGB)!,
                            bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
        context.interpolationQuality = .high
        encoder.executableURL = URL(fileURLWithPath: ProcessInfo.processInfo.environment["FILM_FFMPEG"]!)
        encoder.arguments = ["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "bgra", "-s", "\(Int(size.width))x\(Int(size.height))",
                             "-r", "30", "-i", "-", "-c:v", "libx264", "-preset", "veryfast", "-crf", "12", "-pix_fmt", "yuv420p", path]
        encoder.standardInput = pipe
        try! encoder.run()
        clock = Timer(timeInterval: 1/30, repeats: true) { [weak self] _ in MainActor.assumeIsolated { self?.shoot() } }
        RunLoop.main.add(clock!, forMode: .common)
    }

    func finish() {
        clock?.invalidate()
        try? pipe.fileHandleForWriting.close()
        encoder.waitUntilExit()
        app.ledger?.submit(["action": "finish"]) { _ in exit(0) }
    }

    private func bitmap(_ view: NSView) -> CGImage? {
        view.layoutSubtreeIfNeeded(); view.displayIfNeeded()
        guard let map = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return nil }
        view.cacheDisplay(in: view.bounds, to: map)
        return map.cgImage
    }

    /// An offscreen window does not play animations. Set each one to where it is now.
    private func pose() {
        for (layer, _) in app.active.inventory {
            guard let mask = layer.mask as? CAShapeLayer, let trace = mask.animation(forKey: "pen") else { continue }
            let t = (layer.convertTime(CACurrentMediaTime(), from: nil)-trace.beginTime)/trace.duration
            let u = CGFloat(max(0, min(1, t)))
            immediately { mask.strokeEnd = u*u*(3-2*u) }
        }
    }

    private func shoot() {
        pose()
        CATransaction.flush()
        let whole = CGRect(origin: .zero, size: size)
        var scale: CGFloat = 1
        if let glass = app.overlayWindow {
            scale = size.width/glass.frame.width
            context.setFillColor(CGColor(gray: 1, alpha: 1)); context.fill(whole)
            if let backdrop {
                let h = CGFloat(backdrop.height)*size.width/CGFloat(backdrop.width)
                context.draw(backdrop, in: CGRect(x: 0, y: size.height-h, width: size.width, height: h))
            }
            func place(_ image: CGImage?, _ frame: CGRect) {
                guard let image else { return }
                let top = (glass.frame.height-frame.maxY)*scale
                context.draw(image, in: CGRect(x: frame.minX*scale, y: size.height-top-frame.height*scale,
                                               width: frame.width*scale, height: frame.height*scale))
            }
            let origin = glass.frame.origin
            place(bitmap(app.overlay), CGRect(origin: .zero, size: glass.frame.size))
            for panel in [app.controlsWindow, app.screenReviewPanel].compactMap({ $0 }) where panel !== app.screenReviewPanel || app.screenReview?.isHidden == false {
                place(bitmap(panel.contentView!), panel.frame.offsetBy(dx: -origin.x, dy: -origin.y))
            }
        } else if let view = app.window.contentView?.superview, let image = bitmap(view) {
            scale = size.width/view.bounds.width
            context.draw(image, in: whole)
        }
        drawPointer(scale)
        // Hold the last picture when a frame is late, so film time is real time.
        let due = Int((CACurrentMediaTime()-began)*30)+1
        let data = Data(bytes: context.data!, count: context.bytesPerRow*context.height)
        while frames < due { try? pipe.fileHandleForWriting.write(contentsOf: data); frames += 1 }
    }

    private func drawPointer(_ scale: CGFloat) {
        guard let pointer else { return }
        context.saveGState()
        let origin = app.active.convert(pointer, to: nil)
        let y = app.overlayWindow == nil ? size.height-(app.window.contentView!.bounds.height-origin.y)*scale : size.height-pointer.y*scale
        context.translateBy(x: (app.overlayWindow == nil ? origin.x : pointer.x)*scale, y: y)
        let s = scale*(pressed ? 1.25 : 1.4)
        context.scaleBy(x: s, y: -s)
        let arrow = CGMutablePath()
        arrow.addLines(between: [CGPoint(x: 0, y: 0), CGPoint(x: 0, y: 15), CGPoint(x: 3.7, y: 11.6), CGPoint(x: 6.2, y: 17.2),
                                 CGPoint(x: 8.7, y: 16.1), CGPoint(x: 6.2, y: 10.7), CGPoint(x: 11, y: 10.7)])
        arrow.closeSubpath()
        context.setShadow(offset: CGSize(width: 0, height: -2), blur: 5, color: CGColor(gray: 0, alpha: 0.3))
        context.addPath(arrow); context.setFillColor(CGColor(gray: 0.08, alpha: 1)); context.fillPath()
        context.setShadow(offset: .zero, blur: 0)
        context.addPath(arrow); context.setStrokeColor(CGColor(gray: 1, alpha: 1)); context.setLineWidth(1.2); context.setLineJoin(.round); context.strokePath()
        context.restoreGState()
    }

    private func pause(_ seconds: Double) async { try? await Task.sleep(nanoseconds: UInt64(max(0, seconds)*1e9)) }

    private func glide(to end: CGPoint, _ seconds: Double) async {
        guard let start = pointer else { pointer = end; return }
        let t0 = CACurrentMediaTime()
        while true {
            let t = min(1, (CACurrentMediaTime()-t0)/max(0.01, seconds)), u = CGFloat(t*t*(3-2*t))
            pointer = CGPoint(x: start.x+(end.x-start.x)*u, y: start.y+(end.y-start.y)*u)
            if t >= 1 { return }
            await pause(1/120)
        }
    }

    private func points(_ value: Any?) -> [CGPoint] {
        (value as? [[Double]] ?? []).map { CGPoint(x: $0[0], y: $0[1]) }
    }

    func run(_ body: Message) async {
        let canvas = app.active, seconds = (body["s"] as? Double) ?? 0.5
        switch body["do"] as? String {
        case "wait": await pause(seconds)
        case "tool": app.choose(Tool(rawValue: body["tool"] as! String)!)
        case "color": app.chooseColor(body["index"] as! Int)
        case "hide": pointer = nil
        case "point": await glide(to: points(body["at"])[0], seconds)
        case "stroke":
            // A person's stroke, with the speed of a hand: slow, fast, slow.
            let line = points(body["points"])
            await glide(to: line[0], body["reach"] as? Double ?? 0.28)
            var lengths: [CGFloat] = [0]
            for (a, b) in zip(line, line.dropFirst()) { lengths.append(lengths.last!+hypot(b.x-a.x, b.y-a.y)) }
            pressed = true
            canvas.begin(line[0])
            let t0 = CACurrentMediaTime()
            var next = 1
            while next < line.count {
                await pause(1/120)
                let t = min(1, (CACurrentMediaTime()-t0)/seconds), u = CGFloat(0.35*t+0.65*t*t*(3-2*t))
                while next < line.count, lengths[next] <= lengths.last!*u+0.01 {
                    canvas.move(line[next]); pointer = line[next]; next += 1
                }
            }
            canvas.end()
            pressed = false
        case "type":
            app.choose(.text)
            await glide(to: points(body["at"])[0], body["reach"] as? Double ?? 0.3)
            canvas.begin(points(body["at"])[0])
            let each = body["each"] as? Double ?? 0.045, typing = CACurrentMediaTime()
            for (i, letter) in (body["text"] as! String).enumerated() {
                canvas.labelEditor!.textView.insertText(String(letter), replacementRange: NSRange(location: NSNotFound, length: 0))
                let early = typing+Double(i+1)*each-CACurrentMediaTime()
                if early > 0 { await pause(early) }
            }
            canvas.commitText()
            app.choose(.pen)
        case "dictating":
            app.speaking = body["on"] as! Bool
            app.sharing = body["share"] as? Bool ?? false
            app.refresh()
        case "cue":
            // A phrase the on-device recognizer returned, moved to board time.
            var cue = body["cue"] as! Message
            let shift = app.time-(cue["to_ms"] as! Int)
            cue["from_ms"] = (cue["from_ms"] as! Int)+shift; cue["to_ms"] = (cue["to_ms"] as! Int)+shift
            cue["words"] = (cue["words"] as! [Message]).map { word in
                var word = word
                word["from_ms"] = (word["from_ms"] as! Int)+shift; word["to_ms"] = (word["to_ms"] as! Int)+shift
                return word
            }
            app.mic.onText(cue["text"] as! String)
            app.mic.onCue(cue)
        case "copy":
            // The Copy button, with a private clipboard so the person's own is left alone.
            pressed = true; await pause(0.12); pressed = false
            let board = NSPasteboard(name: .init("grapho-film")), before = board.changeCount
            app.copyOpenBoard(to: board)
            while board.changeCount == before || board.string(forType: .string) == nil { await pause(0.01) }
            try! board.string(forType: .string)!.write(toFile: body["file"] as! String, atomically: true, encoding: .utf8)
        case "proposal": while app.canvasLink?.proposal == nil { await pause(0.05) }
        case "keep":
            let button = app.reviewTray.arrangedSubviews.compactMap { $0 as? Control }.last!
            await glide(to: canvas.convert(CGPoint(x: button.bounds.midX, y: button.bounds.midY), from: button), seconds)
            await pause(0.35)
            app.reviewSuggestion(keep: true)
        case "marks":
            let n = body["n"] as! Int
            while app.active.inventory.count < n { await pause(0.05) }
        case "panel":
            // A picture of one of the app's own panels, for the guide.
            let view: NSView = switch body["name"] as! String {
            case "window": app.window.contentView!
            case "ink": InkPanel(app).view
            case "shortcuts": app.shortcutsView {}
            default: app.drawingDock
            }
            let holder = NSWindow(contentRect: CGRect(x: -9000, y: -9000, width: 900, height: 700), styleMask: [.borderless], backing: .buffered, defer: false)
            holder.appearance = NSAppearance(named: .aqua)
            let home = view.superview
            if home == nil {
                view.wantsLayer = true; view.layer?.backgroundColor = NSColor.white.cgColor
                if view.fittingSize.width > 0, body["name"] as! String == "shortcuts" { view.setFrameSize(view.fittingSize) }
                holder.contentView!.addSubview(view)
            }
            let map = NSBitmapImageRep(cgImage: bitmap(view)!)
            try! map.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: body["file"] as! String))
        case "screen": app.showScreen()
        case "backdrop":
            backdrop = NSImage(contentsOfFile: body["file"] as! String)?.cgImage(forProposedRect: nil, context: nil, hints: nil)
        case "log":
            print("log", String(format: "%.2f", CACurrentMediaTime()-began), body["name"] as? String ?? "", app.active.bounds.size, app.active.inventory.count)
        default: fatalError("Unknown film command \(body)")
        }
    }
}
