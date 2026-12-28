import AppKit

extension SketchApp {
    func showScreen(maximumDockWidth: CGFloat = .greatestFiniteMagnitude) {
        guard !finishing, !switching, overlayWindow == nil, let display = window.screen ?? NSScreen.main else { return }
        cancelOffer()
        closeNaming()
        paper.releaseGrab(); paper.grabbing = false; paper.hand = false
        paper.commitText(); paper.end(); paper.flushView()
        overlay.tool = paper.tool
        overlay.color = paper.color
        overlay.width = paper.width
        overlay.assist = paper.assist
        overlay.eraserRadius = paper.eraserRadius
        let stage = OverlayWindow(contentRect: display.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        stage.delegate = self
        stage.isOpaque = false; stage.backgroundColor = .clear
        stage.level = .floating
        stage.hasShadow = false
        stage.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        stage.contentView = overlay
        stage.isReleasedWhenClosed = false
        overlayWindow = stage
        detachWatcher()
        canvasLink?.changeSurface(toScreen: true)
        let back = Control("doc", "Paper", help: "Return to paper and stop recording  S or Esc", style: .tool, size: 84) { [weak self] in self?.back() }
        let cursor = Control("cursorarrow", "Use app", help: "Use the app underneath  Space", style: .tool, size: 99) { [weak self] in self?.interact() }
        let record = Control("record.circle", "Record", help: "Record this display without sound", style: .record, size: 124) { [weak self] in self?.toggleScreenRecording() }
        overlayBack = back
        interactButton = cursor
        overlayRecord = record
        drawingDock.removeFromSuperview()
        let coDraw = Control("person.2", "Co-draw", help: "Co-draw on this display", style: .tool, size: 123) { [weak self] in
            self?.toggleCollaboration()
        }
        let dismiss = Control("xmark", "Dismiss", help: "Dismiss the blue suggestion  Esc", style: .tool, size: 110) { [weak self] in
            self?.reviewSuggestion(keep:false)
        }
        let keep = Control("checkmark", "Keep", help: "Keep the blue suggestion  Return", style: .voice, size: 87) { [weak self] in
            self?.reviewSuggestion(keep:true)
        }
        let review = tray([dismiss, keep], dark:true)
        review.isHidden = true
        coDraw.compact = true
        screenCollaboration = coDraw
        coDraw.menu = liveAgentMenu()
        syncMenu()
        screenReview = review
        let leading: [NSView] = [back, cursor, coDraw, divider(dark: true)]
        let trailing = [divider(dark: true), record]
        screenExtras = leading + trailing
        for (index, item) in leading.enumerated() { drawingDock.insertArrangedSubview(item, at: index) }
        trailing.forEach { drawingDock.addArrangedSubview($0) }

        let visible = display.visibleFrame
        // Reserve the timer and sharing labels up front so clicks stay put.
        let available = min(visible.width, maximumDockWidth)
        for button in [back, coDraw, cursor, shareButton!, record, micButton!] {
            if drawingDock.fittingSize.width + 20 <= available { break }
            button.compact = true
        }
        // A very narrow display also gives up its dividers, then some space.
        if drawingDock.fittingSize.width + 20 > available {
            for rule in drawingDock.arrangedSubviews where !(rule is Control) { rule.isHidden = true }
        }
        while drawingDock.spacing > 2, drawingDock.fittingSize.width + 20 > available { drawingDock.spacing -= 1 }
        let size = drawingDock.fittingSize
        let box = NSRect(x: floor(visible.midX - size.width/2 - 10), y: visible.minY + 13,
                         width: size.width + 20, height: size.height + 20)
        let panel = NSPanel(contentRect: box, styleMask: [.borderless, .nonactivatingPanel],
                            backing: .buffered, defer: false)
        panel.isFloatingPanel = true; panel.isReleasedWhenClosed = false
        panel.level = .statusBar; panel.hidesOnDeactivate = false
        panel.backgroundColor = .clear; panel.isOpaque = false; panel.hasShadow = false
        panel.isMovableByWindowBackground = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        mountDock(in: panel.contentView!)
        controlsWindow = panel
        panel.delegate = self

        // A reply must never move a mic or record button under an incoming click.
        let choice = NSPanel(contentRect: NSRect(origin:.zero, size:review.fittingSize),
                             styleMask:[.borderless, .nonactivatingPanel], backing:.buffered, defer:false)
        choice.isFloatingPanel = true
        choice.isReleasedWhenClosed = false
        choice.backgroundColor = .clear; choice.isOpaque = false; choice.hasShadow = false
        choice.hidesOnDeactivate = false; choice.level = .statusBar
        choice.collectionBehavior = panel.collectionBehavior
        let host = choice.contentView!
        host.addSubview(review)
        NSLayoutConstraint.activate([review.centerXAnchor.constraint(equalTo:host.centerXAnchor),
                                     review.centerYAnchor.constraint(equalTo:host.centerYAnchor)])
        screenReviewPanel = choice
        positionReview()
        if !isTesting {
            NSApp.activate(ignoringOtherApps: true)
            window.orderOut(nil)
            stage.makeKeyAndOrderFront(nil); stage.makeFirstResponder(overlay)
            panel.orderFrontRegardless()
        }
        refresh()
    }

    // The floating dock belongs to the display being annotated, including
    // when dragged across a monitor boundary.
    func windowDidMove(_ notification: Notification) {
        guard let panel = controlsWindow, notification.object as? NSWindow === panel,
              let visible = overlayWindow?.screen?.visibleFrame else { return }
        let frame = panel.frame
        let origin = CGPoint(x: max(visible.minX, min(frame.minX, visible.maxX - frame.width)),
                             y: max(visible.minY, min(frame.minY, visible.maxY - frame.height)))
        if abs(frame.minX - origin.x) >= 1 || abs(frame.minY - origin.y) >= 1 {
            panel.setFrameOrigin(origin)
        }
        positionReview()
    }

    func positionReview() {
        guard let dock = controlsWindow, let panel = screenReviewPanel,
              let visible = overlayWindow?.screen?.visibleFrame ?? NSScreen.main?.visibleFrame else { return }
        let w = panel.frame.width, h = panel.frame.height
        var y = dock.frame.maxY
        if y + h > visible.maxY { y = dock.frame.minY - h }
        panel.setFrameOrigin(CGPoint(x:dock.frame.midX - w/2, y:y))
    }

    func refreshOverlay() {
        guard controlsWindow != nil, let record = overlayRecord else { return }
        interactButton?.selected = usingApp
        interactButton?.label = usingApp ? "Draw" : "Use app"
        interactButton?.icon = usingApp ? "pencil" : "cursorarrow"
        let hint = usingApp ? "Resume drawing over the app" : "Use the app underneath  Space"
        interactButton?.toolTip = hint
        interactButton?.setAccessibilityLabel(hint)
        record.isEnabled = !switching && !finishing && (!usingApp || recording)
        record.selected = recording
        record.icon = recording ? "stop.fill" : "record.circle"
        let display = overlayWindow?.screen?.localizedName ?? "the drawing display"
        record.toolTip = recording ? "Stop and finalize this recording" : "Record \(display) without sound"
        record.setAccessibilityLabel(record.toolTip)
        updateRecordLabel()
        let reviewing = canvasLink?.proposal != nil
        configureCoDraw(screenCollaboration)
        screenCollaboration?.isEnabled = !switching && !finishing
        if let choice = screenReviewPanel, screenReview?.isHidden == reviewing {
            screenReview?.isHidden = !reviewing
            if reviewing {
                positionReview()
                if !isTesting { choice.orderFrontRegardless() }
            } else { choice.orderOut(nil) }
        }
        for button in [interactButton, overlayBack] { button?.isEnabled = !switching && !finishing }
    }

    func interact() {
        guard let stage = overlayWindow, !switching, !finishing else { return }
        overlay.stopTouch()
        overlay.commitText()
        overlay.end()
        // Click through the glass. Leave the ink and its undo history intact.
        // Asking about a circle often means switching to the agent's app first,
        // so a name already found stays with its circle.
        usingApp.toggle()
        stage.ignoresMouseEvents = usingApp
        if !isTesting && !usingApp {
            NSApp.activate(ignoringOtherApps: true)
            stage.makeKeyAndOrderFront(nil)
            stage.makeFirstResponder(overlay)
        }
        if !isTesting { controlsWindow?.orderFrontRegardless() }
        refresh()
    }

    func updateRecordLabel() {
        overlayRecord?.label = switching ? "Please wait" : recording ? "Stop  " + Self.elapsed(time - clipStart) : "Record"
    }

    static func elapsed(_ ms: Int) -> String {
        let seconds = max(0, ms / 1000)
        return String(format: "%02d:%02d", seconds / 60, seconds % 60)
    }

    func startScreen() async throws {
        guard let directory, let target = overlayWindow?.screen, controlsWindow?.screen == target,
              let number = target.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber
        else { throw fail("Choose an available display and try again.") }
        recordingNumber += 1
        let file = String(format: "screen-%02d.mp4", recordingNumber)
        let display = number.uint32Value
        try await capture.start(display: display, url: directory.appendingPathComponent(file), compact: compactVideo)
        cleanup.recordingStarted(file)
        clipStart = time
        recording = true
        ledger?.submit(["surface":"screen","action":"record","output":"Display \(display)","clip":file,"ms":clipStart])
        let clock = Timer(timeInterval: 0.25, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.updateRecordLabel() }
        }
        recordClock = clock
        RunLoop.main.add(clock, forMode: .common)
    }
    func toggleScreenRecording() {
        guard !switching, !finishing, directory != nil else { return }
        if testStop != nil { endTrial(); return }
        switching = true
        refresh()
        Task {
            defer { switching = false; refresh() }
            do {
                if recording { try await stopScreen() }
                else { try await startScreen() }
            } catch {
                closeOverlay()
                report(error.localizedDescription)
            }
        }
    }

