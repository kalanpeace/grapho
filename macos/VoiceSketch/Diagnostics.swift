import AppKit
import Darwin
import QuartzCore

// A persistent, newline-framed connection to the isolated board. Each call
// waits for the Swift reply off the main thread, as a streaming agent does.
@MainActor
private final class DraftClient {
    let file: FileHandle

    init(_ runtime: String) {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        var address = try! CanvasLink.address((runtime as NSString).appendingPathComponent("canvas.sock"))
        let result = withUnsafePointer(to:&address) { p in
            p.withMemoryRebound(to:sockaddr.self, capacity:1) {
                Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        precondition(result == 0)
        file = FileHandle(fileDescriptor:fd, closeOnDealloc:true)
    }

    @discardableResult
    func send(_ body:Message, _ expected:String? = nil) async -> Message {
        let line = try! JSONSerialization.data(withJSONObject:body) + Data([10])
        let data = await Task.detached { [file] in
            try! file.write(contentsOf:line)
            var bytes = Data()
            repeat {
                var fd = pollfd(fd:file.fileDescriptor, events:Int16(POLLIN), revents:0)
                precondition(poll(&fd,1,5000) > 0)
                let chunk = file.availableData
                precondition(!chunk.isEmpty)
                bytes.append(chunk)
            } while bytes.last != 10
            return bytes
        }.value
        let reply = try! JSONSerialization.jsonObject(with:data) as! Message
        let status = reply["error"] != nil ? "error" : reply["status"] as? String
        precondition(status == expected, "\(reply)")
        return reply
    }
}

// Test-only, isolated by main.swift. These paths never touch the general clipboard,
// activate a window, request a device, or capture content outside this app.
extension SketchApp {
    func runDiagnostics() {
        window.setContentSize(CGSize(width: 1000,height: 690))
        window.contentView!.layoutSubtreeIfNeeded()
        #if FILM
        // Only in the copy that site/film/build.sh makes.
        if let path = argument("--film") { return film(to: path) }
        #endif
        if let path = demo {
            let output = URL(fileURLWithPath: path)
            if CommandLine.arguments.contains("--test-controls") {
                Task { await exerciseControls(output: output) }
            } else if CommandLine.arguments.contains("--test-partner") {
                Task { await exercisePartner(output: output) }
            } else if CommandLine.arguments.contains("--test-history") {
                Task { await exerciseHistory(output: output) }
            } else if CommandLine.arguments.contains("--test-suggestions") {
                Task { await exerciseReview(output: output) }
            } else {
                exerciseBoard(output: output)
            }
        } else if let path = argument("--bench") {
            exerciseLatency(output: URL(fileURLWithPath: path))
        }
    }

    // Use our packaged MCP client/server path against an isolated test board.
    // No external agent, microphone, screen, active user board or clipboard.
    private func exerciseReview(output: URL) async {
        let cli = Bundle.main.resourceURL!.appendingPathComponent("voice-sketch-mac")
        func runTool(_ arguments:[String], _ payload:Data = Data()) async -> Data {
            await Task.detached {
                let process = Process(), stdin = Pipe(), stdout = Pipe()
                process.executableURL = cli
                process.arguments = arguments
                process.standardInput = stdin
                process.standardOutput = stdout
                try! process.run()
                try! stdin.fileHandleForWriting.write(contentsOf:payload)
                try! stdin.fileHandleForWriting.close()
                let reply = stdout.fileHandleForReading.readDataToEndOfFile()
                process.waitUntilExit()
                precondition(process.terminationStatus == 0)
                return reply
            }.value
        }
        func request(_ args: Message, tool: String = "add_sketch", error: Bool = false) async -> String {
            let rpc: Message = ["jsonrpc":"2.0","id":7,"method":"tools/call",
                                "params":["name":tool,"arguments":args]]
            var line = try! JSONSerialization.data(withJSONObject:rpc)
            line.append(10)
            let bytes = await runTool(["mcp"],line)
            let response = try! JSONSerialization.jsonObject(with:bytes) as! Message
            let body = response["result"] as! Message
            let text = (body["content"] as! [Message])[0]["text"] as! String
            precondition((body["isError"] as? Bool ?? false) == error, text)
            return text
        }

        func point(_ id:String, _ surface:String = "screen", error:Bool = false) async -> String {
            await request(["request_id":id,"surface":surface],tool:"point_sketch",error:error)
        }
        precondition(canvasLink != nil && !sharing && !speaking && !recording && watcher == nil)
        toggleCollaboration()
        _ = await point("disabled",error:true)
        let off = await request([:],error:true)
        precondition(off.contains("Co-draw") && !paper.hasInk)
        toggleCollaboration()
        _ = await point("empty","sketch",error:true)
        let info = await request([:])
        let state = try! JSONSerialization.jsonObject(with:Data(info.utf8)) as! Message
        let board = state["board"] as! String
        let start = state["revision"] as! Int
        precondition(start == paper.revision && state["pending"] as? Bool == false)
        func idea(_ id: String, _ revision: Int, _ text: String) -> Message {
            ["board":board, "revision":revision, "request_id":id,
             "marks":[["kind":"box","x":390,"y":212,"x2":610,"y2":292,"text":text],
                      ["kind":"arrow","x":278,"y":252,"x2":376,"y2":252],
                      ["kind":"arrow","x":624,"y":252,"x2":722,"y2":252]]]
        }

        let first = idea("first", start, "Do not save")
        let response = await request(first)
        precondition(response.contains("pending_review") && !paper.hasInk && !reviewTray.isHidden)
        window.setContentSize(CGSize(width:820, height:500))
        adaptToolbar()
        image(output.appendingPathComponent("compact-review.png"))
        window.setContentSize(CGSize(width:1000, height:690))
        adaptToolbar()
        _ = await request(idea("other",paper.revision,"Overlapping"),error:true)
        reviewSuggestion(keep:false)
        precondition(!paper.hasInk && !paper.canRedo && reviewTray.isHidden && canvasLink?.proposal == nil)
        _ = await request(first,error:true)
        _ = await request(idea("stale", start, "Old"),error:true)
        await exerciseFlow(output:output) { args, error in await request(args,error:error) }
        await exerciseDrafts(output:output)
        // Real tool requests. A revision moves every sample, and an invalid
        // replacement cannot destroy the pending preview or change user ink.
        let path:Message = ["kind":"pen","points":[[124,170],[138,154],[177,198],[226,183]]]
        let penID = canvasLink!.token
        func pathBody(_ key:String)->Message {
            ["board":penID,"revision":paper.revision,"request_id":key]
        }
        var ink = pathBody("pen-1")
        ink["marks"] = [path,["kind":"pen","points":[[211,177],[230,183],[216,198]]]]
        _ = await request(ink)
        let batch = canvasLink!.proposal!.id
        precondition(!paper.hasInk && canvasLink!.proposal!.strokes.count == 2)
        newBoard()
        precondition(!finishing && pageIndex == 0)
        var edit = pathBody("pen-invalid")
        edit["revise"] = batch
        edit["move"] = [-800,0]
        _ = await request(edit,error:true)
        precondition(canvasLink!.proposal!.id == batch)
        edit["request_id"] = "pen-moved"
        edit["move"] = [6,10]
        _ = await request(edit)
        precondition(canvasLink!.proposal!.strokes[0].samples[1].point == CGPoint(x:144,y:164))
        reviewSuggestion(keep:true)
        precondition(paper.inventory.count == 2 && paper.inventory.allSatisfy { $0.stroke.tool == .pen })
        paper.edit("undo")
        precondition(!paper.hasInk)
        paper.edit("redo")
        precondition(paper.inventory.count == 2)
        paper.edit("undo")
        print("Paper pen preview, move, stale protection, keep, grouped undo and redo verified.")
        await exerciseDirectInk { args, error in await request(args,tool:"draw_ink",error:error) }
        await exerciseBoardMap(session: { await runTool(["mcp"],$0) }) { args, tool in await request(args,tool:tool) }
        // Existing user ink must survive both a dismissal and a grouped undo.
        for (x, name) in [(76, "Checkout"), (736, "Mail worker")] {
            choose(.box)
            paper.begin(CGPoint(x:x,y:212))
            paper.move(CGPoint(x:x+188,y:292))
            paper.end()
            let label = Stroke(tool:.text, samples:[Sample(CGPoint(x:x+38,y:238),time)],
                               color:palette[0],width:3,text:name)
            immediately { paper.add(label) }
            paper.save(label)
        }
        choose(.pen)
        await withCheckedContinuation { done in
            ledger!.submit(["action":"ping"]) { _ in done.resume() }
        }
        hint.stringValue = ""
        image(output.appendingPathComponent("before-suggestion.png"))
        if CommandLine.arguments.contains("--profile-review") {
            // One fresh packaged MCP process per request. Measure through the
            // response and process exit, never claim on-screen or model latency.
            var pending = [Double](), dismissal = [Double]()
            for index in 0..<60 {
                let payload = idea("bench-\(index)", paper.revision, "Email queue")
                let t = DispatchTime.now().uptimeNanoseconds
                let result = await request(payload)
                let dt = DispatchTime.now().uptimeNanoseconds - t
                precondition(result.contains("pending_review") && !reviewTray.isHidden)
                let d = DispatchTime.now().uptimeNanoseconds
                reviewSuggestion(keep: false)
                let dd = DispatchTime.now().uptimeNanoseconds - d
                precondition(reviewTray.isHidden && canvasLink?.proposal == nil)
                precondition(paper.board.sublayers?.count == 4 && !paper.canRedo)
                pending.append(Double(dt) / 1e6)
                dismissal.append(Double(dd) / 1e6)
            }
            let data = try! JSONSerialization.data(withJSONObject: [
                "fresh_mcp_to_pending_ms":pending, "dismiss_handler_ms":dismissal
            ])
            try! data.write(to: output.appendingPathComponent("review-timing.json"))
        }
        _ = await request(idea("second", paper.revision, "Email queue"))
        let before = await request(["limit":12],tool:"check_sketch")
        precondition(before.contains("Checkout") && !before.contains("Email queue"),before)
        precondition(paper.hasInk && !reviewTray.isHidden)
        image(output.appendingPathComponent("proposal.png"))
        reviewSuggestion(keep:true)
        precondition(paper.hasInk && reviewTray.isHidden)
        image(output.appendingPathComponent("kept.png"))
        let decision = await request([:])
        precondition(decision.contains("kept"))
        await withCheckedContinuation { done in
            ledger!.submit(["action":"ping"]) { _ in done.resume() }
        }
        let after = await request(["limit":12],tool:"check_sketch")
        precondition(after.contains("Email queue") && after.contains("Checkout"),after)
        paper.edit("undo")
        precondition(paper.hasInk && paper.canRedo && paper.board.sublayers?.count == 4)
        paper.edit("redo")
        precondition(paper.hasInk && !paper.canRedo && paper.board.sublayers?.count == 8)
        _ = await request(idea("last",paper.revision,"Unreviewed"))
        // Real IPC into the hidden overlay. Never activate a window or open a device.
        showScreen()
        let canvas = overlay, link = canvasLink!, stage = overlayWindow!, panel = controlsWindow!
        precondition(link.token != board && link.proposal == nil && !stage.isVisible)
        let current = link.token
        verifyScreenInk()
        func json(_ text:String) -> Message {
            try! JSONSerialization.jsonObject(with:Data(text.utf8)) as! Message
        }
        func circle(_ x:CGFloat) {
            choose(.pen)
            for i in 0...72 {
                let t = CGFloat(i) * .pi / 36
                let p = CGPoint(x:x+60*cos(t), y:174+34*sin(t))
                if i == 0 { canvas.begin(p) } else { canvas.move(p) }
            }
            canvas.end()
        }
        func draft(_ id:String) -> Message {
            ["board":current,"revision":canvas.revision,"request_id":id,"marks":[
                ["kind":"box","x":160,"y":272,"x2":370,"y2":344,"text":"Retry queue"],
                ["kind":"arrow","x":265,"y":230,"x2":265,"y2":264]]]
        }
        func centers() -> [CGPoint] {
            panel.contentView!.layoutSubtreeIfNeeded()
            return [screenCollaboration!,shareButton!,micButton!,overlayRecord!].map { button in
                let r = panel.convertToScreen(button.convert(button.bounds,to:nil))
                return CGPoint(x:r.midX,y:r.midY)
            }
        }
        await exerciseDrafts(output:output)
        circle(256)
        let original = json(await request([:]))
        precondition(original["surface"] as? String == "screen" && original["avoid"] != nil)
        let dock = original["avoid"] as! [Double]
        var diagram: Message = ["board":current,"revision":canvas.revision,"request_id":"screen-flow",
                                "flow":["steps":["Client","API"],"area":[30,32,540,80]] as Message]
        _ = await request(diagram)
        let screenFlow = link.proposal!
        precondition(screenFlow.strokes.count == 5 && !screenReview!.isHidden)
        // A request to move a pending flow cannot push it under the dock.
        diagram.removeValue(forKey:"flow")
        diagram["request_id"] = "under-controls"
        diagram["revision"] = canvas.revision
        diagram["revise"] = screenFlow.id
        diagram["move"] = [dock[0] + dock[2]/2 - 300, dock[1] + dock[3]/2 - 72]
        _ = await request(diagram,error:true)
        precondition(link.proposal?.id == screenFlow.id)
        reviewSuggestion(keep:false)
        let target = original["last_user_mark"] as! Message
        precondition(target["loop"] as? Bool == true)
        precondition((target["center"] as! [Double]) == [256,174])
        _ = await request(["for_draft":"wrong-board"],error:true)
        await withCheckedContinuation { done in
            ledger!.submit(["action":"ping"]) { _ in done.resume() }
        }
        let feed = json(await request(["limit":24],tool:"check_sketch"))
        let liveCanvas = feed["canvas"] as! Message
        precondition(liveCanvas["board"] as? String == current)
        precondition(liveCanvas["revision"] as? Int == canvas.revision)
        precondition(liveCanvas["surface"] as? String == "screen")
        precondition((liveCanvas["last_user_mark"] as? Message)?["loop"] as? Bool == true)
        let paged = json(await request(["limit":1,"cursor":String((feed["cursor"] as! String).split(separator:":")[0]) + ":0"],tool:"check_sketch"))
        precondition(paged["more"] != nil && paged["canvas"] == nil)
        let quiet = json(await request(["cursor":feed["cursor"] as! String,"wait_ms":5],tool:"check_sketch"))
        precondition(quiet["unchanged"] as? Bool == true && quiet["canvas"] == nil)
        let stale = draft("before-edit")
        circle(440)
        _ = await request(stale, error:true)
        canvas.edit("undo")
        precondition(canvas.latestTarget?["center"] as? [CGFloat] == [256,174])
        canvas.edit("redo")
        precondition(canvas.latestTarget?["center"] as? [CGFloat] == [440,174])
        canvas.edit("undo")
        _ = await request(idea("paper-in-screen",canvas.revision,"Old surface"),error:true)
        // The fast tool must refuse a stale surface and a new open stroke.
        _ = await point("old-surface","sketch",error:true)
        _ = await request(["request_id":"invalid","surface":"screen","marks":[]],tool:"point_sketch",error:true)
        let mark = json(await point("direct"))
        precondition(mark["status"] as? String == "pending_review")
        precondition((mark["center"] as! [Double]) == [256,174])
        precondition(link.proposal?.strokes.count == 1 && link.proposal?.strokes.first?.tool == .arrow)
        precondition(link.proposal?.strokes.first?.color == palette[1] && active.screen)
        _ = await point("while-waiting",error:true)
        reviewSuggestion(keep:false)
        _ = await point("direct",error:true)
        canvas.begin(CGPoint(x:126,y:68))
        _ = await point("busy",error:true)
        canvas.move(CGPoint(x:155,y:74))
        canvas.end()
        _ = await point("open-line",error:true)
        canvas.edit("undo")
        // Ink that is being rubbed out is off the page, but not saved yet.
        choose(.eraser)
        canvas.begin(CGPoint(x:280,y:174))
        precondition(canvas.isBusy && !canvas.isErasing)
        canvas.move(CGPoint(x:330,y:174))
        precondition(canvas.isErasing)
        let rubbing = await point("rubbing",error:true)
        precondition(rubbing.contains("still saving"), rubbing)
        canvas.end()
        precondition(!canvas.isErasing)
        canvas.edit("undo")
        choose(.pen)
        // The same circle can arrive as separate pointer drags. Reject it
        // when interrupted and keep history on the original human layers.
        for i in 0..<14 {
            func sample(_ n:Int)->CGPoint {
                let t = CGFloat(n) * .pi / 7
                return CGPoint(x:408+45*cos(t),y:200+16*sin(t))
            }
            canvas.begin(sample(i)); canvas.move(sample(i+1)); canvas.end()
        }
        // A voice host sees only the active ink. Even a multi-drag loop
        // resolves on Screen without exposing the paper or recording pixels.
        await withCheckedContinuation { done in
            ledger!.submit(["action":"ping"]) { _ in done.resume() }
        }
        let packet = await runTool(["feed","--once"])
        let stream = try! JSONSerialization.jsonObject(with:packet) as! Message
        precondition(stream["board"] as? String == current && stream["surface"] as? String == "screen")
        let joined = stream["last_user_mark"] as! Message
        let joinedCenter = joined["center"] as! [CGFloat]
        precondition(joined["loop"] as? Bool == true && abs(joinedCenter[0]-408)<1 && abs(joinedCenter[1]-200)<1)
        let timeline = stream["timeline"] as! [Message]
        precondition(!timeline.isEmpty && timeline.allSatisfy { $0["surface"] as? String == "screen" })
        precondition(!String(decoding:packet,as:UTF8.self).contains("Checkout"))
        var cue: Message = ["board":current,"revision":canvas.revision,"surface":"screen",
                            "request_id":"voice-loop","role":"user","final":false,
                            "text":"Point to my latest circle in blue."]
        func sendCue(_ value: Message) async -> Message {
            let result = await runTool(["canvas","cue"],try! JSONSerialization.data(withJSONObject:value))
            return try! JSONSerialization.jsonObject(with:result) as! Message
        }
        let interim = await sendCue(cue)
        precondition(interim["status"] as? String == "skipped" && link.proposal == nil)
        cue["final"] = true
        let pointed = await sendCue(cue)
        precondition(pointed["status"] as? String == "pending_review" && active === canvas)
        precondition(link.proposal?.strokes.first?.color == palette[1] && screenReview!.isHidden == false)
        reviewSuggestion(keep:false)
        let grouped = json(await point("joined"))
        let center = grouped["center"] as! [Double]
        precondition(abs(center[0]-408)<1 && abs(center[1]-200)<1)
        reviewSuggestion(keep:false)
        for _ in 0..<14 {canvas.edit("undo")}
        precondition(canvas.board.sublayers?.count==1)
        let oldCenters = centers()
        let received = json(await request(draft("screen1")))
        precondition(received["status"] as? String == "pending_review" && link.proposal != nil)
        precondition(screenReview!.isHidden == false && active === canvas && centers() == oldCenters)
        let pendingRead = json(await request(["limit":1],tool:"check_sketch"))
        let pendingState = pendingRead["canvas"] as! Message
        precondition(pendingState["batch"] as? String == link.proposal?.id)
        precondition(pendingState["pending"] as? Bool == true)
        precondition(pendingState["proposed_marks"] == nil && pendingState["last_decision"] == nil)
        image(output.appendingPathComponent("screen-codraw.png"), view:panel.contentView!)
        let host = screenReviewPanel!.contentView!
        host.layoutSubtreeIfNeeded()
        for case let button as Control in screenReview!.arrangedSubviews {
            let area = button.convert(button.bounds, to:host)
            precondition(host.bounds.contains(area) && !button.isHiddenOrHasHiddenAncestor)
            precondition(host.hitTest(host.convert(CGPoint(x:area.midX,y:area.midY),to:host.superview)) === button)
        }
        let propose = link.proposal!
        let pending = json(await request([:]))
        precondition(pending["batch"] as? String == propose.id && pending["proposed_marks"] != nil)
        let invalid:Message = ["board":current,"revision":canvas.revision,"request_id":"bad",
                               "revise":propose.id,"move":[-3000,8]]
        _ = await request(invalid,error:true)
        precondition(propose.preview.superlayer === canvas.board)
        let shift:Message = ["board":current,"revision":canvas.revision,"request_id":"shift",
                             "revise":propose.id,"move":[30,5]]
        _ = await request(shift)
        precondition(link.proposal?.strokes.first?.bounds.minX == 190 && propose.preview.superlayer == nil)
        var replace = draft("replace")
        replace["revise"] = link.proposal!.id
        _ = await request(replace)
        precondition(link.proposal?.strokes.first?.bounds.minX == 160)
        let hidden = await request(["limit":24],tool:"check_sketch")
        precondition(!hidden.contains("Retry queue"))
        reviewSuggestion(keep:false)
        precondition(centers()==oldCenters && screenReview!.isHidden && canvas.board.sublayers?.count==1)
        interact()
        precondition(stage.ignoresMouseEvents && !recording)
        _ = await request(draft("screen2"))
        reviewSuggestion(keep:true)
        precondition(canvas.board.sublayers?.count==4 && canvas.latestTarget?["center"] as? [CGFloat] == [256,174])
        precondition(stage.ignoresMouseEvents && paper.board.sublayers?.count==9)
        precondition(screenReview!.isHidden && !recording && !speaking)
        await withCheckedContinuation { done in ledger!.submit(["action":"ping"]) { _ in done.resume() } }
        let kept = await request(["limit":24],tool:"check_sketch")
        precondition(kept.contains("Retry queue") && kept.contains("screen"),kept)
        canvas.edit("undo")
        precondition(canvas.board.sublayers?.count==1 && canvas.canRedo)
        canvas.edit("redo")
        precondition(canvas.board.sublayers?.count==4 && !canvas.canRedo)
        interact()
        if CommandLine.arguments.contains("--profile-review") {
            var samples=[Double]()
            for i in 0..<60 {
                let payload = draft("screen-bench-\(i)")
                let started = DispatchTime.now().uptimeNanoseconds
                _ = await request(payload)
                samples.append(Double(DispatchTime.now().uptimeNanoseconds - started)/1_000_000)
                precondition(link.proposal != nil && !screenReview!.isHidden && !recording && centers()==oldCenters)
                reviewSuggestion(keep:false)
            }
            try! JSONSerialization.data(withJSONObject:samples).write(to:output.appendingPathComponent("screen-timing.json"))
        }
        let late = draft("late")
        _ = await request(draft("unreviewed"))
        closeOverlay()
        precondition(canvasLink?.proposal != nil && !reviewTray.isHidden && !canvas.hasInk)
        _ = await request(late,error:true)
        _ = await request(idea("old-paper",paper.revision,"Stale paper"),error:true)
        reviewSuggestion(keep:false)
        showScreen()
        _ = await request(late,error:true)
        let stopping = DraftClient(runtime!)
        await stopping.send(["board":link.token, "revision":active.revision, "request_id":"before-stop",
                             "draft_flow":["steps":["Web"],"count":2,"area":[30,32,540,80]] as Message], "streaming")
        let lastDraft = link.draft!.preview
        toggleCollaboration()
        precondition(link.draft == nil && lastDraft.superlayer == nil)
        try! stopping.file.close()
        _ = await request([:],error:true)
        toggleCollaboration()
        let freshState = json(await request([:]))
        precondition(freshState["surface"] as? String == "screen" && freshState["last_user_mark"] == nil)
        let penScreen: Message = ["board":freshState["board"]!, "revision":freshState["revision"]!,
                                  "request_id":"screen-pen","marks":[path]]
        _ = await request(penScreen)
        precondition(active === overlay && canvasLink?.proposal?.strokes.first?.tool == .pen)
        reviewSuggestion(keep:false)
        precondition(!overlay.hasInk)
        closeOverlay()
        print("Screen MCP passed: circle, scope, pending edit and move, stable controls, click-through, keep, undo, redo, stale refusal.")
        toggleCollaboration()
        _ = await request([:], error:true)
        precondition(canvasLink == nil && reviewTray.isHidden && paper.board.sublayers?.count == 8)
        precondition(!speaking && !sharing && !recording)
        ledger?.submit(["action":"finish"]) { _ in
            print("MCP review passed: off, preview, reject, stale, duplicate, keep, undo, redo, close.")
            exit(0)
        }
    }

    private func exerciseDrafts(output: URL) async {
        let sheet = active, link = canvasLink!, start = sheet.revision
        let owner = DraftClient(runtime!), other = DraftClient(runtime!)
        let area = sheet.screen ? [30,32,540,80] : [40,150,860,120]
        let steps = ["Client","API","Data"]
        func packet(_ id:String, _ field:String, _ value:Any) -> Message {
            ["board":link.token, "revision":sheet.revision, "request_id":sheet.surface + "-" + id, field:value]
        }
        func partial(_ id:String, _ n:Int = 1) -> Message {
            packet(id, "draft_flow", ["area":area,"count":3,"steps":Array(steps.prefix(n))] as Message)
        }
        func final(_ id:String) -> Message {
            packet(id, "flow", ["area":area,"steps":steps] as Message)
        }
        await owner.send(packet("bad","draft_flow",["area":area,"count":1,"steps":steps] as Message),"error")
        let first = await owner.send(partial("progress"),"streaming")
        let draft = link.draft!
        precondition(first["suggested"] as? Int == 1 && draft.steps == ["Client"])
        precondition(draft.preview.superlayer === sheet.board && draft.preview.sublayers?.count == 2)
        let state = await other.send([:])
        precondition(state["streaming"] as? Bool == true && state["pending"] as? Bool == false)
        precondition(state["batch"] == nil && state["proposed_marks"] == nil)
        reviewSuggestion(keep:true)
        precondition(!sheet.hasInk && !sheet.canUndo && link.proposal == nil && sheet.revision == start)
        precondition(reviewTray.isHidden && screenReview?.isHidden != false)
        if !sheet.screen { image(output.appendingPathComponent("first-step.png")) }
        await other.send(partial("progress",2),"error")
        await other.send(packet("progress","cancel_draft",true),"error")
        await other.send(final("progress"),"error")
        await owner.send(packet("progress","cancel_draft",1),"error")
        await owner.send(packet("progress","flow",["area":area,"steps":["Changed","API","Data"]] as Message),"error")
        precondition(draft.preview.superlayer === sheet.board && link.proposal == nil)
        await owner.send(partial("progress",2),"streaming")
        precondition(link.draft?.records.count == 3 && sheet.revision == start && draft.preview.superlayer == nil)
        let second = link.draft!.preview
        await owner.send(final("progress"),"pending_review")
        let idea = link.proposal!
        precondition(link.draft == nil && second.superlayer == nil && sheet.revision == start + 1)
        precondition(idea.strokes.count == 8 && (idea.records[0] as NSDictionary).isEqual(to:draft.records[0]))
        precondition(sheet.screen ? screenReview?.isHidden == false : !reviewTray.isHidden)
        await owner.send(partial("blocked"),"error")
        reviewSuggestion(keep:false)
        await owner.send(final("progress"),"error")
        await owner.send(partial("stop"),"streaming")
        await owner.send(packet("stop","cancel_draft",true),"cancelled")
        await owner.send(final("stop"),"error")
        await owner.send(partial("busy"),"streaming")
        sheet.begin(CGPoint(x:48,y:68))
        precondition(link.draft == nil)
        sheet.end(cancel:true)
        await owner.send(final("busy"),"error")
        await owner.send(partial("disconnect"),"streaming")
        let abandoned = link.draft!.preview
        try! owner.file.close()
        for _ in 0..<100 where link.draft != nil { try! await Task.sleep(nanoseconds:5_000_000) }
        precondition(link.draft == nil && abandoned.superlayer == nil && !sheet.hasInk)
        await other.send(final("disconnect"),"error")
        await other.send(final("fresh"),"pending_review")
        reviewSuggestion(keep:false)
        try! other.file.close()
    }

    private func exerciseFlow(output: URL, send: (Message,Bool) async -> String) async {
        let link = canvasLink!
        let area = [40,150,860,120]
        func request(_ id:String, _ edits:Message = [:]) -> Message {
            let flow: Message = ["steps":["Client","API","Data"], "area":area]
            let body: Message = ["board":link.token,"revision":paper.revision,"request_id":id,"flow":flow]
            return body.merging(edits) { _, new in new }
        }
        _ = await send(request("wrong-flow", ["board":"old-surface"]),true)
        _ = await send(request("stale-flow", ["revision":paper.revision - 1]),true)
        _ = await send(request("mixed-flow", ["marks":[["kind":"label","text":"Test","x":40,"y":60]]]),true)
        let reply = await send(request("flow"),false)
        let preview = link.proposal!
        precondition(reply.contains("pending_review") && !paper.hasInk && !reviewTray.isHidden)
        precondition(preview.records.count == 5 && preview.strokes.count == 8)
        precondition(preview.strokes.allSatisfy { $0.color == palette[1] })
        image(output.appendingPathComponent("flow.png"))
        _ = await send(request("flow", ["revise":preview.id]),true)
        _ = await send(request("over-flow"),true)
        _ = await send(request("bad-batch", ["revise":"wrong"]),true)
        _ = await send(request("mix-move", ["revise":preview.id,"move":[2,3]]),true)
        let tiny: Message = ["steps":["Client","API","Data"], "area":[10,10,110,60]]
        _ = await send(request("tiny", ["revise":preview.id,"flow":tiny]),true)
        precondition(link.proposal?.id == preview.id && preview.preview.superlayer === paper.board)
        let new: Message = ["steps":["Web","Server"], "area":area]
        _ = await send(request("replace-flow", ["revise":preview.id,"flow":new]),false)
        precondition(preview.preview.superlayer == nil && link.proposal?.records.count == 3)
        reviewSuggestion(keep:false)
        precondition(!paper.hasInk && !paper.canRedo && reviewTray.isHidden)

        // Use a detached sheet for the zoom, archive and undo checks.
        let sheet = Canvas()
        sheet.frame = CGRect(x:0,y:0,width:920,height:480)
        let names = ["iii","WWW","Cache","API","Data"]
        let invalid: [Message] = [
            ["steps":["One"],"area":area], ["steps":names + ["Six"],"area":area],
            ["steps":["One"," "],"area":area], ["steps":["One","a\nb"],"area":area],
            ["steps":names,"area":[true,10,860,90] as [Any]], ["steps":names,"area":[900,5,-860,100]],
            ["steps":names,"area":[80,10,860,100]], ["steps":names,"area":area,"other":1]
        ]
        for bad in invalid { precondition((try? sheet.flowLayout(FlowSpec(bad))) == nil) }
        for zoom: CGFloat in [0.2,1,6] {
            sheet.home()
            sheet.zoom(by:zoom)
            let input: Message = ["steps":names, "area":sheet.paperRect]
            let (records, frame) = try! sheet.flowLayout(FlowSpec(input))
            let strokes = try! sheet.suggestion(records)
            let boxes = strokes.filter { $0.tool == .box }.map(\.bounds)
            let labels = strokes.filter { $0.tool == .text }
            let arrows = strokes.filter { $0.tool == .arrow }
            precondition(boxes.count == 5 && arrows.count == 4 && labels.map(\.text) == names)
            precondition(boxes[1].width > boxes[0].width)
            for (box,label) in zip(boxes,labels) {
                precondition(frame.contains(box) && box.contains(label.bounds))
                precondition(abs(label.fontSize * zoom - 22) < 0.01)
                precondition(abs(box.midX - label.bounds.midX) < 0.001)
            }
            for (i,arrow) in arrows.enumerated() {
                precondition(arrow.bounds.minX > boxes[i].maxX && arrow.bounds.maxX < boxes[i + 1].minX)
            }
            let rows = sheet.applySuggestion(strokes,batch:"diagram")
            let data = try! JSONSerialization.data(withJSONObject:rows)
            let restored = Canvas()
            restored.restore(try! JSONSerialization.jsonObject(with:data) as! [Message])
            precondition(restored.inventory.count == 14 && restored.zoom == zoom)
            restored.edit("undo")
            precondition(!restored.hasInk && restored.canRedo)
            restored.edit("redo")
            precondition(restored.inventory.count == 14 && !restored.canRedo)
            sheet.reset()
        }
    }

    // Exercise the actual AppKit hit areas after layout, including the narrowest window.
    private func checkToolbar(in content: NSView) {
        let dockButtons = [controls[.pen]!, controls[.eraser]!, controls[.grab]!, toolMenuButton!,
                           styleButton!, undoButton!, shareButton!, micButton!]
        let dock = micButton.superview!
        let frame = dock.convert(dock.bounds, to: content)
        precondition(content.bounds.contains(frame) && abs(frame.midX - content.bounds.midX) <= 1)
        precondition(frame.height >= 50 && frame.minY >= (active.screen ? 9 : 12))
        var previous = frame.minX
        for button in dockButtons {
            let area = button.convert(button.bounds, to: content)
            precondition(!button.isHiddenOrHasHiddenAncestor && frame.contains(area))
            precondition(area.minX >= previous && area.width >= 36 && area.height >= 36)
            previous = area.maxX
            if button.isEnabled {
                let center = CGPoint(x: area.midX, y: area.midY)
                precondition(content.hitTest(content.convert(center, to: content.superview)) === button)
            }
        }
        if active === overlay {
            for extra in [overlayRecord!, interactButton!, overlayBack!, screenCollaboration!] {
                let area = extra.convert(extra.bounds, to: content)
                precondition(frame.contains(area) && area.width >= 36 && area.height >= 36)
                let center = CGPoint(x: area.midX, y: area.midY)
                if extra.isEnabled {
                    precondition(content.hitTest(content.convert(center, to: content.superview)) === extra)
                }
            }
            return
        }
        precondition(!canvasButton.isHiddenOrHasHiddenAncestor)
        var endOfButton: CGFloat = 0
        // The trash can makes room while a suggestion waits.
        precondition(deletePageButton.isHidden == !reviewTray.isHidden)
        for button in [historyButton!,newPageButton!,deletePageButton!,screenButton!,canvasButton!,finishButton!] where !button.isHidden {
            let slot = button.convert(button.bounds, to:content)
            precondition(!button.isHiddenOrHasHiddenAncestor && content.bounds.contains(slot))
            precondition(slot.minX >= endOfButton && min(slot.width,slot.height) >= 34)
            if button.isEnabled {
                precondition(content.hitTest(content.convert(CGPoint(x:slot.midX,y:slot.midY), to:content.superview)) === button)
            }
            endOfButton = slot.maxX
        }
        let cluster = zoomTray.convert(zoomTray.bounds, to: content)
        precondition(content.bounds.contains(cluster) && cluster.minX >= frame.maxX + 4)
        precondition(zoomTray.arrangedSubviews.count == 3)
        for button in zoomTray.arrangedSubviews {
            let area = button.convert(button.bounds, to: content)
            precondition(!button.isHiddenOrHasHiddenAncestor && cluster.contains(area))
            let center = CGPoint(x: area.midX, y: area.midY)
            precondition(content.hitTest(content.convert(center, to: content.superview)) === button)
        }
        if !reviewTray.isHidden {
            let review = reviewTray.convert(reviewTray.bounds, to: content)
            let sheet = paper.convert(paper.bounds, to: content)
            precondition(review.minY >= sheet.maxY && review.height >= 34 && help.stringValue.isEmpty)
            let stop = canvasButton.convert(canvasButton.bounds, to: content)
            precondition(review.maxX < stop.minX)
            let buttons = reviewTray.arrangedSubviews.compactMap { $0 as? Control }
            precondition(buttons.count == 2)
            for button in buttons {
                let area = button.convert(button.bounds, to: content)
                let center = CGPoint(x: area.midX, y: area.midY)
                precondition(content.hitTest(content.convert(center, to: content.superview)) === button)
            }
        }
    }

    func image(_ destination: URL, view: NSView? = nil, toolbar: Bool = true) {
        let content = view ?? window.contentView!
        content.layoutSubtreeIfNeeded()
        if toolbar { checkToolbar(in: content) }
        content.displayIfNeeded()
        CATransaction.flush()
        guard let bitmap = content.bitmapImageRepForCachingDisplay(in: content.bounds) else { fatalError("No app image") }
        content.cacheDisplay(in: content.bounds, to: bitmap)
        let data = bitmap.representation(using: .png, properties: [:])!
        try! data.write(to: destination)
    }

    private func checkScreenDock(_ output: URL) {
        precondition(isTesting && overlayWindow == nil && !recording && !speaking)
        let original = drawingDock!
        let paperButtons = original.arrangedSubviews
        precondition(paperButtons.contains(shareButton) && paperButtons.contains(micButton))
        // Do not add UI test strokes to the saved drawing fixture.
        let sink = overlay.ledger
        overlay.ledger = nil
        defer { overlay.ledger = sink }
        for index in palette.indices {
            chooseColor(index)
            choose(.pen)
            let widths: [CGFloat] = [.greatestFiniteMagnitude, 820, 720, 640]
            let available = widths[index % widths.count]
            showScreen(maximumDockWidth: available)
            let glass = overlayWindow!, panel = controlsWindow!, holder = panel.contentView!
            precondition(panel.frame.width <= available)
            precondition(panel.frame.width >= drawingDock.fittingSize.width)
            precondition(!glass.isVisible && !panel.isVisible && !glass.isOpaque)
            precondition(drawingDock === original && drawingDock.superview === holder)
            precondition(overlay.color == palette[index] && overlay.width == paper.width)
            precondition(!recording && !speaking && overlayRecord!.label == "Record")
            if index == 0 {
                image(output.appendingPathComponent("screen-dock.png"), view: holder)
                followSays(Self.followNote("after-review")!)
                mic.onText("live words")
                precondition(hint.stringValue == followMessage)
                precondition(followNotice!.ignoresMouseEvents && !followNotice!.frame.intersects(panel.frame))
                image(output.appendingPathComponent("screen-notice.png"), view: followNotice!.contentView!, toolbar: false)
                detachWatcher()
                precondition(followNotice == nil && hint.stringValue.isEmpty && Self.followNote("watching") == nil)
                precondition(Self.followNote("still-saving")!.contains("goes right after"))
                // Reopening an answered label asks nothing, so the note says what does.
                precondition(["type-again","circle-then-type","nothing-drawn"].allSatisfy { Self.followNote($0)!.contains("as a new label") })
                let planned = panel.frame
                shareButton.performClick(nil)
                precondition(shareButton.selected && shareButton.label == "Sharing text" && panel.frame.width == planned.width)
                precondition(micButton.toolTip!.contains("shared"))
                image(output.appendingPathComponent("screen-shared.png"), view: holder)
                shareButton.performClick(nil)
                precondition(!shareButton.selected && shareButton.label == "Share captions" && panel.frame.width == planned.width)
                if let visible = glass.screen?.visibleFrame {
                    panel.setFrameOrigin(CGPoint(x: visible.maxX - 42,y: visible.maxY - 30))
                    windowDidMove(Notification(name:NSWindow.didMoveNotification, object:panel))
                    precondition(visible.contains(panel.frame))
                    panel.setFrame(planned, display:false)
                }
            }
            if index == 1 { image(output.appendingPathComponent("screen-ink.png"), view: holder) }
            overlay.begin(CGPoint(x: 12, y: 24))
            overlay.move(CGPoint(x: 89, y: 47))
            overlay.end()
            precondition(undoButton.isEnabled && undoButton.icon == "arrow.uturn.backward")
            let ink = overlay.board.sublayers!.last!.sublayers!.first! as! CAShapeLayer
            let pigment = overlay.inventory.last!.stroke.variable ? ink.fillColor : ink.strokeColor
            precondition(pigment == NSColor(hex: palette[index]).cgColor && ink.lineWidth == paper.width)
            interact()
            precondition(glass.ignoresMouseEvents && overlay.hasInk && interactButton!.selected)
            for (key, code) in [("m", 46), ("s", 1), ("4", 21)] {
                let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                    windowNumber: glass.windowNumber, context: nil, characters: key, charactersIgnoringModifiers: key,
                    isARepeat: false, keyCode: UInt16(code))!
                precondition(!handle(event) && !micBusy && !speaking && overlay.color == palette[index])
            }
            choose(.arrow)
            precondition(!glass.ignoresMouseEvents && !usingApp && overlay.hasInk)
            overlay.edit("undo")
            precondition(undoButton.isEnabled && undoButton.icon == "arrow.uturn.forward")
            undoOrRedo()
            precondition(undoButton.isEnabled && undoButton.icon == "arrow.uturn.backward")
            chooseColor((index+1) % palette.count)
            cycleWidth()
            if index == 0 {
                // Only paint the recording state. Never start capture.
                let compact = panel.frame
                clipStart = time - 43000
                recording = true
                refresh()
                precondition(overlayRecord!.label.hasPrefix("Stop") && panel.frame.width == compact.width)
                image(output.appendingPathComponent("screen-stop.png"), view: holder)
                recording = false
                refresh()
                precondition(panel.frame.width == compact.width)
            }
            closeOverlay()
            precondition(paper.tool == .arrow && paper.color == palette[(index+1) % palette.count])
            precondition(paper.width == overlay.width && drawingDock === original && original.superview === dockSlot)
            precondition(original.arrangedSubviews == paperButtons && !overlay.hasInk)
            precondition(shareButton.compact && !micButton.compact)
            window.contentView!.layoutSubtreeIfNeeded()
            checkToolbar(in: window.contentView!)
        }
        precondition(drawingDock.spacing == dockSpacing)
        choose(.pen)
        chooseColor(0)
        paper.width = 3; overlay.width = 3
        hint.stringValue = ""
        refresh()
        print("Shared Paper and Screen dock passed four round trips, all inks, click-through, undo, redo and stop timer.")
    }

    private func testRecordingCleanup(at root: URL) throws {
        let suite = "Grapho.test." + UUID().uuidString
        let prefs = UserDefaults(suiteName:suite)!
        defer { prefs.removePersistentDomain(forName:suite) }
        let fm = FileManager.default
        let base = root.appendingPathComponent("sketches/trial", isDirectory:true)
        try fm.createDirectory(at:base, withIntermediateDirectories:true)
        let clips = (1...7).map { String(format:"screen-%02d.mp4", $0) }
        let kept = ["transcript.txt","paper-001.png","drawing.json","speech.json","timeline.jsonl"]
        func file(_ name: String) -> URL { base.appendingPathComponent(name) }
        let manifest: Message = ["id":"trial", "status":"complete", "media":(clips+kept).map { ["file":$0] }]
        try JSONSerialization.data(withJSONObject:manifest).write(to:file("manifest.json"))
        for name in clips + kept { try Data(name.utf8).write(to:file(name)) }
        let start = Date()
        let due = start.addingTimeInterval(RecordingCleanup.delay)
        let first = RecordingCleanup(defaults:prefs)
        precondition(!first.enabled)
        first.recordingStarted(clips[0])
        first.setEnabled(true)
        for name in clips[1...5] + kept { first.recordingStarted(name) }
        first.saved(folder:base.path, at:start)
        // A fresh process, altered recording, replacement, symlink and hard link.
        let next = RecordingCleanup(defaults:prefs)
        next.sweep(at:due.addingTimeInterval(-1)) { _ in fatalError("Too early") }
        try Data("edited clip".utf8).write(to:file(clips[2]))
        try Data("different".utf8).write(to:file(clips[3]), options:.atomic)
        try fm.moveItem(at:file(clips[4]),to:file("backup.mp4"))
        try fm.createSymbolicLink(at:file(clips[4]),withDestinationURL:file("transcript.txt"))
        try fm.linkItem(at:file(clips[5]),to:file("other.mp4"))
        var attempts = 0
        next.sweep(at:due) { _ in attempts += 1; throw fail("Trash unavailable") }
        precondition(attempts == 1)
        let bin = root.appendingPathComponent("mock-trash.mp4")
        next.sweep(at:due) { url in
            precondition(url.path == file(clips[1]).path)
            try fm.moveItem(at:url,to:bin)
        }
        precondition(fm.fileExists(atPath:bin.path))
        for name in clips + kept where name != clips[1] {
            precondition(fm.fileExists(atPath:file(name).path))
        }
        next.recordingStarted(clips[6])
        next.saved(folder:base.path, at:start)
        next.setEnabled(false)
        next.setEnabled(true)
        next.sweep(at:due) { _ in fatalError("Cancelled cleanup resumed") }
        print("Verified video-only cleanup, restart, opt-in, cutoff, retry and cancellation.")
    }

    private func verifyPenFrames() {
        for screen in [false, true] {
            let test = Canvas(screen:screen)
            test.frame = paper.frame
            test.assist = false
            test.naturalInk = false // Exact legacy reference path
            window.contentView!.addSubview(test)
            defer { test.removeFromSuperview() }
            let points = (0...257).map { i in
                CGPoint(x: 55 + CGFloat(i) * 2, y: 210 + 26 * sin(CGFloat(i)/5))
            }
            test.begin(points[0])
            for i in 1...257 {
                test.move(points[i])
                if [1,2,31,63,64,65,115,203,256].contains(i) {
                    // No explicit layout call here. Commit must publish the
                    // latest point even if the mouse button is still down.
                    CATransaction.flush()
                    let root = test.board.sublayers!.last as! CAShapeLayer
                    let tip = root.sublayers?.last as? CAShapeLayer ?? root
                    guard tip.path?.currentPoint == points[i] else {
                        fatalError("Stale pen at move \(i), screen \(screen)")
                    }
                }
            }
            test.end()
            let path = (test.board.sublayers?.last as? CAShapeLayer)?.path
            let reference = Stroke(tool:.pen,samples:points.map { Sample($0,0) },color:palette[0],width:3)
            test.add(reference)
            let expected = (test.board.sublayers?.last as? CAShapeLayer)?.path
            precondition(path != nil && path == expected)
            test.edit("clear")
            test.begin(points[0])
            test.move(points[1])
            test.end(cancel:true)
            CATransaction.flush()
            precondition(!test.hasInk && (test.board.sublayers ?? []).isEmpty)
            test.begin(points[0])
            test.move(points[1])
            test.end()
            precondition((test.board.sublayers?.first as? CAShapeLayer)?.path?.currentPoint == points[1])
        }
        print("Pen frames, paper and overlay endpoints, cancellation and exact final curves verified.")
    }

    private func exerciseBoard(output: URL) {
        verifyPenFrames()
        verifyNaturalInk()
        verifyInkControls()
        verifyEraser()
        verifyGrab()
        verifySelection(output)
        verifyLabels(output)
        verifyZoomSizes()
        verifyScrolling()
        try! testRecordingCleanup(at:output)
        var camera = Viewport()
        let origin = CGPoint(x: 123,y: 89)
        camera.magnify(by: 1.9, at: origin)
        precondition(hypot(camera.world(origin).x-origin.x, camera.world(origin).y-origin.y) < 1e-8)
        camera.magnify(by: 10, at: origin)
        precondition(camera.zoom == 6)
        // Feed normalized contacts through the same reducer as AppKit.
        func finger(_ id: Int, _ x: CGFloat, _ y: CGFloat) -> ScreenGesture.Finger {
            .init(id:id, position:CGPoint(x:x,y:y), size:CGSize(width:150,height:100))
        }
        let aim = CGPoint(x:141,y:184)
        let screen = Canvas(screen:true)
        screen.frame = CGRect(x:0, y:0, width:802, height:602)
        func send(_ points: [ScreenGesture.Finger], cancel: Bool = false) {
            screen.receive(points, cancelled:cancel, testAnchor:aim)
        }
        let a = finger(1,0.2,0.8), b = finger(2,0.4,0.8)
        let c = finger(1,0.3,0.7), d = finger(2,0.5,0.7)
        send([a]); send([a,b]); send([d,c]); send([c]); send([finger(1,0.301,0.701)]); send([])
        precondition(!screen.hasInk)
        send([a,b]); send([d,c]); send([d]); send([finger(2,0.6,0.6)])
        let startTip = CGPoint(x:273, y:272), newTip = CGPoint(x:330.6,y:310.4)
        let fingerPath = (screen.board.sublayers!.first!.sublayers!.first as! CAShapeLayer).path!
        precondition(fingerPath.boundingBoxOfPath.contains(startTip) && hypot(fingerPath.currentPoint.x-newTip.x,fingerPath.currentPoint.y-newTip.y) < 0.01)
        send([c,d]); send([])
        let box = screen.inventory.first!.stroke.bounds
        precondition(hypot(box.minX-startTip.x,box.minY-startTip.y) < 0.01 &&
                     hypot(box.maxX-newTip.x,box.maxY-newTip.y) < 0.01)
        precondition(screen.board.sublayers?.count == 1)
        // Merely moving a finger to reach the controls must never leave ink.
        send([a]); send([c]); send([])
        precondition(screen.board.sublayers?.count == 1)
        func beginTouchInk() { send([a,b]); send([a]); send([c]) }
        beginTouchInk(); send([],cancel:true)
        beginTouchInk(); send([a,b,finger(3,0.7,0.5)]); send([a]); send([c]); send([])
        beginTouchInk(); screen.edit("undo"); send([c]); send([])
        precondition(screen.board.sublayers?.count == 1)
        beginTouchInk(); send([])
        precondition(screen.board.sublayers?.count == 2)
        screen.edit("undo"); precondition(screen.hasInk && screen.canRedo)
        screen.edit("redo"); precondition(screen.hasInk && !screen.canRedo)
        screen.edit("clear"); precondition(!screen.hasInk && !screen.canRedo)
        precondition(VoiceCapture.normalizedSignal(0) == 0 && VoiceCapture.normalizedSignal(1) == 1)
        precondition(VoiceCapture.normalizedSignal(0.0001) < VoiceCapture.normalizedSignal(0.01))
        // Drawing on paper remains a regular click and drag. Screen-only
        // contacts must never create ink on the paper underneath.
        let untouched = Canvas()
        untouched.frame = screen.frame
        untouched.receive([a], testAnchor:aim)
        untouched.receive([c], testAnchor:aim)
        untouched.receive([], testAnchor:aim)
        precondition(!untouched.hasInk)
        beginTouchInk(); screen.cancelInput(); send([c]); send([])
        precondition(!screen.hasInk)
        var gesture = ScreenGesture()
        let edges = screen.bounds.insetBy(dx:1,dy:1)
        _ = gesture.accept([a,b], pointer:aim, bounds:edges)
        guard case let .aim(clamped) = gesture.accept([finger(1,0.96,0),finger(2,1,0)], pointer:aim, bounds:edges)
            else { fatalError("Missing aim") }
        precondition(clamped == CGPoint(x:edges.maxX, y:edges.maxY))
        _ = gesture.accept([], pointer:aim, bounds:edges)
        _ = gesture.accept([a,b], pointer:aim, bounds:edges)
        _ = gesture.accept([a], pointer:aim, bounds:edges)
        guard case let .begin(anchor,_) = gesture.accept([c], pointer:newTip, bounds:edges)
            else { fatalError("Missing pen stroke") }
        precondition(anchor == aim)
        guard case .cancel = gesture.accept([d], pointer:aim, bounds:edges)
            else { fatalError("A new touch inherited a stroke") }
        var ring = Stroke(tool:.pen, samples:[], color:palette[2], width:3)
        for i in 0...80 {
            let angle = CGFloat(i) * .pi / 40
            ring.samples.append(Sample(CGPoint(x:180+85*cos(angle), y:110+37*sin(angle)), i*10))
        }
        for zoom: CGFloat in [0.5, 1, 2, 6] {
            ring.assist(zoom:zoom)
            precondition(ring.tool == .pen && !ring.assisted && ring.samples.count == 81)
        }
        let paperPan = Canvas()
        paperPan.frame = screen.frame
        paperPan.pan(from: CGPoint(x:130, y:60), to: CGPoint(x:80, y:45))
        precondition(paperPan.board.affineTransform().tx == -50 && paperPan.board.affineTransform().ty == -15)
        screen.pan(from: aim, to: newTip)
        precondition(screen.board.affineTransform().isIdentity)
        let retina = CGSize(width: 1728, height: 1117)
        precondition(ScreenCapture.format(size:retina,pixelScale:2,compact:true) == (1600,1034,15))
        precondition(ScreenCapture.format(size:retina,pixelScale:2,compact:false) == (2560,1654,30))
        precondition(ScreenCapture.format(size:CGSize(width:720,height:1280),pixelScale:1,compact:true) == (720,1280,15))
        precondition(Self.elapsed(-1) == "00:00" && Self.elapsed(179999) == "02:59" && Self.elapsed(180000) == "03:00")
        print("Two-finger aim, one-finger drawing, pan, cancellation, compact sizes and timer verified.")
        precondition(!speaking && !recording && !sharing)
        var pauses = CaptionPause()
        func sample(_ power: Double, _ n: Int) -> Int {
            (0..<n).reduce(0) { sum,_ in sum + (pauses.observe(power) ? 1 : 0) }
        }
        precondition(sample(0,140) == 0 && sample(0.02,1) == 0 && sample(0,100) == 0)
        precondition(sample(0.01,15) == 0 && sample(0,65) == 0)
        precondition(sample(0.01,20) == 0 && sample(0,81) == 0 && sample(0,1) == 1)
        precondition(sample(0,240) == 0 && sample(0.05,130) == 0)
        let shareItem = NSMenuItem()
        toggleSharing(shareItem)
        precondition(sharing && sharingEnabledAt <= time)
        let agentMenu = NSApp.mainMenu?.item(withTitle:"Board")?.submenu?.item(withTitle:"Live agent")?.submenu
        for choices in [agentMenu, canvasButton.menu] {
            precondition(choices?.items.compactMap({ $0.representedObject as? String }) == ["Codex", "Claude"])
        }
        precondition(agentMenu?.items.contains(where: {
            $0.action == #selector(toggleSharing) && $0.state == .on }) == true)
        precondition(watcher == nil && !speaking && !recording)
        toggleSharing(shareItem)
        precondition(!sharing && sharingEnabledAt == Int.max)
        let previous = canvasLink!.token
        watcher = FollowSession(provider:"Codex", token:previous, sharing:false, openedLink:false)
        sharing = true
        toggleCollaboration()
        precondition(canvasLink != nil && canvasLink!.token != previous && watcher == nil)
        precondition(allowsSuggestions && !sharing && sharingEnabledAt == Int.max)
        hint.stringValue = ""
        window.setContentSize(CGSize(width: 820,height: 500))
        adaptToolbar()
        precondition(screenButton.compact && !speaking && !recording)
        image(output.appendingPathComponent("compact.png"))
        checkScreenDock(output)
        window.setContentSize(CGSize(width: 1000,height: 690))
        adaptToolbar()
        precondition(!screenButton.compact)
        precondition(micButton.label == "Dictate" && !speaking && !sharing && !recording)
        precondition(canvasLink != nil && canvasButton.selected && watcher == nil)
        // One circle drawn in sixteen drags, just like a remote mouse.
        let segmented = Canvas()
        segmented.frame = .init(x:0,y:0,width:1414,height:678)
        func corner(_ i:Int) -> CGPoint {
            let theta = CGFloat(i) * .pi/8
            return .init(x:675+109*cos(theta),y:292.5+102.5*sin(theta))
        }
        for i in 0..<16 {
            segmented.begin(corner(i)); segmented.move(corner(i+1)); segmented.end()
            precondition((segmented.latestTarget?["loop"] as? Bool) == (i == 15))
        }
        let targetCenter = segmented.latestTarget?["center"] as! [CGFloat]
        precondition(abs(targetCenter[0]-675)<1 && abs(targetCenter[1]-292.5)<1)
        segmented.edit("undo")
        precondition(segmented.latestTarget?["loop"] as? Bool == false)
        segmented.edit("redo")
        precondition(segmented.latestTarget?["loop"] as? Bool == true)
        let wide = Canvas(screen:true)
        wide.frame = .init(x:0,y:0,width:1470,height:956)
        for i in 0...84 {
            let a = CGFloat(i) * .pi / 40 - 1.05
            let x = 350 + 173.46*cos(a) + 2*sin(3*a)
            let y = 673 + 60.228*sin(a) + 1.5*cos(4*a) - 3*cos(a)
            if i == 0 { wide.begin(.init(x:x,y:y)) } else { wide.move(.init(x:x,y:y)) }
        }
        wide.end()
        precondition(wide.latestLoop != nil)
        // Round a button and well past the start, where the ends sit far apart.
        for i in 0...60 {
            let a = -2 + CGFloat(i) * (2 * .pi + 0.55) / 60
            let p = CGPoint(x: 700 + 100*cos(a), y: 300 + 34*sin(a))
            if i == 0 { wide.begin(p) } else { wide.move(p) }
        }
        wide.end()
        precondition(wide.latestTarget?["loop"] as? Bool == true && wide.latestLoop != nil)
        wide.begin(.init(x:8,y:8))
        for i in 1...12 {
            let v = CGFloat(8 + 14*min(i,12-i))
            wide.move(.init(x:v,y:v))
        }
        wide.end()
        precondition(wide.latestLoop == nil)
        let sketch = Canvas()
        sketch.frame = .init(x:0,y:0,width:840,height:560)
        let examples:[Message] = [
            ["kind":"box","x":100,"y":80,"x2":300,"y2":140,"text":"Email queue"],
            ["kind":"arrow","x":300,"y":110,"x2":450,"y2":110]]
        let proposed = try! sketch.suggestion(examples)
        precondition(proposed.count==3)
        precondition((try? sketch.suggestion(examples + [["kind":"clear","x":2,"y":3]])) == nil)
        precondition((try? sketch.suggestion([["kind":"label","text":"test","x":true,"y":5]])) == nil)
        precondition((try? sketch.suggestion([["kind":"label","text":"test","x":839,"y":558]])) == nil)
        let path:Message = ["kind":"pen","points":[[54,98],[61,93],[72,92],[94,110]]]
        let pen = try! sketch.suggestion([path])
        precondition(pen.count == 1 && pen[0].tool == .pen && pen[0].smooth && pen[0].samples.count == 4 && pen[0].color == palette[1])
        for invalid: Any in [[],[[1,1]],[[2,2],[2,2]],[[1,1],[2,3,4]],[[1,1],[-1,0]],[[1,1],[841,8]],
                             [[1,1],[true,1]],[[1,1],[1,Double.nan]],Array(repeating:[34,45],count:129)] as [Any] {
            precondition((try? sketch.suggestion(examples + [["kind":"pen","points":invalid]])) == nil)
        }
        let full: Message = ["kind":"pen","points":(0..<128).map { [$0,73] }]
        precondition((try? sketch.suggestion(Array(repeating:full,count:4)))?.count == 4)
        precondition((try? sketch.suggestion(Array(repeating:full,count:4)+[path])) == nil)
        let inserted=sketch.applySuggestion(proposed,batch:"demo")
        precondition(inserted.allSatisfy { $0["source"] as? String == "agent" })
        precondition(sketch.board.sublayers?.count == 3 && sketch.revision == 1)
        sketch.edit("undo")
        precondition(!sketch.hasInk && sketch.canRedo)
        sketch.edit("redo")
        precondition(sketch.board.sublayers?.count == 3 && !sketch.canRedo)
        sketch.tool = .pen
        sketch.begin(CGPoint(x:20,y:10))
        for x in 21...175 { sketch.move(CGPoint(x:x,y:40)) }
        sketch.end()
        precondition((sketch.board.sublayers?.last as? CAShapeLayer)?.path?.currentPoint == CGPoint(x:175,y:40))
        sketch.edit("undo")
        precondition(sketch.board.sublayers?.count == 3)
        sketch.edit("undo")
        precondition(!sketch.hasInk)
        window.contentView!.layoutSubtreeIfNeeded()
        image(output.appendingPathComponent("blank.png"))
        // Paint the listening state without opening any device.
        speaking = true
        refresh()
        precondition(micButton.label == "Stop mic" && indicator.stringValue.contains("Captions"))
        micButton.signal = 0.72
        image(output.appendingPathComponent("voice.png"))
        speaking = false
        micButton.signal = nil
        refresh()

        func place(_ name: String, _ x: CGFloat, _ y: CGFloat, color: Int = 0) {
            let mark = Stroke(tool: .text, samples: [Sample(CGPoint(x:x,y:y),time)],
                              color: palette[color], width: 3, text: name)
            immediately { paper.add(mark) }
            paper.save(mark)
        }
        func stroke(_ tool: Tool, _ points: [(CGFloat,CGFloat)], color: Int = 0) {
            choose(tool); chooseColor(color)
            paper.begin(CGPoint(x: points[0].0,y: points[0].1))
            for (x,y) in points.dropFirst() { paper.move(CGPoint(x:x,y:y)) }
            paper.end()
        }
        paper.begin(CGPoint(x: 20,y:20)); paper.move(CGPoint(x: 25,y:50)); paper.end(cancel: true)
        precondition(!paper.hasInk)
        place("Checkout",108,85)
        stroke(.pen, [(109,119),(127,118),(152,116),(182,117),(212,114)],color: 3)
        stroke(.pen, [(110,191),(192,192),(302,189),(300,239),(303,301),(196,303),(110,300),(109,242),(111,192)])
        place("Cart",183,232)
        image(output.appendingPathComponent("cart.png"))
        stroke(.arrow,[(316,245),(392,245)])
        stroke(.box,[(405,190),(594,302)])
        place("Review",462,232)
        image(output.appendingPathComponent("review.png"))
        stroke(.arrow,[(611,245),(683,245)])
        stroke(.box,[(698,190),(882,302)])
        place("Pay",773,232)
        image(output.appendingPathComponent("pay.png"))
        stroke(.laser,[(184,250),(504,249)])
        stroke(.arrow,[(500,316),(500,405)])
        paper.edit("undo")
        paper.edit("redo")
        paper.edit("undo")
        stroke(.pen,[(495,318),(496,343),(499,358),(511,374),(528,384),(550,388),(577,389),(608,389)],color: 3)
        stroke(.pen,[(593,378),(609,390),(594,399)],color: 3)
        place("Edit address",630,375,color: 3)
        choose(.pen); chooseColor(0)
        precondition(paper.hasInk && !paper.canRedo)
        let stamp = time
        ledger?.submit(["action":"caption","share":false,"cue":["text":"Edit the address here.","from_ms":0,"to_ms":stamp,"timing":"source"]])
        note("Edit the address here.")
        image(output.appendingPathComponent("demo.png"))
        ledger?.submit(["action":"finish"]) { reply in
            guard let dir = reply["folder"] as? String, !dir.isEmpty else { exit(1) }
            guard let text = reply["prompt"] as? String else { exit(1) }
            let clipboard = NSPasteboard.withUniqueName()
            precondition(!text.contains("Edit the address here.") && text.contains("brief.json"))
            precondition(self.copyHandoff(text, to: clipboard) && clipboard.string(forType: .string) == text)
            clipboard.releaseGlobally()
            self.lastHandoff = text
            let menu = self.options()
            precondition(menu.items.contains(where: { $0.action == #selector(self.copyPrevious) }))
            precondition(menu.items.contains(where: { $0.submenu?.title == "Recording" }))
            print("Verified local handoff on a private test pasteboard and the Board menu.")
            print("rendered and archived synthetic board")
            exit(0)
        }
    }

    // Physical footprint is the charge macOS assigns to each process. Resident
    // bytes are reported separately because they can include shared pages.
    private func memorySample() -> Message {
        func usage(_ pid: pid_t) -> Message {
            var info = rusage_info_v4()
            let status = withUnsafeMutablePointer(to: &info) { ptr in
                ptr.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
                    proc_pid_rusage(pid, RUSAGE_INFO_V4, $0)
                }
            }
            guard status == 0 else { return ["unavailable": true] }
            return ["footprint": info.ri_phys_footprint, "resident": info.ri_resident_size,
                    "peakFootprint": info.ri_lifetime_max_phys_footprint]
        }
        return ["swift": usage(getpid()), "rust": usage(ledger!.workerPID)]
    }

    // Time the complete stroke through path publication and release. The
    // rate is an input batch size, not a claim about hardware refresh rates.
    private func profilePen() -> Message {
        let test = Canvas()
        test.frame = paper.frame
        test.clock = paper.clock
        window.contentView!.addSubview(test)
        defer { test.removeFromSuperview() }
        var result = Message()
        let points = (0...128).map { i in
            CGPoint(x: 70 + CGFloat(i) * 2, y: 250 + 12 * sin(CGFloat(i) / 9))
        }
        // A single clock interval for a burst avoids sub-tick timings.
        // Charging layout and release is covered separately below.
        var ingest = Message()
        for count in [4, 16, 30, 128] {
            var costs = [Double]()
            for n in 0..<320 {
                test.begin(points[0])
                let start = DispatchTime.now().uptimeNanoseconds
                for i in 1...count { test.move(points[i]) }
                let elapsed = Double(DispatchTime.now().uptimeNanoseconds - start) / 1000
                if n >= 20 { costs.append(elapsed) }
                test.end()
                CATransaction.flush()
                let path = (test.board.sublayers?.last as? CAShapeLayer)?.path
                precondition(path?.currentPoint == points[count])
                test.edit("clear")
            }
            costs.sort()
            ingest[String(count)] = ["median_us":costs[150], "p95_us":costs[284]]
        }
        result["input"] = ingest
        for batch in [1, 4, 16, 32, 128] {
            var costs = [Double]()
            for n in 0..<36 {
                let start = DispatchTime.now().uptimeNanoseconds
                test.begin(points[0])
                for i in 1...128 {
                    test.move(points[i])
                    if i % batch == 0 {
                        test.board.layoutIfNeeded()
                        CATransaction.flush()
                    }
                }
                test.end()
                CATransaction.flush()
                let elapsed = Double(DispatchTime.now().uptimeNanoseconds - start) / 1000
                if n >= 4 { costs.append(elapsed) }
                let path = (test.board.sublayers?.last as? CAShapeLayer)?.path
                precondition(path?.currentPoint == points[128])
            }
            costs.sort()
            result[String(batch)] = ["median_us":costs[costs.count / 2], "p95_us":costs[30]]
        }
        return result
    }

    private func exerciseLatency(output: URL) {
        var results = Message()
        let memory = CommandLine.arguments.contains("--memory")
        if memory { results["emptyBytes"] = memorySample() }
        func stats(_ input: [Double]) -> Message {
            let v = input.sorted()
            return ["n":v.count, "p50_ms":v[v.count/2], "p95_ms":v[(95*v.count-1)/100],
                    "p99_ms":v[(99*v.count-1)/100], "max_ms":v.last!,
                    "over_1ms": v.filter { $0 > 1 }.count]
        }
        func timed(_ action: () -> Void) -> Double {
            let start = DispatchTime.now().uptimeNanoseconds
            action()
            return Double(DispatchTime.now().uptimeNanoseconds-start)/1_000_000
        }
        // Time the real input path. Keep model, screen refresh and disk IO
        // outside this measurement. The saved timeline is checked separately.
        var samples: [Double] = [], releases: [Double] = []
        let drawStart = DispatchTime.now().uptimeNanoseconds
        for n in 0..<500 {
            let x = CGFloat(n%25)*33+20, y = CGFloat(n/25)*20+50
            autoreleasepool {
                paper.begin(CGPoint(x: x,y:y))
                for j in 1...30 {
                    let p = CGPoint(x:x+CGFloat(j),y:y+5*sin(CGFloat(j)/4))
                    samples.append(timed { paper.move(p) })
                }
                releases.append(timed { paper.end() })
                CATransaction.flush()
            }
        }
        results["moves"] = stats(samples)
        results["releases"] = stats(releases)
        var long: [Double] = []
        paper.begin(CGPoint(x: 60, y: 280))
        for j in 1...4096 {
            let p = CGPoint(x: 60+CGFloat(j%800), y: 280+100*sin(CGFloat(j)/80))
            long.append(timed { paper.move(p) })
            if j%128 == 0 { CATransaction.flush() }
        }
        paper.end()
        results["drawing_ms"] = Double(DispatchTime.now().uptimeNanoseconds - drawStart) / 1e6
        results["longStroke"] = stats(long)
        results["totalMarks"] = 501
        if CommandLine.arguments.contains("--with-pan") {
            var moves: [Double] = []
            for i in 0..<200 {
                moves.append(timed {
                    paper.changeView(to: CGPoint(x: CGFloat(i),y: CGFloat(i%5)))
                    CATransaction.flush()
                })
            }
            results["viewTransform"] = stats(moves)
            paper.resetTestView()
        }
        let begin = DispatchTime.now().uptimeNanoseconds
        ledger?.submit(["action":"ping"]) { _ in
            results["backlog_ms"] = Double(DispatchTime.now().uptimeNanoseconds-begin)/1e6
            if memory { results["drawnBytes"] = self.memorySample() }
            let finish = DispatchTime.now().uptimeNanoseconds
            self.ledger?.submit(["action":"finish"]) { _ in
                results["finish_ms"] = Double(DispatchTime.now().uptimeNanoseconds-finish)/1e6
                if CommandLine.arguments.contains("--profile-pen") {
                    results["publishByBatch"] = self.profilePen()
                }
                try! JSONSerialization.data(withJSONObject: results, options: [.sortedKeys]).write(to: output)
                exit(0)
            }
        }
    }
}
