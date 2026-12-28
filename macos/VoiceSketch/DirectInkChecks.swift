import AppKit

extension SketchApp {
    /// Screen ink stays on the display and clear of the floating controls.
    func verifyScreenInk() {
        let link = canvasLink!, before = overlay.inventory.count, r = overlay.paperRect
        precondition(active === overlay)
        func line(_ a: [Double], _ b: [Double]) -> Message {
            drawInk(["board": link.token, "group": "screen", "color": palette[1], "width": 3,
                     "marks": [["kind": "pen", "points": [a, b]]]], link: link)
        }
        precondition(line([40, 90], [120, 96])["drawn"] as? Int == 1)
        let dock = (canvasState(link)["avoid"] as! [NSNumber]).map(\.doubleValue)
        precondition(line([dock[0]+dock[2]/2, dock[1]+4], [dock[0]+dock[2]/2+20, dock[1]+8])["refused"] != nil)
        precondition(line([r[2]-5, 90], [r[2]+50, 90])["refused"] != nil)
        // A bent line around the controls is fine, though its rectangle covers them.
        func bent(_ y: Double) -> Message {
            drawInk(["board": link.token, "group": "screen", "color": palette[1], "width": 12,
                     "marks": [["kind": "pen", "points": [[dock[0]-40, dock[1]+dock[3]/2], [dock[0]-40, y], [dock[0]+dock[2]/2, y]]]]], link: link)
        }
        precondition(bent(dock[1]-8)["drawn"] as? Int == 2 && bent(dock[1]-3)["refused"] != nil)
        // The same goes for a slanted arrow. One that runs into them is refused.
        func arrow(_ a: [Double], _ b: [Double]) -> Message {
            drawInk(["board": link.token, "group": "screen", "color": palette[1], "width": 3,
                     "marks": [["kind": "arrow", "x": a[0], "y": a[1], "x2": b[0], "y2": b[1]]]], link: link)
        }
        precondition(arrow([dock[0]-60, dock[1]+dock[3]/2], [dock[0]+60, dock[1]-90])["drawn"] as? Int == 3)
        precondition(arrow([dock[0]-60, dock[1]-20], [dock[0]+60, dock[1]+dock[3]/2])["refused"] != nil)
        overlay.edit("undo")
        precondition(overlay.inventory.count == before && line([40, 90], [120, 96])["error"] != nil)
        print("Direct ink on Screen: bounds, controls and stop verified.")
    }