    func stopScreen() async throws {
        recordClock?.invalidate(); recordClock = nil
        cancelTrialDeadline()
        guard recording else { return }
        let stamp = time
        recording = false
        defer { ledger?.submit(["surface":"screen","action":"stop","ms":stamp]) }
        try await capture.stop()
    }
    func interrupted(_ reason: String) {
        let timed = testStop != nil
        cancelTrialDeadline()
        recordClock?.invalidate(); recordClock = nil
        if timed && speaking { toggleMic() }
        if recording { ledger?.submit(["surface":"screen","action":"stop","ms":time]) }
        recording = false
        closeOverlay()
        report(reason)
    }
    func closeOverlay() {
        circleLookup.enabled = false
        overlay.stopTouch()
        overlay.commitText()
        detachWatcher()
        canvasLink?.changeSurface(toScreen: false)
        if overlay.canUndo || overlay.canRedo { overlay.edit("clear", reason: "return") }
        overlayWindow?.orderOut(nil)
        screenReviewPanel?.orderOut(nil)
        screenReviewPanel = nil
        controlsWindow?.orderOut(nil)
        drawingDock.removeFromSuperview()
        for item in screenExtras {
            drawingDock.removeArrangedSubview(item)
            item.removeFromSuperview()
        }
        screenExtras.removeAll()
        drawingDock.spacing = dockSpacing
        drawingDock.arrangedSubviews.forEach { $0.isHidden = false }
        shareButton.compact = true
        micButton.compact = false
        screenCollaboration = nil; screenReview = nil
        mountDock(in: dockSlot)
        controlsWindow = nil; overlayWindow = nil
        syncAgentMenus()
        usingApp = false
        overlayRecord = nil; interactButton = nil; overlayBack = nil
        if !isTesting {
            NSApp.activate(ignoringOtherApps: true)
            window.makeKeyAndOrderFront(nil)
        }
        refresh()
    }
    func returnToPaper() async throws {
        defer { closeOverlay() }
        try await stopScreen()
    }
    func back() {
        guard !switching, !finishing else { return }
        if testStop != nil { endTrial(); return }
        switching = true; refresh()
        Task {
            defer { switching = false; refresh() }
            do { try await returnToPaper() }
            catch { report(error.localizedDescription) }
        }
    }
}
