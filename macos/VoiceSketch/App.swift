import AppKit
import AVFoundation
import Carbon.HIToolbox

@MainActor
final class SketchApp: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1020, height: 700),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                          backing: .buffered, defer: false)
    let paper = Canvas()
    let overlay = Canvas(screen: true)
    let circleLookup = CircleLookup()
    let mic = VoiceCapture()
    let capture = ScreenCapture()
    let cleanup = RecordingCleanup()
    var overlayWindow: OverlayWindow?
    var controlsWindow: NSPanel?
    var ledger: Ledger?
    var started: TimeInterval = 0
    var directory: URL?
    var sessionNumber = 0
    var active: Canvas { overlayWindow == nil ? paper : overlay }
    var recording = false
    var recordingNumber = 0
    var switching = false
    var speaking = false
    var micBusy = false
    var watcher: FollowSession?
    var followNotice: NSPanel?
    var followMessage: String?
    var followNoteID: UUID?
    var sharing = false
    var sharingEnabledAt = Int.max
    let dockSlot = NSView()
    var drawingDock: NSStackView!
    var screenExtras = [NSView]()
    var shareButton: Control!
    var recordClock: Timer?
    var testStop: DispatchWorkItem?
    var compactVideo = !UserDefaults.standard.bool(forKey: "FullResolutionVideo")
    var clipStart = 0
    var usingApp = false
    var showOffer: DispatchWorkItem?
    var hideOffer: DispatchWorkItem?
    var offerView: NSStackView!
    var reviewTray: NSStackView!
    var canvasLink: CanvasLink?
    var allowsSuggestions = true
    var drawsDirectly = true
    var pageIDs: [String?] = [nil]
    var pageIndex = 0
    /// Names the person gave. The others show their number.
    var pageNames: [String?] = [nil]
    /// The last page deleted here with a drawing on it, so it can come back.
    var deletedPage: (id: String, title: String)?
    let namePopover = NSPopover()
    var deletePageButton: Control!
    /// Deletions that undo can still take back on each page of this session.
    var pageRemovals = [Int: PageMemory]()
    var leavingPageID: String?
    var newPageButton: Control!
    var toolMenuButton: Control!
    var runtime: String?
    var canvasButton: Control!
    var styleButton: Control!
    let inkPopover = NSPopover()
    var quickKey: EventHotKeyRef?
    var quickKeyUnavailable = false
    var finishing = false
    var quitting = false
    var disconnected = false
    var monitor: Any?
    var hotKey: EventHotKeyRef?
    var statusItem: NSStatusItem?
    var lastHandoff: String?
    var copyNotice: DispatchWorkItem?
    var hintWork: DispatchWorkItem?
    var controls: [Tool: Control] = [:]
    let hint = caption("", size: 13)
    let help = Hint("", size: 13, weight: .medium)
    let indicator = caption("Starting…", size: 12, weight: .medium)
    let heading = caption("Grapho", size: 22, weight: .semibold, color: graphite)
    var micButton: Control!
    var undoButton: Control!
    var screenButton: Control!
    var finishButton: Control!
    var historyButton: Control!
    let savedLabel = caption("", size: 12, weight: .medium)
    var onOpen: (() -> Void)?
    var zoomButton: Control!
    var zoomTray: NSStackView!
    var interactButton: Control?
    var overlayRecord: Control?
    var overlayBack: Control?
    var screenCollaboration: Control?
    var screenReview: NSStackView?
    var screenReviewPanel: NSPanel?
    var demo: String? { argument("--render-test") }
    var isTesting: Bool { demo != nil || argument("--bench") != nil }
    var time: Int {
        max(0, Int(((ProcessInfo.processInfo.systemUptime - started) * 1000).rounded()))
    }
    func argument(_ flag: String) -> String? {
        guard let index = CommandLine.arguments.firstIndex(of: flag), index+1 < CommandLine.arguments.count else { return nil }
        return CommandLine.arguments[index+1]
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.appearance = NSAppearance(named: .aqua)
        if !isTesting {
            allowsSuggestions = !UserDefaults.standard.bool(forKey:"PauseCoDraw")
            drawsDirectly = !UserDefaults.standard.bool(forKey:"ReviewAllAgentInk")
            for canvas in [paper, overlay] {
                canvas.naturalInk = !UserDefaults.standard.bool(forKey: "UniformInk")
                canvas.drawAndHold = !UserDefaults.standard.bool(forKey: "DisableInkHold")
                canvas.erasesWhole = UserDefaults.standard.bool(forKey: "EraseWholeMarks")
            }
        }
        makeWindow()
        makeMenus()
        if !isTesting {
            checkAccess()
            cleanup.check()
            Timer.scheduledTimer(withTimeInterval:3600, repeats:true) { [weak self] _ in
                MainActor.assumeIsolated { self?.cleanup.check() }
            }
            enableShortcut()
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
        }
        startSession()
        if CommandLine.arguments.contains("--request-permissions") {
            requestPermissions()
        }
    }

    @objc func requestPermissions() {
        // Never open a device during setup. Consent stays with the system.
        showAccess()
        AVCaptureDevice.requestAccess(for: .audio) { [weak self] _ in
            DispatchQueue.main.async { self?.showAccess() }
        }
        if !CGPreflightScreenCaptureAccess() {
            DispatchQueue.global(qos:.userInitiated).async { [weak self] in
                _ = CGRequestScreenCaptureAccess()
                DispatchQueue.main.async { self?.showAccess() }
            }
        }
    }
    func showAccess() { checkAccess(show: true) }
    func checkAccess(show: Bool = false) {
        let status = AVCaptureDevice.authorizationStatus(for: .audio)
        let microphone = status == .authorized
        let screen = CGPreflightScreenCaptureAccess()
        // Cache only this app's access flags for troubleshooting. Never infer
        // them from a shell process, which can have a different TCC identity.
        UserDefaults.standard.set(["microphone": microphone ? "allowed" : status == .notDetermined ? "pending" : "denied",
                                   "screen": screen ? "allowed" : "not granted"], forKey:"LastAccessCheck")
        if show {
            note("Microphone \(microphone ? "allowed" : "needs access")   ·   Screen recording \(screen ? "allowed" : "needs access")", delay: 10)
        }
    }

    func makeWindow() {
        window.title = "Grapho"
        window.isReleasedWhenClosed = false
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.titlebarSeparatorStyle = .none
        window.minSize = CGSize(width: 820, height: 500)
        window.delegate = self
        window.backgroundColor = paperColor
        window.isMovableByWindowBackground = false
        window.center()
        window.initialFirstResponder = paper
        if !isTesting { window.setFrameAutosaveName("VoiceSketchBoard") }
        let root = window.contentView!
        let header = NSView()
        header.translatesAutoresizingMaskIntoConstraints = false
        header.wantsLayer = true
        header.layer?.backgroundColor = surface.cgColor
        let mark = GraphoMark()
        mark.translatesAutoresizingMaskIntoConstraints = false
        mark.widthAnchor.constraint(equalToConstant: 32).isActive = true
        mark.heightAnchor.constraint(equalTo: mark.widthAnchor).isActive = true
        let face = NSFont.systemFont(ofSize: 22, weight: .semibold).fontDescriptor
        if let serif = face.withDesign(.serif) { heading.font = NSFont(descriptor: serif, size: 22) }
        let line = NSView()
        line.wantsLayer = true
        line.layer?.backgroundColor = hairline.cgColor
        line.translatesAutoresizingMaskIntoConstraints = false
        shareButton = Control("captions.bubble", "Share captions", help: "Let agents read new captions", style: .tool, size: 150) { [weak self] in
            self?.toggleSharing(NSMenuItem())
        }
        micButton = Control("mic.fill", "Dictate", help: "Dictate on this Mac  M", style: .voice, size: 106) { [weak self] in self?.toggleMic() }
        screenButton = Control("display", "Draw on screen", help: "Draw over this display  S. Click and drag, or aim with two fingers and lift one to draw. Recording starts separately.", size: 142) { [weak self] in self?.showScreen() }
        finishButton = Control("doc.on.doc", "Copy", help: "Copy this page for your agent  ⌘↩", style:.finish, size:88) { [weak self] in self?.copyForAgent() }
        canvasButton = Control("person.2", help: "Co-draw", size:38, height:38) { [weak self] in self?.toggleCollaboration() }
        canvasButton.compact = true
        canvasButton.menu = liveAgentMenu()
        historyButton = Control("chevron.down", "Page 1", help:"Pages and saved boards", size:100, height:38) { [weak self] in self?.showHistory() }
        historyButton.iconLast = true
        historyButton.widest = 220
        newPageButton = Control("plus", help:"New page  ⌘N", size:38, height:38) { [weak self] in self?.newBoard() }
        deletePageButton = Control("trash", help: "Delete this page. A drawing on it can come back from the page menu.", size: 38, height: 38) { [weak self] in self?.deletePage() }
        let left = stack([mark, heading, historyButton, newPageButton, deletePageButton, indicator, savedLabel], gap: 6)
        left.detachesHiddenViews = true
        let specs: [(Tool,String,String)] = [
            (.pen,"pencil","Pen  P   ·   Hold for a shape"), (.eraser,"eraser","Eraser  E   ·   Press again for its choices"),
            (.grab,"rectangle.dashed","Select  V   ·   Move, copy or delete marks")]
        var tools = [NSView]()
        for (key,symbol,label) in specs {
            let b = Control(symbol, help: label, style: .tool, size: 38) { [weak self] in self?.press(key) }
            controls[key] = b
            tools.append(b)
        }
        styleButton = Control("", help: "Ink color and thickness", style: .ink, size: 38) { [weak self] in self?.showStyle() }
        toolMenuButton = Control("square.on.circle", help:"Highlight, shapes and text", style:.tool, size:38) { [weak self] in self?.showTools() }
        tools += [toolMenuButton,styleButton]
        undoButton = Control("arrow.uturn.backward", help: "Undo  ⌘Z", style: .tool, size: 38) { [weak self] in self?.undoOrRedo() }
        undoButton.menu = undoMenu()
        shareButton.compact = true
        tools += [divider(dark:true), undoButton, divider(dark:true), shareButton, micButton]
        drawingDock = tray(tools, dark: true)
        dockSlot.translatesAutoresizingMaskIntoConstraints = false
        let size = drawingDock.fittingSize
        dockSlot.widthAnchor.constraint(equalToConstant: size.width).isActive = true
        dockSlot.heightAnchor.constraint(equalToConstant: size.height).isActive = true
        mountDock(in: dockSlot)
        let keep = Control("checkmark", "Keep", help:"Add this suggestion to the board", style: .action, size: 84) { [weak self] in
            self?.reviewSuggestion(keep:true)
        }
        let decline = Control("", "Dismiss", help:"Remove this suggestion without saving it", size:78) { [weak self] in
            self?.reviewSuggestion(keep:false)
        }
        reviewTray = stack([decline, keep], gap: 4)
        // Existing buttons keep their hit targets when an agent replies.
        let right = stack([reviewTray, screenButton, canvasButton, finishButton], gap: 9)
        right.detachesHiddenViews = true
        reviewTray.isHidden = true
        zoomButton = Control("", "100%", help: "Reset view  ⌘0   ·   Fit drawing  ⌘9", size: 44) { [weak self] in
            guard let self else { return }
            if paper.isAtHome { paper.fit() } else { paper.home() }
        }
        zoomButton.tint = muted
        let zoomIn = Control("plus", help: "Zoom in  ⌘+", size: 44) { [weak self] in self?.paper.zoom(by: zoomStep) }
        let zoomOut = Control("minus", help: "Zoom out  ⌘−", size: 44) { [weak self] in self?.paper.zoom(by: 1/zoomStep) }
        zoomTray = tray([zoomIn, zoomButton, zoomOut])
        zoomTray.orientation = .vertical
        zoomTray.alignment = .centerX
        zoomTray.spacing = 0
        zoomTray.edgeInsets = NSEdgeInsets(top: 3, left: 3, bottom: 3, right: 3)
        paper.translatesAutoresizingMaskIntoConstraints = false
        hint.alignment = .center
        hint.lineBreakMode = .byTruncatingHead
        help.alignment = .center
        let offer = Control("display", "Draw on screen?   S", help: "Show the full display for drawing. Recording stays off.", style: .action, size: 176) { [weak self] in self?.showScreen() }
        let dismiss = Control("xmark", help: "Stay on paper") { [weak self] in self?.cancelOffer() }
        offerView = tray([offer, dismiss])
        offerView.isHidden = true
        paper.reachedEdge = { [weak self] in self?.offerScreen() }
        [paper,header,line,dockSlot,zoomTray,help,hint,offerView].forEach { root.addSubview($0) }
        [left,right].forEach { header.addSubview($0) }
        adaptToolbar()
        NSLayoutConstraint.activate([
            header.leadingAnchor.constraint(equalTo: root.leadingAnchor), header.topAnchor.constraint(equalTo: root.topAnchor),
            header.trailingAnchor.constraint(equalTo: root.trailingAnchor), header.heightAnchor.constraint(equalToConstant: 62),
            left.leadingAnchor.constraint(equalTo: header.leadingAnchor, constant: 90),
            left.centerYAnchor.constraint(equalTo: header.centerYAnchor),
            right.trailingAnchor.constraint(equalTo: header.trailingAnchor, constant: -15),
            right.centerYAnchor.constraint(equalTo: header.centerYAnchor),
            right.leadingAnchor.constraint(greaterThanOrEqualTo: left.trailingAnchor, constant: 10),
            line.topAnchor.constraint(equalTo: header.bottomAnchor), line.heightAnchor.constraint(equalToConstant: 0.5),
            line.leadingAnchor.constraint(equalTo: root.leadingAnchor), line.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            paper.topAnchor.constraint(equalTo: line.bottomAnchor), paper.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            paper.trailingAnchor.constraint(equalTo: root.trailingAnchor), paper.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            dockSlot.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -23),
            dockSlot.centerXAnchor.constraint(equalTo: root.centerXAnchor),
            help.bottomAnchor.constraint(equalTo: dockSlot.topAnchor, constant: -14),
            help.centerXAnchor.constraint(equalTo: root.centerXAnchor),
            help.widthAnchor.constraint(lessThanOrEqualTo: root.widthAnchor, constant: -100),
            offerView.centerXAnchor.constraint(equalTo: paper.centerXAnchor),
            offerView.topAnchor.constraint(equalTo: paper.topAnchor, constant: 10),
            zoomTray.bottomAnchor.constraint(equalTo: dockSlot.bottomAnchor),
            zoomTray.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -8),
            hint.centerXAnchor.constraint(equalTo: root.centerXAnchor),
            hint.topAnchor.constraint(equalTo: line.bottomAnchor, constant: 9),
            hint.widthAnchor.constraint(lessThanOrEqualTo: root.widthAnchor, constant: -70)
        ])
        overlay.revised = { [weak self] in self?.circleLookup.clear() }
        overlay.penCommitted = { [weak self] in
            guard let self, self.circleLookup.enabled else { return }
            self.circleLookup.identify(self)
        }
        for canvas in [paper,overlay] {
            canvas.changed = { [weak self] in self?.refresh() }
            canvas.activity = { [weak self] in self?.refreshSaved() }
            canvas.agentUndone = { [weak self] group in self?.canvasLink?.stoppedInk.insert(group) }
            canvas.copyImage = { [weak self] in self?.copyAsImage() }
            canvas.clearPage = { [weak self] in self?.clearPaper() }
            canvas.accepts = { [weak self] in
                guard let self else { return false }
                return directory != nil && !finishing && !switching && !disconnected && !usingApp
            }
            canvas.chooseAll = { [weak self] in self?.selectAllMarks() }
            canvas.status = { [weak self] message in self?.note(message) }
        }
        mic.onSignal = { [weak self] value in
            self?.micButton.signal = value
        }
        mic.liveCaptions = { [weak self] in self?.sharing == true }
        mic.onText = { [weak self] text in
            // Live words must not cover a reply to what was just asked.
            guard let self, followMessage == nil else { return }
            note(text, delay: 8)
        }
        mic.onCue = { [weak self] cue in
            guard let self else { return }
            let canShare = sharing && (cue["from_ms"] as? Int ?? -1) >= sharingEnabledAt
            ledger?.submit(["action": "caption", "cue": cue, "share": canShare])
        }
        mic.onError = { [weak self] reason in
            self?.speaking = false; self?.micBusy = false
            if self?.testStop != nil { self?.endTrial() }
            self?.refresh(); self?.report(reason)
        }
        capture.onError = { [weak self] reason in self?.interrupted(reason) }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp]) { [weak self] event in
            if event.type == .keyUp {
                if event.keyCode == 49, self?.paper.grabbing == true {
                    self?.paper.grabbing = false
                    return nil
                }
                return event
            }
            return self?.handle(event) == true ? nil : event
        }
        refresh()
    }

    func windowDidResize(_ notification: Notification) { adaptToolbar() }

    func adaptToolbar() {
        screenButton?.compact = window.frame.width < 970
        savedLabel.isHidden = window.frame.width < 1030
        heading.isHidden = window.frame.width < 890
    }

    func startSession() {
        guard ledger == nil else { return }
        disconnected = false
        clearCopied()
        let next = Ledger()
        ledger = next
        paper.ledger = next; overlay.ledger = next
        directory = nil
        recordingNumber = 0
        cleanup.reset()
        sessionNumber += 1
        let current = sessionNumber
        next.onError = { [weak self] reason in
            guard let self, current == sessionNumber else { return }
            finishing = false
            paper.restoring = false
            onOpen = nil
            window.ignoresMouseEvents = false
            refresh()
            if quitting { quitting = false; NSApp.reply(toApplicationShouldTerminate: false) }
            report(reason)
        }
        next.onProgress = { [weak self] in self?.refreshSaved() }
        next.onDisconnect = { [weak self] reason in
            guard let self, current == sessionNumber else { return }
            self.endCollaboration()
            self.disconnected = true
            self.paper.restoring = false
            self.window.ignoresMouseEvents = false
            self.finishing = false
            self.overlay.stopTouch()
            self.ledger = nil; self.paper.ledger = nil; self.overlay.ledger = nil
            Task {
                try? await self.mic.stop()
                self.speaking = false
                if self.overlayWindow != nil { try? await self.returnToPaper() }
                self.refresh()
                if self.quitting { self.quitting = false; NSApp.reply(toApplicationShouldTerminate: false) }
                self.report(reason + " Unsaved changes may be missing. Quit and reopen to reconnect.")
            }
        }
        next.open { [weak self] reply in
            guard let self, current == sessionNumber,
                  let path = reply["folder"] as? String, let zero = reply["start"] as? Double else { return }
            started = zero
            // Match the Rust worker’s monotonic epoch, even across sleep.
            // Capture the epoch once instead of retaining the app per point.
            let clock = {
                let now = Double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW)) / 1e9
                return max(0, Int(((now - zero) * 1000).rounded()))
            }
            paper.clock = clock
            overlay.clock = clock
            directory = URL(fileURLWithPath: path, isDirectory: true)
            runtime = reply["runtime"] as? String
            if allowsSuggestions { enableSuggestions() }
            refresh()
            if reply["recovered"] as? Int ?? 0 > 0 {
                note("A board from an interrupted session is safe. Find it with Board → Continue last sketch.", delay: 10)
            }
            let opened = onOpen
            onOpen = nil
            opened?()
            if isTesting && current == 1 { runDiagnostics() }
            else if current == 1 && CommandLine.arguments.contains("--offer-test") { offerTrial() }
        }
    }

    func note(_ value: String, delay: TimeInterval = 5) {
        hintWork?.cancel()
        hint.stringValue = value
        hint.toolTip = value
        let work = DispatchWorkItem { [weak self] in self?.hint.stringValue = ""; self?.hint.toolTip = nil }
        hintWork = work
        DispatchQueue.main.asyncAfter(deadline: .now()+delay, execute: work)
    }

    func report(_ reason: String) {
        if isTesting { fputs("Grapho test failed: \(reason)\n", stderr); exit(1) }
        active.stopTouch()
        let alert = NSAlert()
        alert.messageText = "Grapho"
        alert.informativeText = reason
        alert.beginSheetModal(for: overlayWindow ?? window)
    }

    func refresh() {
        let ready = directory != nil && !finishing && !switching && !disconnected
        if hint.stringValue == clearedNote, active.hasInk { hint.stringValue = "" }
        for control in [micButton,screenButton,canvasButton,finishButton,historyButton,newPageButton,toolMenuButton] {
            control?.isEnabled = ready
        }
        reviewTray.isHidden = canvasLink?.proposal == nil || !ready || overlayWindow != nil
        // A page can't be deleted during a review, so its button makes room for the choice.
        deletePageButton.isHidden = !reviewTray.isHidden
        configureCoDraw(canvasButton)
        canvasButton.isEnabled = ready && overlayWindow == nil
        paper.isHidden = !ready && directory == nil
        finishButton.label = finishing ? "Saving" : "Copy"
        historyButton.label = pageTitle(pageIndex)
        let place = "Page \(pageIndex+1) of \(pageIDs.count)"
        historyButton.setAccessibilityLabel("\(pageNames[pageIndex].map { $0 + ". " } ?? "")\(place). Pages and saved boards")
        newPageButton.isEnabled = ready && overlayWindow == nil && !micBusy
        // A lone empty page has nothing to delete.
        deletePageButton.isEnabled = newPageButton.isEnabled && (pageIDs.count > 1 || pageNames[pageIndex] != nil || paper.hasInk || paper.canUndo)
        refreshSaved()
        micButton.isEnabled = ready && !micBusy
        micButton.icon = speaking ? "stop.fill" : "mic.fill"
        micButton.label = micBusy ? "Wait" : speaking ? "Stop mic" : "Dictate"
        micButton.toolTip = speaking ? "Stop captions  M" : "Dictate  M. Transcribe locally on this Mac. Captions stay private unless you share them."
        if sharing {
            micButton.toolTip = (speaking ? "Stop captions  M." : "Dictate  M.") + " New final captions are shared with connected agents."
        }
        micButton.setAccessibilityLabel(micButton.toolTip)
        micButton.selected = speaking
        shareButton.isEnabled = ready && (watcher?.ready ?? true)
        shareButton.selected = sharing
        shareButton.label = sharing ? "Sharing text" : "Share captions"
        shareButton.icon = sharing && !shareButton.compact ? "checkmark" : "captions.bubble"
        shareButton.toolTip = sharing ? "Stop sharing new captions with agents. Previously shared text stays in this session." : "Share new final captions with connected agents. Your microphone stays under your control."
        shareButton.setAccessibilityLabel(shareButton.toolTip)
        indicator.stringValue = finishing ? "Saving…" : directory == nil ? "Starting…" : speaking ? (sharing ? "● Sharing" : "● Captions") : sharing ? "● Sharing" : ""
        if disconnected { indicator.stringValue = "Offline" }
        indicator.textColor = (speaking || disconnected) ? accent : sharing ? lapis : muted
        indicator.toolTip = watcher != nil ? "When you pause or share a caption, the agent you chose gets the labels and layout of everything drawn here, plus recent changes and newly shared final speech." : sharing ? "Connected agents can request marks and newly shared final speech." : "Connected agents can request marks. Captions stay out of the live tool."
        undoButton.isEnabled = ready && (active.canUndo || active.canRedo)
        undoButton.icon = active.canUndo || !active.canRedo ? "arrow.uturn.backward" : "arrow.uturn.forward"
        undoButton.toolTip = active.canUndo || !active.canRedo ? "Undo  ⌘Z. Right-click for Redo." : "Redo  ⇧⌘Z"
        undoButton.setAccessibilityLabel(undoButton.toolTip)
        let extra = extraTools.first { $0.0 == active.tool }
        toolMenuButton.icon = extra?.1 ?? "square.on.circle"
        toolMenuButton.toolTip = extra.map { $0.2 + "  " + $0.3.uppercased() } ?? "Highlight, shapes and text"
        toolMenuButton.setAccessibilityLabel(extra.map { $0.2 + ". Change tool" } ?? "Highlight, shapes and text")
        toolMenuButton.isEnabled = ready
        toolMenuButton.selected = !usingApp && !active.hand && extraTools.contains(where: { $0.0 == active.tool })
        for (key, button) in controls {
            button.isEnabled = ready
            button.selected = !usingApp && !active.hand && key == active.tool
        }
        styleButton.isEnabled = ready
        styleButton.tint = NSColor(hex: active.color)
        styleButton.weight = active.tool == .eraser ? -active.eraserRadius : active.width
        zoomButton.label = "\(Int(round(paper.zoom*100)))%"
        let eraser = active.tool == .eraser ? eraserSizes.first { $0.radius == active.eraserRadius }?.name : nil
        let feel = active.naturalInk ? "Natural" : "Uniform"
        styleButton.toolTip = "\(feel) pen  ·  \(Int(active.width)) pt  ·  Ink settings  I"
        let ink = zip(palette, ["Black", "Blue", "Red", "Green"]).first { $0.0 == active.color }?.1 ?? "Ink"
        styleButton.setAccessibilityLabel("\(ink) ink, \(Int(active.width)) pt. \(feel) pen. Ink settings, I.")
        if let eraser {
            styleButton.toolTip = "\(eraser) eraser  ·  Eraser settings  I"
            styleButton.setAccessibilityLabel("\(eraser) eraser. Eraser settings, I.")
        }
        help.stringValue = canvasLink?.proposal != nil ? "" : paper.hand ? "Drag the paper   ·   H or Esc for pen" :
            paper.tool == .eraser ? (paper.erasesWhole ? "Touch a mark to delete all of it" : "Drag to rub out ink") + "   ·   ⌘Z to bring it back" :
            paper.editing ? "Return for a new line   ·   “- ” for a list   ·   ⌘↩ or click away to place" :
            paper.tool == .grab ? (paper.selection.isEmpty ? "Click a mark, or drag across several   ·   Then ⌫ to delete" :
                "Drag to move   ·   ⌘D duplicate   ·   ⌫ delete   ·   1–4 color") :
            paper.tool == .marker ? "Drag to highlight   ·   P for pen" :
            paper.tool == .box ? "Drag to draw a box   ·   Double-click a box to label it" :
            paper.tool == .text ? "Click to type   ·   Click a label to edit it   ·   P for pen" :
            paper.hasInk ? "" : speaking ? "Captions are saved with this board." :
            canvasLink != nil ? "Draw anywhere. Your agent can sketch back in blue." :
            "Draw anywhere or press M to dictate."
        if let button = statusItem?.button {
            let icon = recording ? "record.circle.fill" : speaking ? "mic.fill" : "pencil.and.scribble"
            button.image = NSImage(systemSymbolName: icon, accessibilityDescription: "Grapho")
            button.contentTintColor = recording || speaking ? accent : nil
            button.toolTip = recording ? "Recording screen. Show controls." : speaking ? "Captions on. Show controls." : (quickKeyUnavailable ? "Show Grapho  ⌃⌥V" : "Grapho  ⌥Space")
        }
        refreshOverlay()
    }

    // The same controls move between the board and the floating screen panel.
    func mountDock(in host: NSView) {
        drawingDock.removeFromSuperview()
        // Its panel on Screen has a 10 pt margin. A wider shadow would be cut to a gray box.
        let floating = host.window is NSPanel
        let shadow = drawingDock.shadow!
        shadow.shadowBlurRadius = floating ? 8 : 18
        shadow.shadowOffset = NSSize(width: 0, height: floating ? -2 : -3)
        drawingDock.shadow = shadow
        host.addSubview(drawingDock)
        NSLayoutConstraint.activate([
            drawingDock.centerXAnchor.constraint(equalTo: host.centerXAnchor),
            drawingDock.centerYAnchor.constraint(equalTo: host.centerYAnchor)
        ])
    }

    /// Pressing the eraser again shows its choices.
    func press(_ tool: Tool) {
        if tool == .eraser, active.tool == .eraser, !usingApp, !active.hand { showStyle(from: controls[.eraser]) }
        else { choose(tool) }
    }
    func choose(_ tool: Tool) {
        if usingApp { interact() }
        active.commitText(); active.end(); active.stopTouch()
        paper.hand = false
        paper.tool = tool; overlay.tool = tool
        active.window?.invalidateCursorRects(for: active)
        refresh()
    }
    func chooseColor(_ index: Int) {
        guard palette.indices.contains(index) else { return }
        paper.color = palette[index]
        overlay.color = palette[index]
        active.restyle(color: palette[index])
        refresh()
    }
    func cycleWidth() {
        if active.tool == .eraser {
            let index = eraserSizes.firstIndex { $0.radius == active.eraserRadius } ?? 0
            chooseEraser((index+1) % eraserSizes.count)
            return
        }
        let w: CGFloat = paper.width == 3 ? 6 : (paper.width == 6 ? 2 : 3)
        paper.width = w; overlay.width = w
        active.restyle(width: w)
        refresh()
        note("Stroke width   \(Int(w)) pt")
    }
    func chooseEraser(_ index: Int) {
        let size = eraserSizes[index]
        paper.eraserRadius = size.radius; overlay.eraserRadius = size.radius
        refresh()
        note("\(size.name) eraser")
    }
    func chooseErasing(whole: Bool) {
        paper.erasesWhole = whole; overlay.erasesWhole = whole
        if !isTesting { UserDefaults.standard.set(whole, forKey: "EraseWholeMarks") }
        refresh()
    }
    func toggleHand() {
        guard !active.screen, !switching, !finishing else { return }
        paper.commitText(); paper.end()
        if paper.hand { choose(.pen) }
        else { paper.hand = true; refresh() }
    }
    func cancelOffer() {
        showOffer?.cancel(); hideOffer?.cancel()
        offerView?.isHidden = true
    }
    func offerScreen() {
        cancelOffer()
        guard overlayWindow == nil, !switching, !finishing, !isTesting, directory != nil else { return }
        let show = DispatchWorkItem { [weak self] in
            guard let self, self.window.isVisible, self.window.attachedSheet == nil,
                  self.overlayWindow == nil, !self.finishing, self.directory != nil,
                  self.canvasLink?.proposal == nil, !self.paper.editing else { return }
            self.offerView.isHidden = false
            let hide = DispatchWorkItem { [weak self] in self?.cancelOffer() }
            self.hideOffer = hide
            DispatchQueue.main.asyncAfter(deadline: .now()+6, execute: hide)
        }
        showOffer = show
        DispatchQueue.main.async(execute: show)
    }
    func toggleMic() {
        guard !micBusy, !finishing, !switching, directory != nil else { return }
        if testStop != nil { endTrial(); return }
        micBusy = true; refresh()
        Task {
            defer { micBusy = false; refresh() }
            do {
                if speaking {
                    speaking = false
                    try await mic.stop()
                    note("Captions off. Your words stay with this board.")
                } else {
                    note("Preparing on-device speech…")
                    try await mic.start { [weak self] in self?.time ?? 0 }
                    speaking = true
                    note("Captions on. Speak as you sketch.")
                }
            } catch is CancellationError { }
            catch { speaking = false; report(error.localizedDescription) }
        }
    }

    /// True only when every mark is confirmed on disk and none is in progress.
    var isSaved: Bool {
        guard let ledger, directory != nil, !disconnected, !finishing else { return false }
        return ledger.waiting == 0 && !active.isBusy && (paper.hasInk || paper.canUndo || paper.canRedo)
    }
    func refreshSaved() {
        let text = finishing ? "Saving…" : isSaved ? "Saved" : ""
        if savedLabel.stringValue != text { savedLabel.stringValue = text }
    }

    func showHistory() {
        guard directory != nil, !finishing, !switching else { return }
        paper.commitText(); paper.end()
        ledger?.submit(["action":"history"]) { [weak self] reply in
            guard let self, !finishing, overlayWindow == nil else { return }
            let menu = historyMenu(reply["boards"] as? [Message] ?? [])
            menu.popUp(positioning: nil, at: CGPoint(x: 0, y: historyButton.bounds.maxY+6), in: historyButton)
        }
    }
    func historyMenu(_ boards: [Message], now: Date = Date()) -> NSMenu {
        let menu = NSMenu(title: "History")
        menu.autoenablesItems = false
        func add(_ title: String, _ action: Selector, symbol: String? = nil, key: String = "") -> NSMenuItem {
            let item = menu.addItem(withTitle: title, action: action, keyEquivalent: key)
            item.target = self
            if let symbol { item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil) }
            return item
        }
        _ = add("New page", #selector(newBoard), symbol: "plus.square", key:"n")
        add("Copy for an agent", #selector(copyForAgent), symbol: "doc.on.doc", key: "\r").isEnabled = paper.hasInk || paper.canUndo
        _ = add("Rename page…", #selector(renamePage), symbol: "pencil")
        add("Delete page", #selector(deletePage), symbol: "trash").isEnabled = deletePageButton.isEnabled
        if let deletedPage {
            _ = add("Bring back “\(deletedPage.title)”", #selector(restorePage), symbol: "arrow.uturn.backward")
        }
        menu.addItem(.separator())
        if pageIDs.count > 1 {
            for index in pageIDs.indices {
                let item = add(pageTitle(index), #selector(selectPage(_:)))
                item.tag = index
                item.state = index == pageIndex ? .on : .off
                item.isEnabled = index != pageIndex
                if index != pageIndex, let saved = boards.first(where: { $0["id"] as? String == pageIDs[index] }) {
                    item.image = pageThumbnail(saved["paper"] as? String)
                }
            }
            menu.addItem(.separator())
        }
        if !boards.isEmpty {
            menu.addItem(NSMenuItem.sectionHeader(title: "Continue a saved board"))
            let format = DateFormatter()
            format.doesRelativeDateFormatting = true
            format.dateStyle = .medium; format.timeStyle = .short
            for board in boards {
                guard let id = board["id"] as? String, let time = board["saved"] as? Double else { continue }
                let date = format.string(from: Date(timeIntervalSince1970: time))
                let item = add((board["name"] as? String).map { "\($0)  ·  \(date)" } ?? date, #selector(openSaved(_:)))
                item.representedObject = id
                item.image = pageThumbnail(board["paper"] as? String)
            }
            menu.addItem(.separator())
        }
        _ = add("Show saved sketches", #selector(openFolder), symbol: "folder")
        return menu
    }
    @objc func newBoard() { replaceBoard(with: nil) }
    @objc func openSaved(_ item: NSMenuItem) { replaceBoard(with: item.representedObject as? String) }

    /// Save this board, then open another in the same window. If saving fails,
    /// this board stays, with its ink, and nothing else opens.
    func replaceBoard(with id: String?, page target: Int? = nil) {
        // A page still loading has not got its remembered deletions back yet.
        guard directory != nil, !finishing, !switching, !paper.restoring, !micBusy, overlayWindow == nil else { return }
        guard canvasLink?.proposal == nil, canvasLink?.draft == nil else {
            note("Keep or dismiss the blue suggestion before switching pages.")
            return
        }
        if let target, !pageIDs.indices.contains(target) || target == pageIndex { return }
        paper.commitText(); paper.end()
        leavingPageID = nil
        let leaving = paper.memory
        onOpen = { [weak self] in
            guard let self else { return }
            pageIDs[pageIndex] = leavingPageID
            pageRemovals[pageIndex] = leaving
            let earlier = target.flatMap { self.pageRemovals[$0] }
            if let target { pageIndex = target }
            else { pageIndex = pageIDs.count; pageIDs.append(id); pageNames.append(nil) }
            fillPage(id, earlier: earlier)
            // A new page is for drawing on.
            if id == nil, target == nil, [.grab, .eraser].contains(paper.tool) { choose(.pen) }
        }
        finish(copy:false)
    }
    /// Load the page just chosen into the board that was opened for it.
    func fillPage(_ id: String?, earlier: PageMemory?) {
        refresh()
        guard let id else {
            // An empty page has no folder that could keep its name.
            if let name = pageNames[pageIndex] { ledger?.submit(["action":"name","name":name]) }
            if let earlier { paper.remember(earlier) }
            return
        }
        paper.restoring = true
        ledger?.submit(["action":"resume","board":id]) { [weak self] result in
            guard let self else { return }
            cameBack(result["board"] as? String)
            if let name = result["name"] as? String { pageNames[pageIndex] = name }
            paper.restore(result["strokes"] as? [Message] ?? [])
            if let earlier { paper.remember(earlier) }
            refresh()
        }
    }

    /// A deleted drawing that is open again needs no way back, and no note that it's gone.
    func cameBack(_ id: String?) {
        guard let id, id == deletedPage?.id else { return }
        deletedPage = nil
        if hint.stringValue.hasSuffix(bringBackNote) { hint.stringValue = ""; hint.toolTip = nil }
    }

    @objc func copyForAgent() { copyOpenBoard() }
    /// Saves a separate copy for the agent. This board stays open and unchanged.
    func copyOpenBoard(to pasteboard: NSPasteboard = .general, then: (() -> Void)? = nil) {
        guard directory != nil, !finishing, !switching, let ledger else { return }
        guard !recording else { note("Stop recording before copying this board."); return }
        active.commitText(); active.end(); paper.flushView()
        ledger.submit(["action":"copy"]) { [weak self] reply in
            guard let self, let prompt = reply["prompt"] as? String else { return }
            lastHandoff = prompt
            syncMenu()
            note(copyHandoff(prompt, to: pasteboard) ? "Copied for your agent. This board stays open." :
                "Saved a copy, but couldn’t use the clipboard. Try Board → Copy last handoff.")
            then?()
        }
    }

    @objc func resume() {
        guard !paper.hasInk, !finishing, !paper.canUndo, !paper.canRedo, canvasLink?.proposal == nil, directory != nil else {
            note("Start with an empty board to continue a sketch.")
            return
        }
        paper.restoring = true
        ledger?.submit(["action":"resume"]) { [weak self] result in
            guard let self else { return }
            cameBack(result["board"] as? String)
            if let name = result["name"] as? String { pageNames[pageIndex] = name }
            paper.restore(result["strokes"] as? [Message] ?? [])
            refresh()
        }
    }

    // The handoff contains local paths. Do not send them through Universal Clipboard.
    @discardableResult
    func copyHandoff(_ prompt: String, to pasteboard: NSPasteboard = .general) -> Bool {
        guard !prompt.isEmpty else { return false }
        pasteboard.prepareForNewContents(with: .currentHostOnly)
        return pasteboard.setString(prompt, forType: .string)
    }

    @objc func copyPrevious() {
        guard let lastHandoff else { return }
        note(copyHandoff(lastHandoff) ? "Copied last handoff. Paste with ⌘V." : "Couldn’t copy. Open Saved Sketches.")
    }

    func showCopied() {
        guard let item = statusItem, let button = item.button else { return }
        copyNotice?.cancel()
        item.length = NSStatusItem.variableLength
        button.imagePosition = .imageLeading
        button.image = NSImage(systemSymbolName: "checkmark.circle.fill", accessibilityDescription: "Copied")
        button.title = " Copied · ⌘V"
        let remove = DispatchWorkItem { [weak self] in self?.clearCopied() }
        copyNotice = remove
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.5, execute: remove)
    }

    func clearCopied() {
        guard let remove = copyNotice else { return }
        remove.cancel()
        copyNotice = nil
        statusItem?.button?.title = ""
        statusItem?.button?.imagePosition = .imageOnly
        statusItem?.length = NSStatusItem.squareLength
        refresh()
    }

    func finish(copy: Bool, discard: Bool = false) {
        guard !finishing, !switching, let ledger else { return }
        // Keeps a name that is still being typed, on the page it is for.
        closeNaming()
        finishing = true
        endCollaboration()
        refresh()
        cancelOffer()
        overlay.stopTouch()
        active.commitText(); active.end()
        window.ignoresMouseEvents = true
        overlayWindow?.ignoresMouseEvents = true
        paper.flushView()
        refresh()
        Task {
            var failure: Error?
            let stopVoice = Task { try await self.mic.stop() }
            if overlayWindow != nil {
                do { try await returnToPaper() } catch { failure = error }
            }
            do { try await stopVoice.value } catch { failure = failure ?? error }
            if let error = failure {
                window.ignoresMouseEvents = false
                finishing = false; speaking = false; onOpen = nil; refresh()
                if quitting { quitting = false; NSApp.reply(toApplicationShouldTerminate: false) }
                report(error.localizedDescription)
                return
            }
            speaking = false
            // Seal the board before publishing. Subsequent ink must go to a new board.
            ledger.submit(["action": discard ? "discard" : "finish"]) { [weak self] reply in
                guard let self else { return }
                window.ignoresMouseEvents = false
                if !discard, let folder = reply["folder"] as? String { self.cleanup.saved(folder:folder) }
                var copyFailed = false
                if !discard, let prompt = reply["prompt"] as? String, !prompt.isEmpty {
                    lastHandoff = prompt
                    if copy {
                        if copyHandoff(prompt) { showCopied() }
                        else { copyFailed = true }
                    }
                }
                self.ledger = nil; directory = nil; paper.ledger = nil; overlay.ledger = nil
                if copyFailed {
                    let alert = NSAlert()
                    alert.messageText = "Saved, but couldn’t copy"
                    alert.informativeText = "Open Grapho again and choose Board → Copy last handoff."
                    alert.runModal()
                }
                if let warning = reply["warning"] as? String {
                    let alert = NSAlert()
                    alert.messageText = "Saved with a warning"
                    alert.informativeText = warning
                    alert.runModal()
                }
                if onOpen == nil || quitting { window.orderOut(nil) }
                if onOpen != nil {
                    if paper.hasInk, let folder = reply["folder"] as? String, !folder.isEmpty {
                        leavingPageID = URL(fileURLWithPath:folder).lastPathComponent
                    }
                } else {
                    pageIDs = [nil]; pageNames = [nil]; pageIndex = 0; pageRemovals = [:]; deletedPage = nil
                }
                paper.reset(); overlay.reset()
                hint.stringValue = ""; sharing = false; sharingEnabledAt = Int.max; finishing = false
                syncMenu()
                if quitting { NSApp.reply(toApplicationShouldTerminate: true) }
                else if onOpen != nil { startSession() }
                else { NSApp.hide(nil) }
            }
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if disconnected { NSApp.terminate(nil); return false }
        if sender === window { finish(copy: false); return false }
        return true
    }
    func windowDidResignKey(_ notification: Notification) {
        guard let w = notification.object as? NSWindow else { return }
        if w === paper.window {
            paper.grabbing = false; paper.releaseGrab(); paper.cancelInput()
        }
        if w === overlayWindow { overlay.cancelInput() }
    }
    func applicationWillResignActive(_ notification: Notification) {
        overlay.cancelInput()
        if overlayWindow != nil, !usingApp && !switching && !finishing {
            interact()
        }
    }
    func applicationWillHide(_ notification: Notification) {
        overlay.stopTouch()
    }
    func applicationWillTerminate(_ notification: Notification) {
        overlay.stopTouch()
        endCollaboration()
        if let quickKey { UnregisterEventHotKey(quickKey) }
        if let hotKey { UnregisterEventHotKey(hotKey) }
    }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard ledger != nil else { return .terminateNow }
        if switching { return .terminateCancel }
        quitting = true
        finish(copy: false)
        return .terminateLater
    }
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        reopen()
        return true
    }
    @objc func reopen() {
        guard !finishing else { return }
        if ledger == nil && !disconnected { startSession() }
        NSApp.unhide(nil)
        NSApp.activate(ignoringOtherApps: true)
        if let overlayWindow {
            if usingApp { interact() }
            controlsWindow?.orderFrontRegardless()
            overlayWindow.makeKeyAndOrderFront(nil)
        }
        else { window.makeKeyAndOrderFront(nil) }
        refresh()
    }
}
