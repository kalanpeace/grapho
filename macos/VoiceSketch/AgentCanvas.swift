import AppKit
import Darwin

// One local client, one in-flight request. New MCP sessions use newline framing.
// Old clients half-close after a single JSON object. Neither path polls while idle.
@MainActor
private final class CanvasPeer {
    let socket: Int32
    let source: DispatchSourceRead
    var buffer = Data()
    var deadline: DispatchWorkItem?

    init(_ socket: Int32) {
        self.socket = socket
        source = DispatchSource.makeReadSource(fileDescriptor: socket, queue: .main)
        source.setCancelHandler { close(socket) }
    }

    func closePeer() {
        deadline?.cancel()
        source.cancel()
    }
}

// Open for local suggestions while Co-draw is enabled. No provider is started.
// Bounded, nonblocking reads and writes. No polling between requests.
@MainActor
final class CanvasLink {
    private let source: DispatchSourceRead
    private let location: String
    private(set) var active = true
    private var clients = [Int32:CanvasPeer]()
    private(set) var token = UUID().uuidString
    var seen = Set<String>()
    struct Proposal {
        let id: String
        let records: [Message]
        let strokes: [Stroke]
        let preview: CALayer
        var flowBounds: CGRect?
    }
    var proposal: Proposal?
    private var parked: Proposal?
    var lastDecision: Message?
    /// Direct drawings the user has undone, and the total drawn on this link.
    var stoppedInk = Set<String>()
    var inkCount = 0
    /// How many marks one drawing had at a given revision of the page.
    var inkTally: (group: String, revision: Int, count: Int)?
    var inkFree: CFTimeInterval = 0

    // A draft belongs to the exact open connection, not its reusable fd.
    // It never enters the review tray, the parked proposal or the ledger.
    struct Draft {
        fileprivate let peer: ObjectIdentifier
        fileprivate let key: String
        fileprivate let sheet: Canvas
        fileprivate let timeout: DispatchWorkItem
        let flow: FlowSpec
        let records: [Message]
        let preview: CALayer
        var steps: [String] { flow.steps }
    }
    private(set) var draft: Draft?

    fileprivate func removeDraft(retire: Bool = true) {
        guard let draft else { return }
        self.draft = nil
        draft.timeout.cancel()
        draft.sheet.invalidateDraft = nil
        immediately { draft.preview.removeFromSuperlayer() }
        // An interrupted stream must not reappear as an ordinary final request.
        if retire { seen.insert(draft.key) }
    }

    fileprivate func showDraft(_ flow: FlowSpec, records: [Message], strokes: [Stroke],
                               on sheet: Canvas, peer: ObjectIdentifier, key: String) {
        removeDraft(retire:false)
        let preview = sheet.previewSuggestion(strokes, draft:true)
        let timeout = DispatchWorkItem { [weak self, weak preview] in
            guard let self, let preview, self.draft?.preview === preview else { return }
            self.removeDraft()
        }
        draft = Draft(peer:peer, key:key, sheet:sheet, timeout:timeout, flow:flow, records:records, preview:preview)
        sheet.invalidateDraft = { [weak self] in self?.removeDraft() }
        DispatchQueue.main.asyncAfter(deadline:.now() + 15, execute:timeout)
    }

    // A late request must never land on a different surface, even after S twice.
    // Keep the original paper preview attached to the hidden paper.
    func invalidateRequests() {
        removeDraft()
        token = UUID().uuidString
    }

    func changeSurface(toScreen: Bool) {
        invalidateRequests()
        if toScreen {
            parked = proposal
            proposal = nil
        } else {
            if let pending = proposal {
                lastDecision = ["batch": pending.id, "status": "dismissed", "surface": "screen"]
                removePreview()
            }
            proposal = parked
            parked = nil
        }
    }

    func removePreview() {
        immediately { proposal?.preview.removeFromSuperlayer() }
        proposal = nil
    }

    static func address(_ path: String) throws -> sockaddr_un {
        var address = sockaddr_un()
        let bytes = Array(path.utf8CString)
        guard bytes.count <= MemoryLayout.size(ofValue:address.sun_path) else { throw fail("The local canvas path is too long.") }
        address.sun_family = sa_family_t(AF_UNIX)
        address.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        withUnsafeMutableBytes(of: &address.sun_path) { target in bytes.withUnsafeBytes { target.copyMemory(from: $0) } }
        return address
    }

