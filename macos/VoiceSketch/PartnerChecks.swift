import AppKit

// A local, offscreen rehearsal for testing the real paired agent contract.
// Requires the isolated --render-test environment. No agent is started by
// the app. A separate client must actually submit both proposals.
extension SketchApp {
    func exercisePartner(output: URL) async {
        precondition(isTesting && canvasLink != nil && !sharing && !speaking && !recording)
        func wait(_ predicate: () -> Bool) async {
            for _ in 0..<4800 {
                if predicate() { return }
                try? await Task.sleep(nanoseconds:50_000_000)
            }
            report("No partner response within four minutes.")
        }
        func ready(_ name:String) {
            try! Data().write(to:output.appendingPathComponent(name), options:.atomic)
        }
        func write(_ text:String, _ x:CGFloat, _ y:CGFloat) {
            let stroke = Stroke(tool:.text,samples:[Sample(CGPoint(x:x,y:y),time)],color:palette[0],width:3,text:text)
            immediately { paper.add(stroke) }
            paper.save(stroke)
        }
        func stroke(_ samples:[CGPoint]) {
            active.begin(samples[0]); samples.dropFirst().forEach { active.move($0) }; active.end()
        }
        func ring(_ x:CGFloat, _ y:CGFloat, _ rx:CGFloat, _ ry:CGFloat) {
            var points = [CGPoint]()
            for i in 0...84 {
                let a = CGFloat(i) * .pi / 40 - 1.05
                let px = x + rx*cos(a) + 2*sin(3*a)
                let py = y + ry*sin(a) + 1.5*cos(4*a) - 3*cos(a)
                points.append(CGPoint(x:px,y:py))
            }
            stroke(points)
        }
        func arrow(_ x:CGFloat) {
            stroke([CGPoint(x:x,y:254),CGPoint(x:x+26,y:249),CGPoint(x:x+73,y:252)])
            stroke([CGPoint(x:x+62,y:242),CGPoint(x:x+74,y:252),CGPoint(x:x+62,y:261)])
        }
        func frame(_ name:String) {
            hint.stringValue = ""
            image(output.appendingPathComponent(name+".png"))
        }
        func exportPreview(_ name:String) {
            let packet:Message = ["viewport":active.paperRect,"marks":canvasLink!.proposal!.records,
                                  "ink":active.inventory.map { $0.stroke.samples.map { [$0.point.x,$0.point.y] } }]
            try! JSONSerialization.data(withJSONObject:packet).write(to:output.appendingPathComponent(name+".json"))
        }
        choose(.pen)
        frame("empty")
        ready("watch")
        await wait { FileManager.default.fileExists(atPath:output.appendingPathComponent("start").path) }
        write("Listening room",81,239); ring(157,253,100,51); arrow(267)
        write("RSVP",381,239); ring(411,253,59,49); arrow(481)
        write("Full?",593,239); ring(619,253,56,49)
        await withCheckedContinuation { done in ledger!.submit(["action":"ping"]) { _ in done.resume() } }
        let began = time
        frame("design")
        let original = paper.inventory.count
        ready("drawn")
        await wait { self.canvasLink?.proposal != nil }
        let elapsed = time-began
        precondition(paper.inventory.count == original && canvasLink!.proposal!.strokes.contains { $0.tool == .pen })
        exportPreview("paper-reply")
        frame("proposal")
        reviewSuggestion(keep:true)
        precondition(paper.inventory.count > original)
        frame("kept")
        try! String(elapsed).write(to:output.appendingPathComponent("paper-ms"),atomically:true,encoding:.utf8)
        // A kept answer must not trigger a new turn.
        try? await Task.sleep(nanoseconds:1_200_000_000)
        precondition(canvasLink?.proposal == nil)
        showScreen()
        let size = overlay.bounds.size
        ring(size.width*0.238,size.height*0.704,size.width*0.118,size.height*0.063)
        await withCheckedContinuation { done in ledger!.submit(["action":"ping"]) { _ in done.resume() } }
        image(output.appendingPathComponent("dock.png"),view:controlsWindow!.contentView!)
        ready("circle")
        await wait { self.canvasLink?.proposal != nil }
        precondition(active === overlay && overlay.inventory.count == 1)
        exportPreview("screen-reply")
        reviewSuggestion(keep:true)
        precondition(overlay.inventory.count > 1 && !recording && !speaking && !sharing)
        closeOverlay()
        ledger!.submit(["action":"finish"]) { _ in
            print("Partner passed on both surfaces. First response after \(elapsed) ms. No microphone or screen recording.")
            exit(0)
        }
    }
}