    /// An agent reads the whole page in one call and places ink by name.
    func exerciseBoardMap(session: (Data) async -> Data, send: (Message, String) async -> String) async {
        let link = canvasLink!, before = paper.inventory.count
        func call(_ tool: String, _ args: Message = [:]) async -> Message {
            try! JSONSerialization.jsonObject(with: Data(await send(args, tool).utf8)) as! Message
        }
        func boxes(_ map: Message) -> [Message] { map["boxes"] as? [Message] ?? [] }
        let covered = canvasState(link)["covered"] as! [[CGFloat]]
        precondition(covered.count == 2 && covered.allSatisfy { $0[2] > 20 && $0[3] > 20 && $0[1] > 0 })

        _ = await call("draw_ink", ["lines": ["box 80 380 220 440 Alpha", "box 420 380 560 440 Beta", "arrow 226 410 414 410"]])
        let read = await call("check_sketch"), map = read["map"] as! Message
        let alpha = boxes(map).first { $0["label"] as? String == "Alpha" }!["id"] as! String
        let beta = boxes(map).first { $0["label"] as? String == "Beta" }!["id"] as! String
        let link1 = (map["arrows"] as! [Message]).last!
        precondition(link1["from"] as? String == alpha && link1["to"] as? String == beta && read["events"] == nil)
        // A follow-up poll stays small, and raw events are still there on request.
        let poll = await call("check_sketch", ["cursor": read["cursor"]!])
        precondition(poll["map"] == nil)
        let raw = await call("check_sketch", ["limit": 24])
        precondition(raw["map"] != nil && raw["events"] != nil)

        let named = await call("draw_ink", ["lines": ["box Cache | below \(beta) | to Beta | note 60 s", "arrow Alpha > Cache", "ring Nowhere"]])
        precondition((named["errors"] as! [Message]).compactMap { $0["line"] as? Int } == [3])
        let after = await call("check_sketch")["map"] as! Message
        let cache = boxes(after).first { $0["label"] as? String == "Cache" }!
        let place = cache["rect"] as! [Double]
        precondition(place[1] > 440 && place[0] < 560 && place[2] > 420)
        let ends = (after["arrows"] as! [Message]).suffix(2).map { [$0["from"] as? String, $0["to"] as? String] }
        precondition(ends == [[cache["id"] as? String, beta], [alpha, cache["id"] as? String]], "\(ends)")
        // Another agent can't take this back. Each call is one undo, and undone
        // ink leaves the map.
        let stranger = await call("draw_ink", ["lines": ["undo"]])
        precondition(stranger["errors"] != nil && stranger["undone"] == nil)
        paper.edit("undo")
        let undone = await call("check_sketch")["map"] as! Message
        precondition(!boxes(undone).contains { $0["label"] as? String == "Cache" })
        paper.edit("undo")
        precondition(paper.inventory.count == before)
        // In one conversation, a later call can replace what the last one drew.
        var talk = Data()
        // The second call reads the page after the undo, and the third names a box
        // from its own call. Neither may see ink that is gone or see it twice.
        for (id, lines) in [["box 80 380 220 440 Draft", "box Cache | right Draft | from Draft"],
                            ["undo", "box 80 380 220 440 Final", "box Cache | right Final | from Final", "text hi | below Cache"]].enumerated() {
            talk += try! JSONSerialization.data(withJSONObject: ["jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": ["name": "draw_ink", "arguments": ["lines": lines]]])+Data([10])
        }
        let replies = await session(talk)
        let answer = String(decoding: replies, as: UTF8.self)
        precondition(answer.contains("undone") && !answer.contains("errors") && !answer.contains("not_where_asked"), answer)
        let drawn = paper.inventory.dropFirst(before).map(\.stroke), labels = drawn.map(\.text)
        precondition(labels.contains("Final") && !labels.contains("Draft") && labels.filter { $0 == "Cache" }.count == 1)
        // Placed as if the first drawing had never been there.
        let boxes2 = drawn.filter { $0.tool == .box }
        precondition(boxes2.count == 2 && boxes2[1].bounds.minX > 220 && boxes2[1].bounds.minX < 420 &&
                     abs(boxes2[1].bounds.midY-410) < 30, "\(boxes2.map(\.bounds))")
        paper.edit("undo")
        precondition(paper.inventory.count == before)
        await exerciseSharedPage { await call($0, $1) }
        print("Board map: boxes, links, named placement, bad names, one-step undo and replacing the last drawing verified.")
    }