    init(runtime: String, owner: SketchApp) throws {
        let path = (runtime as NSString).appendingPathComponent("canvas.sock")
        var address = try Self.address(path)
        var meta = stat()
        guard lstat(runtime,&meta)==0, (meta.st_mode & S_IFMT)==S_IFDIR,
              meta.st_uid==getuid(), meta.st_mode & 0o022 == 0 else { throw fail("Grapho needs a private runtime directory.") }
        // The board worker owns the single-instance lock. Only replace a stale
        // user-owned socket, never another kind of file.
        if lstat(path,&meta)==0 {
            guard (meta.st_mode & S_IFMT)==S_IFSOCK, meta.st_uid==getuid(), unlink(path)==0 else {
                throw fail("The local canvas path is already in use.")
            }
        }
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw fail("Could not open a local canvas.") }
        let bound = withUnsafePointer(to:&address) { ptr in
            ptr.withMemoryRebound(to:sockaddr.self, capacity:1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard bound==0, chmod(path,0o600)==0, fcntl(fd,F_SETFL,O_NONBLOCK)==0,
              fcntl(fd,F_SETFD,FD_CLOEXEC)==0, Darwin.listen(fd,4)==0 else {
            close(fd)
            if bound == 0 { unlink(path) }
            throw fail("Could not start Co-draw. Try reopening this board.")
        }
        location = path
        source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .main)
        source.setCancelHandler { close(fd) }
        source.setEventHandler { [weak self, weak owner] in
            guard let self, self.active, let owner else { return }
            let peer = Darwin.accept(fd,nil,nil)
            guard peer >= 0 else { return }
            var uid:uid_t = 0, gid:gid_t = 0
            var one: Int32 = 1
            guard self.clients.count < 16, getpeereid(peer,&uid,&gid)==0, uid==getuid(),
                  fcntl(peer,F_SETFL,O_NONBLOCK)==0, fcntl(peer,F_SETFD,FD_CLOEXEC)==0,
                  setsockopt(peer,SOL_SOCKET,SO_NOSIGPIPE,&one,socklen_t(MemoryLayout.size(ofValue:one)))==0
            else { close(peer); return }
            let client = CanvasPeer(peer)
            self.clients[peer] = client
            client.source.setEventHandler { [weak self, weak owner, weak client] in
                guard let self, let client else { return }
                guard let owner, self.active, owner.canvasLink === self else { self.drop(client);return }
                self.read(client, owner:owner)
            }
            self.expirePartial(client)
            client.source.resume()
        }
        source.resume()
    }

    private func expirePartial(_ client: CanvasPeer) {
        let timer = DispatchWorkItem { [weak self, weak client] in
            if let client, client.deadline != nil { self?.drop(client) }
        }
        client.deadline = timer
        DispatchQueue.main.asyncAfter(deadline:.now()+1.5,execute:timer)
    }

    private func drop(_ client: CanvasPeer) {
        if draft?.peer == ObjectIdentifier(client) { removeDraft() }
        if clients[client.socket] === client { clients.removeValue(forKey:client.socket) }
        client.closePeer()
    }

    private func read(_ client: CanvasPeer, owner: SketchApp) {
        guard clients[client.socket] === client else { return }
        var bytes = [UInt8](repeating:0,count:4096)
        let n = Darwin.read(client.socket,&bytes,bytes.count)
        if n < 0 && (errno == EAGAIN || errno == EINTR) { return }
        guard n >= 0 else { drop(client);return }
        client.buffer.append(contentsOf:bytes.prefix(n))
        let framed = client.buffer.last == 10
        guard client.buffer.count <= (framed ? 16385:16384) else { drop(client);return }
        if n > 0 && !framed {
            if client.deadline == nil { expirePartial(client) }
            return
        }
        client.deadline?.cancel()
        client.deadline = nil
        guard !client.buffer.isEmpty else { drop(client);return }
        let request = client.buffer
        client.buffer.removeAll(keepingCapacity:false)
        func answer(_ message:Message) {
            guard var data = try? JSONSerialization.data(withJSONObject:message), data.count <= 16384
            else { drop(client);return }
            if framed { data.append(10) }
            let written = data.withUnsafeBytes { Darwin.write(client.socket,$0.baseAddress,data.count) }
            if !framed || written != data.count { drop(client) }
        }
        if request == Data("{\"ready\":true}\n".utf8) {
            answer(["ready":true])
        } else {
            owner.receiveDrawing(request,link:self,peer:framed ? ObjectIdentifier(client) : nil,reply:answer)
        }
    }

