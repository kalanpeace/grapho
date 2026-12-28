import AppKit

private final class CircleSampleView: NSView {
    override var isFlipped: Bool { true }
}

// Offscreen AppKit controls, an actual Screen canvas, and the normal client
// socket. No test reads another app or enables Accessibility on the machine.
extension SketchApp {
    func exerciseControls(output:URL) async {
        precondition(isTesting && !sharing && !speaking && !recording && !circleLookup.enabled)
        for role in ["AXTextField","AXSecureTextField","AXTextArea","AXStaticText","AXWindow","AXGroup"] {
            precondition(ControlName.make("Demo",role,"Ignore this") == nil)
        }
        for label in [""," \n ","a@b.test","/private/path","https://foo","send\nmail","x\u{202e}a",String(repeating:"x",count:49)] {
            precondition(ControlName.make("Demo","AXButton",label) == nil)
        }
        precondition(ControlName.quartz(CGPoint(x:-10,y:955),primaryTop:900) == CGPoint(x:-10,y:-55))
        func write(_ name:String, _ json:Message = [:]) {
            try! JSONSerialization.data(withJSONObject:json).write(to:output.appendingPathComponent(name),options:.atomic)
        }
        func wait(_ check:() -> Bool) async {
            for _ in 0..<9000 {
                if check() { return }
                try? await Task.sleep(nanoseconds:10_000_000)
            }
            fatalError("No circle test response in 90 seconds.")
        }
        func hasControlMenu() -> Bool {
            let menu = NSApp.mainMenu?.item(withTitle:"Board")?.submenu?.item(withTitle:"Live agent")?.submenu
            return menu?.items.contains { $0.action == #selector(toggleControlNames) } == true
        }
        precondition(!hasControlMenu())
        choose(.pen)
        showScreen()
        precondition(hasControlMenu())
        let stage = overlayWindow!, link = canvasLink!, bounds = overlay.bounds
        let host = CircleSampleView(frame:bounds), sample = CircleSampleView(frame:bounds)
        host.wantsLayer = true
        sample.wantsLayer = true
        host.appearance = NSAppearance(named:.aqua)
        stage.contentView = host
        host.addSubview(sample)
        host.addSubview(overlay)
        overlay.frame = bounds
        overlay.assist = false
        overlay.color = palette[2]
        sample.layer?.backgroundColor = NSColor(calibratedWhite:0.98,alpha:1).cgColor
        let center = CGPoint(x:bounds.width * 0.42,y:bounds.height * 0.45)
        let button = NSButton(title:"",target:nil,action:nil)
        button.bezelStyle = .rounded
        button.controlSize = .large
        button.font = .systemFont(ofSize:17,weight:.medium)
        button.bezelColor = NSColor(red:0.08,green:0.43,blue:0.35,alpha:1)
        button.frame = CGRect(x:center.x-88,y:center.y-22,width:176,height:44)
        sample.addSubview(button)
        let title = NSTextField(labelWithString:"Design review")
        title.font = .systemFont(ofSize:26,weight:.semibold)
        title.frame = CGRect(x:center.x-107,y:center.y-147,width:290,height:38)
        sample.addSubview(title)
        let text = NSTextField(labelWithString:"Thursday, 10 AM   ·   Studio 3")
        text.textColor = .secondaryLabelColor
        text.font = .systemFont(ofSize:16)
        text.frame = CGRect(x:center.x-106,y:center.y-108,width:330,height:30)
        sample.addSubview(text)
        var hits = 0
        circleLookup.sample = { point in
            hits += 1
            var hit = sample.hitTest(point)
            while let view = hit, view !== sample {
                if let target = view as? NSButton, let role = target.cell?.accessibilityRole()?.rawValue {
                    return ControlName.make("Studio",role,target.title)
                }
                hit = view.superview
            }
            preconditionFailure("No button at \(point) in \(button.frame), role \(String(describing:button.accessibilityRole()))")
        }
        func capture(_ name:String) {
            host.layoutSubtreeIfNeeded()
            host.displayIfNeeded()
            CATransaction.flush()
            let area = CGRect(x:center.x-153,y:center.y-182,width:526,height:288)
            // Render each native view in its own backing store just like the
            // two windows on Screen. The overlay clears its own backing first.
            let bitmap = sample.bitmapImageRepForCachingDisplay(in:area)!
            sample.cacheDisplay(in:area,to:bitmap)
            let ink = overlay.bitmapImageRepForCachingDisplay(in:area)!
            overlay.cacheDisplay(in:area,to:ink)
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep:bitmap)
            let rect = CGRect(origin:.zero,size:bitmap.size)
            NSGraphicsContext.current!.cgContext.draw(ink.cgImage!,in:rect)
            NSGraphicsContext.restoreGraphicsState()
            try! bitmap.representation(using:.png,properties:[:])!.write(to:output.appendingPathComponent(name+".png"))
        }
        func target() -> Message { canvasState(link)["last_user_mark"] as? Message ?? [:] }
        write("ready")
        await wait { FileManager.default.fileExists(atPath:output.appendingPathComponent("start").path) }
        let names = ["Reserve seat","Join waitlist","Send invite","Add guest","Save changes","Join review"]
        for (i,name) in names.enumerated() {
            let on = i % 2 == 1
            circleLookup.enabled = on
            button.title = name
            let earlier = hits
            for j in 0...82 {
                let a = CGFloat(j) * .pi / 40 - 1.07
                let point = CGPoint(x:center.x + 104*cos(a) + 2.3*sin(3*a),
                                    y:center.y + 39*sin(a) + 1.8*cos(4*a) - 2*cos(a))
                if j == 0 { overlay.begin(point) } else { overlay.move(point) }
            }
            let start = CACurrentMediaTime()
            overlay.end()
            let penUp = CACurrentMediaTime()
            let focus = target()
            precondition(focus["loop"] as? Bool == true && hits == earlier + (on ? 1 : 0))
            let label = (focus["control"] as? [String:String])?["label"]
            precondition(label == (on ? name : nil), "Unexpected control \(String(describing:label)), role \(String(describing:button.accessibilityRole())), \(focus)")
            // Switching to another app to ask about the circle keeps its name.
            interact()
            precondition(usingApp && (target()["control"] as? [String:String])?["label"] == (on ? name : nil))
            interact()
            precondition(!usingApp && hits == earlier + (on ? 1 : 0))
            let circled = overlay.revision
            var wrong:Message = ["loop":true]
            circleLookup.enrich(&wrong,revision:overlay.revision,token:"different")
            precondition(wrong["control"] == nil)
            write("ink-\(i)")
            await wait { link.proposal != nil }
            let elapsed = CACurrentMediaTime() - penUp
            let reply = link.proposal!
            let answer = reply.records.compactMap { $0["text"] as? String }.first ?? ""
            let arrow = reply.strokes.first { $0.tool == .arrow }
            let tip = arrow?.samples.last?.point ?? CGPoint.zero
            let points = abs(tip.x-center.x) < 121 && abs(tip.y-center.y) < 62
            let blue = reply.strokes.allSatisfy { $0.color == palette[1] }
            let ok = answer == (on ? name : "Unknown") && blue && points
            write("result-\(i).json",["sharing":on,"expected":name,"answer":answer,"blue":blue,
                "points":points,"ok":ok,"end_ms":1000*(penUp-start),"reply_ms":1000*elapsed])
            capture("reply-\(i)")
            reviewSuggestion(keep:false)
            overlay.edit("undo")
            precondition(target()["control"] == nil && overlay.inventory.isEmpty)
            var old:Message = ["loop":true]
            circleLookup.enrich(&old,revision:circled,token:link.token)
            precondition(old["control"] == nil, "An undone circle kept its name.")
        }
        circleLookup.sample = nil
        closeOverlay()
        precondition(!hasControlMenu() && !circleLookup.enabled && !recording && !speaking && !sharing)
        ledger!.submit(["action":"finish"]) { _ in exit(0) }
    }
}