    /// The person draws while an agent's drawing is still open.
    private func exerciseSharedPage(call: (String, Message) async -> Message) async {
        let before = paper.inventory.count
        func pen(_ first: [String], _ later: [String], tool: String = "pen", meanwhile: () async -> Void) async {
            let process = Process(), input = Pipe()
            process.executableURL = Bundle.main.resourceURL!.appendingPathComponent("voice-sketch-mac")
            process.arguments = [tool]
            process.standardInput = input
            process.standardOutput = FileHandle.nullDevice
            process.standardError = FileHandle.nullDevice
            try! process.run()
            func write(_ lines: [String]) {
                try! input.fileHandleForWriting.write(contentsOf: Data((lines.joined(separator: "\n")+"\n").utf8))
            }
            write(first)
            for _ in 0..<500 where !paper.inventory.contains(where: { $0.stroke.text == "first" }) {
                try? await Task.sleep(for: .milliseconds(10))
            }
            precondition(paper.inventory.contains { $0.stroke.text == "first" }, "The first lines never arrived.")
            await meanwhile()
            write(later)
            try! input.fileHandleForWriting.close()
            await Task.detached { process.waitUntilExit() }.value
        }
        func person(_ r: CGRect) {
            choose(.box)
            paper.begin(CGPoint(x: r.minX, y: r.minY)); paper.move(CGPoint(x: r.maxX, y: r.maxY)); paper.end()
            choose(.pen)
        }
        // The new box is in the way of the agent's next one, which has to miss it.
        let mine = CGRect(x: 80, y: 385, width: 140, height: 60)
        await pen(["box 80 300 220 360 Alpha", "text first | right Alpha"], ["box Second | below Alpha"]) { person(mine) }
        let label = paper.inventory.last { $0.stroke.text == "Second" }!.stroke.bounds
        let second = paper.inventory.last { $0.stroke.tool == .box && $0.stroke.bounds.contains(label) }!.stroke.bounds
        precondition(!second.insetBy(dx: -4, dy: -4).intersects(mine), "\(second)")
        for _ in 0..<3 { paper.edit("undo") }
        precondition(paper.inventory.count == before)
        // The person's box is on top, so the old drawing stays and no second copy joins it.
        await pen(["box 80 300 220 360 Old", "text first | right Old"], ["undo", "box 420 300 560 360 New"]) { person(mine) }
        precondition(!paper.inventory.contains { $0.stroke.text == "New" } && paper.inventory.contains { $0.stroke.text == "Old" })
        for _ in 0..<2 { paper.edit("undo") }
        precondition(paper.inventory.count == before)
        // The person already took the last drawing back. The replacement still appears, and the drawing before it stays.
        func turn(_ lines: [String]) -> String {
            let row: Message = ["jsonrpc": "2.0", "id": 1, "method": "tools/call",
                                "params": ["name": "draw_ink", "arguments": ["lines": lines]]]
            return String(decoding: try! JSONSerialization.data(withJSONObject: row), as: UTF8.self)
        }
        func has(_ text: String) -> Bool { paper.inventory.contains { $0.stroke.text == text } }
        await pen([turn(["box 80 300 220 360 Keep"]), turn(["box 80 400 220 460 Old", "text first | right Old"])],
                  [turn(["undo", "box Fresh | right Keep"])], tool: "mcp") { paper.edit("undo") }
        precondition(has("Keep") && has("Fresh") && !has("Old"))
        for _ in 0..<2 { paper.edit("undo") }
        precondition(paper.inventory.count == before)
        // A replacement with a mistake in it is sent again, `undo` and all.
        await pen([turn(["box 80 300 220 360 Keep"]), turn(["box 80 400 220 460 Old", "text first | right Old"])],
                  [turn(["undo", "box Fresh | right Nowhere"]), turn(["undo", "box Fresh | right Keep"])], tool: "mcp") {}
        precondition(has("Keep") && has("Fresh") && !has("Old"))
        for _ in 0..<2 { paper.edit("undo") }
        precondition(paper.inventory.count == before)
        // A first read during a pen stroke waits for the pen, then has the map.
        choose(.pen)
        paper.begin(CGPoint(x: 100, y: 500)); paper.move(CGPoint(x: 140, y: 510))
        let lift = Task { try? await Task.sleep(for: .milliseconds(500)); paper.end() }
        let read = await call("check_sketch", [:])
        await lift.value
        precondition(read["map"] != nil && paper.inventory.count == before+1)
        paper.edit("undo")
    }