    func stop() {
        guard active else { return }
        removeDraft()
        removePreview()
        immediately { parked?.preview.removeFromSuperlayer() }
        parked = nil
        active = false
        source.cancel()
        for client in clients.values { client.closePeer() }
        clients.removeAll()
        unlink(location)
    }
}

extension SketchApp {
    func endCollaboration() {
        circleLookup.enabled = false
        detachWatcher()
        canvasLink?.stop()
        canvasLink = nil
    }

    func enableSuggestions() {
        guard canvasLink == nil, let runtime, directory != nil, !finishing, !switching else { return }
        do { canvasLink = try CanvasLink(runtime:runtime,owner:self) }
        catch { report(error.localizedDescription) }
    }

    @objc func toggleCollaboration() {
        if let watcher {
            detachWatcher()
            note("\(watcher.provider) stopped following.")
            refresh()
            return
        }
        if canvasLink != nil {
            endCollaboration()
            note("Co-draw paused. Only you can draw.")
        } else {
            enableSuggestions()
            guard canvasLink != nil else { return }
            note("Co-draw on. You decide which suggestions to keep.")
        }
        allowsSuggestions = canvasLink != nil
        syncAgentMenus()
        if !isTesting { UserDefaults.standard.set(!allowsSuggestions,forKey:"PauseCoDraw") }
        refresh()
    }

    func reviewSuggestion(keep: Bool) {
        guard let link = canvasLink, let idea = link.proposal, let ledger, !switching,
              !finishing, !active.isBusy else { return }
        clearFollowNote()
        link.removePreview()
        link.lastDecision = ["batch":idea.id, "status": keep ? "kept" : "dismissed", "surface":active.surface]
        if keep {
            let marks = active.applySuggestion(idea.strokes, batch:idea.id)
            ledger.submit(["action":"batch","marks":marks])
        }
        if !speaking && !active.screen {
            note(keep ? "Kept on paper    ·    ⌘Z to undo" : "Suggestion dismissed", delay:2.5)
        }
        refresh()
    }

    // Include the review panel even while hidden. It appears with the preview.
    var reservedControls: CGRect? {
        guard active.screen, let panel = controlsWindow, let stage = overlayWindow else { return nil }
        let reserved = panel.frame.union(screenReviewPanel?.frame ?? panel.frame)
        return active.convert(stage.convertFromScreen(reserved), from:nil)
    }

    func canvasState(_ link: CanvasLink) -> Message {
        let sheet = active
        var state: Message = [
            "board": link.token, "surface": sheet.surface, "revision": sheet.revision,
            "viewport": sheet.paperRect, "pending": link.proposal != nil,
            "units": "Points from top left, y increases down. Rectangles are [x,y,width,height].",
            // Label text at the current zoom. Size boxes from this.
            "font_px": sheet.labelFontSize
        ]
        if link.draft != nil { state["streaming"] = true }
        // Marks on the page that are not in the saved timeline yet.
        if let ledger, ledger.waiting > 0 { state["saving"] = true }
        if drawsDirectly { state["direct"] = true }
        if var focus = sheet.latestTarget {
            if sheet === overlay {
                circleLookup.enrich(&focus, revision:sheet.revision, token:link.token)
            }
            state["last_user_mark"] = focus
        }
        if let last = link.lastDecision { state["last_decision"] = last }
        if let pending = link.proposal {
            state["batch"] = pending.id
            state["proposed_marks"] = pending.records
        }
        if !sheet.screen {
            // The toolbar and zoom buttons float over the paper.
            state["covered"] = [dockSlot, zoomTray].compactMap { $0 }.filter { !$0.isHidden }.map { bar -> [CGFloat] in
                let r = sheet.convert(bar.bounds, from:bar), v = sheet.paperRect
                let z = sheet.bounds.width / v[2]
                return [v[0]+r.minX/z, v[1]+r.minY/z, r.width/z, r.height/z]
            }
        }
        if let r = reservedControls {
            state["avoid"] = [r.minX,r.minY,r.width,r.height]
            state["context"] = circleLookup.enabled ?
                "New circles can include untrusted control labels. No pixels or field values." :
                "Ink only. The app beneath the overlay is not shared."
        }
        return state
    }

