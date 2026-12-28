import AppKit

// The renderer owns a watcher only after an explicit, per-board choice.
// Switching surface invalidates the socket token, including during startup.
@MainActor
final class FollowSession {
    let provider: String
    let process = Process()
    let token: String
    let wasSharing: Bool
    let openedLink: Bool
    var ready = false

    init(provider: String, token: String, sharing: Bool, openedLink: Bool) {
        self.provider = provider
        self.token = token
        self.wasSharing = sharing
        self.openedLink = openedLink
    }
}

extension SketchApp {
    func liveAgentMenu() -> NSMenu {
        let menu = NSMenu(title: "Live agent")
        if let watcher {
            let item = menu.addItem(withTitle: "Stop \(watcher.provider)", action: #selector(toggleCollaboration), keyEquivalent: "")
            item.target = self
        } else {
            for provider in ["Codex", "Claude"] {
                let item = menu.addItem(withTitle: "Follow with \(provider)…", action: #selector(offerFollow(_:)), keyEquivalent: "")
                item.target = self
                item.representedObject = provider
            }
        }
        menu.addItem(.separator())
        let direct = menu.addItem(withTitle: "Agents draw directly", action: #selector(toggleDirectInk), keyEquivalent: "")
        direct.target = self
        direct.state = drawsDirectly ? .on : .off
        direct.toolTip = "When off, agents can only suggest marks for you to keep or dismiss."
        if overlayWindow != nil && canvasLink != nil {
            let names = menu.addItem(withTitle:circleLookup.enabled ? "Share circled controls" : "Identify circled controls…",
                                     action:#selector(toggleControlNames),keyEquivalent:"")
            names.target = self
            names.state = circleLookup.enabled ? .on : .off
            names.toolTip = "Share the app and label of a button or link you circle this session."
        }
        return menu
    }

    func syncAgentMenus() {
        syncMenu()
        canvasButton?.menu = liveAgentMenu()
        screenCollaboration?.menu = liveAgentMenu()
    }

    @objc func offerFollow(_ sender: NSMenuItem) {
        guard let provider = sender.representedObject as? String,
              ["Codex","Claude"].contains(provider), watcher == nil,
              let directory, !finishing, !switching, !disconnected else { return }
        guard canvasLink?.proposal == nil, canvasLink?.draft == nil else {
            note("Finish reviewing the current suggestion first.")
            return
        }
        active.stopTouch()
        let sheet = active
        let alert = NSAlert()
        alert.messageText = "Let \(provider) follow this board?"
        alert.informativeText = """
        Co-draw and caption sharing will turn on. When you pause after drawing or typing, the labels and layout of everything drawn on this surface, even out of view, go to \(provider), with your recent changes and laser positions. It may treat words you type on the board as a request. Each new caption, including ordinary conversation, can go too, with the same board and earlier shared captions. This uses your signed-in CLI and plan.

        \(circleLookup.enabled ? "The app and label of each control you circle can go too. " : "")Grapho keeps audio and screen pixels on this Mac. \(speaking ? "Dictation is already on." : "Choose Dictate when you’re ready.") Stop from the \(provider) button or switch surfaces.
        """
        alert.addButton(withTitle: "Start following")
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        alert.beginSheetModal(for:overlayWindow ?? window) { [weak self] result in
            guard result == .alertFirstButtonReturn, let self,
                  self.active === sheet, self.directory == directory, !self.finishing, !self.switching,
                  !self.disconnected, self.watcher == nil else { return }
            self.startFollowing(provider)
        }
    }

    func startFollowing(_ provider: String) {
        guard ["Codex","Claude"].contains(provider), watcher == nil,
              canvasLink?.proposal == nil, canvasLink?.draft == nil else { return }
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let paths = ["/opt/homebrew/bin","/usr/local/bin",home+"/.local/bin",home+"/.claude/local","/usr/bin","/bin","/usr/sbin","/sbin"]
        let agent = provider.lowercased()
        guard paths.contains(where: {FileManager.default.isExecutableFile(atPath:$0+"/"+agent)}) else {
            report("Install and sign in to the \(provider) CLI on this Mac before following a board.")
            return
        }
        let openedLink = canvasLink == nil
        if openedLink { enableSuggestions() }
        guard let link = canvasLink else { return }
        let follow = FollowSession(provider:provider,token:link.token,sharing:sharing,openedLink:openedLink)
        let child = follow.process
        child.executableURL = Bundle.main.resourceURL!.appendingPathComponent("voice-sketch-mac")
        child.arguments = ["pair",agent,"--follow"]
        child.currentDirectoryURL = FileManager.default.temporaryDirectory
        var environment = ProcessInfo.processInfo.environment
        environment["PATH"] = paths.joined(separator:":")
        environment["GRAPHO_WATCH_TOKEN"] = follow.token
        child.environment = environment
        let pipe = Pipe()
        child.standardInput = FileHandle.nullDevice
        child.standardOutput = pipe
        child.standardError = FileHandle.nullDevice
        child.terminationHandler = { [weak self, weak follow] process in
            let failed = process.terminationStatus != 0
            Task { @MainActor in
                guard let self, let follow, self.watcher === follow else { return }
                self.detachWatcher()
                self.refresh()
                if failed { self.report("\(provider) stopped following. Check CLI sign-in, then reconnect from Co-draw.") }
            }
        }
        do { try child.run() }
        catch {
            if openedLink && canvasLink === link {
                endCollaboration()
                refresh()
            }
            report("Couldn’t start \(provider) on this Mac.")
            return
        }
        watcher = follow
        syncAgentMenus()
        refresh()
        note("Connecting to \(provider)…")
        Task { [weak self, weak follow] in
            do {
                for try await line in pipe.fileHandleForReading.bytes.lines {
                    guard let self, let follow, self.watcher === follow, self.canvasLink?.token == follow.token else { return }
                    if let reason = Self.followNote(line) {
                        self.followSays(reason)
                    } else if !follow.ready, line == "watching" {
                        follow.ready = true
                        if !self.sharing {
                            self.sharing = true
                            self.sharingEnabledAt = self.time
                        }
                        self.syncAgentMenus()
                        self.refresh()
                        self.note(self.speaking ? "\(provider) is following." : "\(provider) is following your drawing. Choose Dictate to talk.",delay:7)
                    }
                }
            } catch {
                guard let self, let follow, self.watcher === follow else {return}
                self.detachWatcher()
                self.refresh()
            }
        }
    }

    static func followNote(_ line: String) -> String? {
        switch line {
        case "needs-circle": "Circle something first, then ask again."
        case "retry-drawing": "Try a simpler drawing or choose a clear space."
        case "after-review": "Keep or dismiss this suggestion. Your request is next."
        case "still-saving": "Still saving your last changes. Your request goes right after."
        case "nothing-drawn": "Nothing drawn for that label. If you asked for something, type it again as a new label."
        case "nothing-to-draw": "No drawing for that one. Ask again if you wanted something."
        case "repeat-request": "That request didn’t go through. Ask again when you’re ready."
        case "type-again": "That request didn’t go through. Type it again as a new label."
        case "circle-then-type": "Circle something first, then type your request again as a new label."
        default: nil
        }
    }

    // Paper is hidden while drawing on screen, and its notes with it. Show the
    // same words above the floating toolbar, where clicks pass through them.
    func followSays(_ text: String) {
        clearFollowNote()
        note(text,delay:7)
        followMessage = text
        let id = UUID()
        followNoteID = id
        DispatchQueue.main.asyncAfter(deadline:.now()+7) { [weak self] in
            if self?.followNoteID == id { self?.clearFollowNote() }
        }
        guard overlayWindow != nil, let dock = controlsWindow else { return }
        let label = tray([caption(text,color:graphite)])
        let size = label.fittingSize
        let panel = NSPanel(contentRect:NSRect(x:0,y:0,width:size.width+24,height:size.height+24),
                            styleMask:[.borderless,.nonactivatingPanel],backing:.buffered,defer:false)
        panel.isReleasedWhenClosed = false
        panel.backgroundColor = .clear; panel.isOpaque = false; panel.hasShadow = false
        panel.hidesOnDeactivate = false; panel.level = .statusBar
        panel.ignoresMouseEvents = true
        panel.collectionBehavior = dock.collectionBehavior
        let host = panel.contentView!
        host.addSubview(label)
        NSLayoutConstraint.activate([label.centerXAnchor.constraint(equalTo:host.centerXAnchor),
                                     label.centerYAnchor.constraint(equalTo:host.centerYAnchor)])
        // Stay clear of Keep and Dismiss.
        var taken = dock.frame
        if canvasLink?.proposal != nil, let review = screenReviewPanel { taken = taken.union(review.frame) }
        var y = taken.maxY
        if let visible = overlayWindow?.screen?.visibleFrame, y + panel.frame.height > visible.maxY {
            y = taken.minY - panel.frame.height
        }
        panel.setFrameOrigin(CGPoint(x:taken.midX - panel.frame.width/2,y:y))
        followNotice = panel
        if !isTesting { panel.orderFrontRegardless() }
    }

    func clearFollowNote() {
        if let text = followMessage, hint.stringValue == text {
            hint.stringValue = ""
            hint.toolTip = nil
        }
        followMessage = nil
        followNoteID = nil
        followNotice?.orderOut(nil)
        followNotice = nil
    }

    // The CLI observes socket closure or the rotated board token, cancels
    // outstanding work and reaps only its private child process.
    func detachWatcher() {
        clearFollowNote()
        guard let follow = watcher else { return }
        watcher = nil
        circleLookup.enabled = false
        // A pre-existing Co-draw session belongs to the user. Tear down only
        // a link this watcher created, and never an unrelated replacement.
        if canvasLink?.token == follow.token {
            if follow.openedLink {
                canvasLink?.stop()
                canvasLink = nil
            } else {
                // Revoke the CLI's board token without disabling local Co-draw.
                canvasLink?.invalidateRequests()
            }
        }
        if !follow.wasSharing {
            sharing = false
            sharingEnabledAt = Int.max
        }
        syncAgentMenus()
    }

    func configureCoDraw(_ button: Control?) {
        guard let button else {return}
        button.selected = canvasLink != nil
        if let watcher {
            button.label = watcher.provider
            button.icon = watcher.ready ? "stop.circle" : "ellipsis"
            button.toolTip = "Stop \(watcher.provider) from following this surface"
        } else {
            button.label = canvasLink == nil ? "Co-draw" : "Co-draw on"
            button.icon = "person.2"
            button.toolTip = (canvasLink == nil ? "Co-draw is paused. Click to let agents draw here." : "Co-draw. Agents can draw here. Click to pause and dismiss suggestions.") + " Right-click to follow with Codex or Claude."
        }
        if circleLookup.enabled && button === screenCollaboration {
            if watcher == nil { button.icon = "scope" }
            button.toolTip = "Sharing circled controls. Right-click to stop. " + (button.toolTip ?? "")
        }
        button.setAccessibilityLabel(button.toolTip)
    }
}