    /// Real calls through the packaged tool and private socket. Leaves the paper as it was.
    func exerciseDirectInk(send: (Message, Bool) async -> String) async {
        let link = canvasLink!, before = paper.inventory.count
        func draw(_ lines: [String], error: Bool = false) async -> Message {
            let text = await send(["lines": lines], error)
            return error ? ["text": text] : try! JSONSerialization.jsonObject(with: Data(text.utf8)) as! Message
        }
        func direct(_ group: String, _ more: Message = [:]) -> Message {
            var body: Message = ["board": link.token, "group": group, "color": palette[1], "width": 3,
                                 "marks": [["kind": "pen", "points": [[60, 420], [90, 440], [130, 425]]]]]
            for (key, value) in more { body[key] = value }
            return drawInk(body, link: link)
        }
        // Real ink at once: no proposal or review, in natural ink.
        let first = await draw(["stroke 80,400 140,440 220,390", "color red", "width 6", "ring 320 420 40 28",
                                "box 420 390 600 450 Store", "text 640 400 Done"])
        precondition(first["drawn"] as? Int == 5 && link.proposal == nil && reviewTray.isHidden)
        let ink = paper.inventory.suffix(5).map(\.stroke)
        precondition(ink.map(\.tool) == [.pen, .pen, .box, .text, .text])
        precondition(ink[0].variable && Set(ink[0].samples.map(\.nib)).count > 3 && ink[0].color == palette[1])
        precondition(ink[1].color == palette[2] && ink[1].width == 6 && paper.latestTarget == nil)
        precondition(paper.board.sublayers! == paper.inventory.map(\.layer))
        // One undo and one redo for the whole drawing.
        paper.edit("undo"); precondition(paper.inventory.count == before)
        paper.edit("redo"); precondition(paper.inventory.count == before+5)
        paper.edit("undo")

        // A wrong line is reported and the rest is drawn. Nothing is half drawn.
        let mixed = await draw(["fly 1 2", "stroke 80,400 120,420", "box 10 10 40 30 Far too long a label"])
        precondition(mixed["drawn"] as? Int == 1 && (mixed["errors"] as! [Message]).compactMap { $0["line"] as? Int } == [1, 3])
        paper.edit("undo")
        // An agent takes back only its own drawing, then carries on.
        let again = await draw(["stroke 80,400 120,420", "undo", "line 80 400 160 400"])
        precondition(again["drawn"] as? Int == 1 && paper.inventory.count == before+1)
        paper.edit("undo")

        // It never waits for, joins or reorders the person's open stroke.
        choose(.pen)
        paper.begin(CGPoint(x: 100, y: 500)); paper.move(CGPoint(x: 140, y: 510))
        precondition(direct("during")["drawn"] as? Int == 1 && paper.isBusy)
        paper.move(CGPoint(x: 180, y: 500)); paper.end()
        precondition(paper.inventory.count == before+2 && paper.inventory.last!.layer.name == nil)
        precondition(paper.board.sublayers! == paper.inventory.map(\.layer))
        let buried = drawInk(["board": link.token, "group": "during", "undo": true], link: link)
        precondition(buried["refused"] != nil && paper.inventory.count == before+2)
        paper.edit("undo")
        // The person's undo is a stop. The same drawing cannot continue.
        paper.edit("undo")
        precondition(direct("during")["error"] != nil && paper.inventory.count == before)

        // An agent's undo never touches the person's later change.
        precondition(direct("mine")["drawn"] as? Int == 1)
        paper.tool = .grab; paper.selectAll(); paper.nudge(10, 0)
        let place = paper.inventory.last!.stroke.samples[0].point
        let theirs = drawInk(["board": link.token, "group": "mine", "undo": true], link: link)
        precondition(theirs["refused"] != nil && paper.inventory.last!.stroke.samples[0].point == place)
        paper.edit("undo"); paper.edit("undo"); choose(.pen)
        // Nothing gets in ahead of a page that is still loading.
        paper.restoring = true
        paper.begin(CGPoint(x: 100, y: 500))
        precondition(direct("early")["error"] != nil && paper.inventory.count == before)
        paper.restoring = false
        precondition(!paper.isBusy)

        // Bad or stale requests leave nothing behind.
        for bad: Message in [["board": "old"], ["group": ""], ["color": "#FFFFFF"], ["width": 90], ["marks": []],
                             ["marks": [["kind": "pen", "points": [[1, 2], ["x", 3]]]]],
                             ["marks": [["kind": "pen", "points": [[1, 2], [1e9, 3]]]]],
                             ["marks": [["kind": "pen", "points": [[60, 420], [90, 440]]], ["kind": "blob", "x": 1, "y": 2]]]] {
            let reply = direct("bad", bad)
            precondition(reply["drawn"] == nil && paper.inventory.count == before, "\(bad)")
        }
        // The switch and Pause both stop it.
        toggleDirectInk()
        precondition(direct("off")["error"] != nil)
        let off = await draw(["line 80 400 160 400"], error: true)
        precondition((off["text"] as! String).contains("Direct drawing is off"))
        toggleDirectInk()
        precondition(paper.inventory.count == before && canvasLink === link)
        print("Direct ink: packaged tool, natural width, one-step undo, stop, open strokes and refusals verified.")
    }
}