    // Move an uncommitted proposal as a group. Revalidate all new coordinates
    // before removing its preview. A caller can never change the user's ink.
    private func moved(_ records:[Message], by delta:[NSNumber]) throws -> [Message] {
        guard delta.count == 2, delta.allSatisfy({
            CFGetTypeID($0) != CFBooleanGetTypeID() && $0.doubleValue.isFinite
        }) else { throw fail("Use move with [dx,dy].") }
        return records.map { record in
            var shifted = record
            if let pairs = record["points"] as? [[NSNumber]] {
                // Only records which passed Canvas.suggestion are stored on a proposal.
                shifted["points"] = pairs.map { [$0[0].doubleValue + delta[0].doubleValue,
                                                  $0[1].doubleValue + delta[1].doubleValue] }
            }
            for key in ["x","x2","y","y2"] {
                if let n = record[key] as? NSNumber {
                    shifted[key] = n.doubleValue + delta[key.hasPrefix("x") ? 0 : 1].doubleValue
                }
            }
            return shifted
        }
    }

    /// What an agent hears while someone is drawing or typing.
    func busyAnswer(_ sheet: Canvas) -> Message {
        var answer: Message = ["error":"Canvas busy or closed. Check the current board first."]
        if sheet.isErasing || sheet.isRewording || ledger.map({ $0.waiting > 0 }) == true { answer["saving"] = true }
        // A label can stay open for minutes, so waiting is no help.
        if sheet.isRewording { answer["label"] = true }
        return answer
    }

    fileprivate func receiveDrawing(_ data:Data, link:CanvasLink, peer:ObjectIdentifier?, reply:(Message)->Void) {
        let sheet = active
        if let body = try? JSONSerialization.jsonObject(with:data) as? Message, body.count == 1,
           let ink = body["ink"] as? Message {
            reply(drawInk(ink, link:link))
            return
        }
        guard self.canvasLink === link, link.active, ledger != nil, directory != nil, !finishing, !switching,
              !disconnected, sheet.window?.attachedSheet == nil, !sheet.isBusy else {
            link.removeDraft()
            reply(busyAnswer(sheet)); return
        }
        do {
            guard var body = try JSONSerialization.jsonObject(with:data) as? Message else { throw fail("Expected a drawing request.") }
            if body.isEmpty { reply(canvasState(link)); return }
            // Pair a shared final caption or committed stroke with the
            // active canvas in one tool response. No mic or drafts here.
            if body.count == 1, let key = body["for_draft"] as? String {
                guard directory?.lastPathComponent == ".draft-" + key else {
                    throw fail("The board changed. Check Grapho again.")
                }
                var local = canvasState(link)
                // Only add_sketch {} may inspect the contents of a pending
                // preview. Feed readers can reference its batch for a move.
                local.removeValue(forKey:"proposed_marks")
                local.removeValue(forKey:"last_decision")
                reply(local)
                return
            }
            var target: CGRect?
            if body["point_loop"] as? String == sheet.surface, Set(body.keys) == ["point_loop","board","revision","request_id"] {
                guard link.proposal == nil else { throw fail("Review the pending suggestion first.") }
                guard let loop = sheet.latestLoop else { throw fail("No clear loop in the latest ink. Ask the user to circle the item.") }
                body.removeValue(forKey:"point_loop")
                body["marks"] = [try sheet.pointer(to:loop,avoiding:reservedControls)]
                target = loop
            }
            let keys = Set(body.keys)
            guard keys.isSubset(of:["board","revision","request_id","marks","revise","move","flow","draft_flow","cancel_draft"]),
                  body["board"] as? String == link.token,
                  let key=body["request_id"] as? String, !key.isEmpty, key.utf8.count<=64,
                  let rev=body["revision"] as? NSNumber, CFGetTypeID(rev) != CFBooleanGetTypeID() else {
                throw fail("Invalid request or old surface. Get the current board and revision.")
            }
            guard !link.seen.contains(key) else { throw fail("Already submitted. Do not repeat this request.") }
            guard link.seen.count < 512 else { throw fail("Start a new Co-draw session.") }
            guard rev.doubleValue == Double(sheet.revision) else { throw fail("The canvas changed. Read the latest drawing before retrying.") }
            if let draft = link.draft {
                guard draft.peer == peer, draft.key == key else { throw fail("A different drawing is in progress.") }
            }
            if let cancel = body["cancel_draft"] {
                guard link.draft != nil, keys.count == 4, let flag = cancel as? NSNumber,
                      CFGetTypeID(flag) == CFBooleanGetTypeID(), flag.boolValue else {
                    throw fail("Use cancel_draft on the open draft connection.")
                }
                link.removeDraft()
                reply(["status":"cancelled"])
                return
            }
            let partial = body["draft_flow"] != nil
            if partial || link.draft != nil {
                guard peer != nil, link.proposal == nil, keys.count == 4, partial || body["flow"] != nil else {
                    throw fail("Send only a flow on the open draft connection. Finish any pending review first.")
                }
            }
            if let current = link.proposal {
                guard body["revise"] as? String == current.id else {
                    throw fail("A suggestion is waiting for review. Only revise it when asked.")
                }
            } else if body["revise"] != nil || body["move"] != nil {
                throw fail("No matching suggestion. Check the active board first.")
            }
            let records: [Message]
            var flowBounds: CGRect?
            var draftFlow: FlowSpec?
            if let value = body["draft_flow"] ?? body["flow"] {
                guard body["marks"] == nil, body["move"] == nil else {
                    throw fail("Use flow on its own, without marks or move.")
                }
                let flow = try FlowSpec(value, partial:partial)
                if let old = link.draft?.flow {
                    guard flow.area == old.area, flow.count == old.count, flow.steps.starts(with:old.steps),
                          !partial || flow.steps.count > old.steps.count else {
                        throw fail("Continue the same flow with its original area, step count and names.")
                    }
                }
                (records, flowBounds) = try sheet.flowLayout(flow, streaming:partial || link.draft != nil)
                if partial { draftFlow = flow }
            } else if let current = link.proposal, let delta = body["move"] as? [NSNumber], body["marks"] == nil {
                records = try moved(current.records, by:delta)
                flowBounds = current.flowBounds?.offsetBy(dx:delta[0].doubleValue, dy:delta[1].doubleValue)
            } else if let marks = body["marks"] as? [Message], body["move"] == nil {
                records = marks
            } else { throw fail("Supply marks, a flow, or a move for the pending suggestion.") }
            if let frame = flowBounds, reservedControls?.intersects(frame) == true {
                throw fail("Choose a flow area clear of the Screen controls.")
            }
            guard (1...12).contains(records.count) else { throw fail("Supply 1 to 12 marks.") }
            let strokes = try sheet.suggestion(records)
            if let avoid = reservedControls, strokes.contains(where: {
                $0.tool == .pen && $0.bounds.insetBy(dx:-$0.width,dy:-$0.width).intersects(avoid)
            }) { throw fail("Keep pen strokes clear of the Screen controls.") }
            if let flow = draftFlow, let peer {
                link.showDraft(flow, records:records, strokes:strokes, on:sheet, peer:peer, key:key)
                reply(["status":"streaming","suggested":records.count])
                return
            }
            link.removeDraft(retire:false)
            link.seen.insert(key)
            cancelOffer()
            let id = UUID().uuidString
            if !speaking { note("") }
            link.removePreview()
            link.proposal = .init(id:id,records:records,strokes:strokes,preview:sheet.previewSuggestion(strokes),
                                  flowBounds:flowBounds)
            refresh()
            var response: Message = ["board":link.token,"surface":sheet.surface,"revision":sheet.revision,"batch":id,
                   "status":"pending_review","suggested":records.count]
            if let r = target { response["center"] = [r.midX,r.midY] }
            reply(response)
        } catch { reply(["error":error.localizedDescription]) }
    }
}
