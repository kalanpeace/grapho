import AppKit
import Carbon.HIToolbox

let bringBackNote = "Click the page name to bring it back."
let clearedNote = "Cleared. ⌘Z brings it back. Agents can still find it in the history."

extension SketchApp {
    func makeMenus() {
        let main = NSMenu()
        let appItem = main.addItem(withTitle: "Grapho", action: nil, keyEquivalent: "")
        let appMenu = NSMenu(title: "Grapho")
        appMenu.addItem(withTitle: "Show Grapho", action: #selector(reopen), keyEquivalent: "n").target = self
        appMenu.addItem(withTitle: "Capture permissions…", action: #selector(requestPermissions), keyEquivalent: "").target = self
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Hide Grapho", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(withTitle: "Quit Grapho", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        let editItem = main.addItem(withTitle: "Edit", action: nil, keyEquivalent: "")
        let edit = NSMenu(title: "Edit")
        for (name,action,key) in [("Undo","undo:","z"),("Redo","redo:","Z"),("Cut","cut:","x"),
                                  ("Copy","copy:","c"),("Paste","paste:","v"),("Select All","selectAll:","a")] {
            edit.addItem(withTitle: name, action: NSSelectorFromString(action), keyEquivalent: key)
        }
        edit.addItem(.separator())
        edit.addItem(withTitle: "Delete selection", action: #selector(deleteMarks), keyEquivalent: "").target = self
        edit.addItem(withTitle: "Clear page  ·  ⌘⌫", action: #selector(clearPaper), keyEquivalent: "").target = self
        editItem.submenu = edit
        let boardItem = main.addItem(withTitle: "Board", action: nil, keyEquivalent: "")
        boardItem.submenu = options()
        NSApp.mainMenu = main
    }

    func options() -> NSMenu {
        let menu = NSMenu(title: "Board")
        func choice(_ title: String, _ action: Selector, _ key: String = "", in parent: NSMenu) -> NSMenuItem {
            let item = parent.addItem(withTitle: title, action: action, keyEquivalent: key)
            item.target = self
            return item
        }
        func group(_ title: String, symbol: String) -> NSMenu {
            let entry = menu.addItem(withTitle: title, action: nil, keyEquivalent: "")
            entry.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
            let children = NSMenu(title: title)
            entry.submenu = children
            return children
        }

        _ = choice("New page", #selector(newBoard), "n", in: menu)
        _ = choice("Rename page…", #selector(renamePage), in: menu)
        _ = choice("Delete page", #selector(deletePage), in: menu)
        _ = choice("Previous page", #selector(previousPage), "[", in: menu)
        _ = choice("Next page", #selector(nextPage), "]", in: menu)
        _ = choice("Finish & copy", #selector(finishAndCopy), in: menu)
        choice("Continue last sketch", #selector(resume), in: menu).image =
            NSImage(systemSymbolName: "arrow.counterclockwise", accessibilityDescription: nil)
        choice("Show saved sketches", #selector(openFolder), "o", in: menu).image =
            NSImage(systemSymbolName: "folder", accessibilityDescription: nil)
        if lastHandoff != nil {
            choice("Copy last handoff", #selector(copyPrevious), in: menu).image =
                NSImage(systemSymbolName: "doc.on.doc", accessibilityDescription: nil)
        }
        menu.addItem(.separator())
        let drawing = group("Drawing", symbol: "pencil")
        _ = choice("Fit drawing in view", #selector(fitDrawing), "9", in: drawing)
        _ = choice("Copy as image", #selector(copyAsImage), "C", in: drawing)
        _ = choice("Pan with hand tool  ·  H", #selector(useHand), in: drawing)
        choice("Straighten boxes", #selector(toggleAssist), in: drawing).state = paper.assist ? .on : .off
        let recording = group("Recording", symbol: "record.circle")
        choice("Compact video", #selector(toggleCompact), in: recording).state = compactVideo ? .on : .off
        choice("Trash new videos after 7 days…", #selector(toggleRecordingCleanup), in: recording).state = cleanup.enabled ? .on : .off
        recording.addItem(.separator())
        _ = choice("Check permissions", #selector(checkPermissions), in: recording)
        _ = choice("3-minute test…", #selector(offerTrial), in: recording)
        let live = liveAgentMenu()
        let entry = menu.addItem(withTitle: live.title, action: nil, keyEquivalent: "")
        entry.image = NSImage(systemSymbolName:"person.2",accessibilityDescription:nil)
        entry.submenu = live
        live.addItem(.separator())
        choice("Share new captions with agents", #selector(toggleSharing), in: live).state = sharing ? .on : .off
        choice("Keyboard shortcuts", #selector(keyHelp), "/", in: menu).image =
            NSImage(systemSymbolName: "keyboard", accessibilityDescription: nil)
        menu.addItem(.separator())
        _ = choice("Clear page  ·  ⌘⌫", #selector(clearPaper), in: menu)
        _ = choice("Discard board…", #selector(discardBoard), in: menu)
        return menu
    }
    func syncMenu() {
        NSApp.mainMenu?.item(withTitle: "Board")?.submenu = options()
    }
    @objc private func useHand() { toggleHand() }
    func showStyle(from button: NSView? = nil) {
        guard styleButton.isEnabled, !active.isBusy else { return }
        if inkPopover.isShown { inkPopover.performClose(nil); return }
        active.stopTouch()
        inkPopover.behavior = .transient
        inkPopover.delegate = self
        // Its hint would show in pieces around the panel.
        help.isHidden = true
        inkPopover.animates = false
        inkPopover.contentViewController = InkPanel(self)
        inkPopover.show(relativeTo: (button ?? styleButton).bounds, of: button ?? styleButton, preferredEdge: .maxY)
    }
    @objc func toggleAssist(_ item: NSMenuItem) {
        paper.assist.toggle()
        overlay.assist = paper.assist
        item.state = paper.assist ? .on : .off
        syncMenu()
    }
    @objc func toggleSharing(_ item: NSMenuItem) {
        if watcher != nil {
            detachWatcher()
            sharing = false
            sharingEnabledAt = Int.max
            syncMenu()
            refresh()
            note("Live agent and caption sharing off.")
            return
        }
        sharing.toggle()
        sharingEnabledAt = sharing ? time : Int.max
        syncMenu()
        refresh()
        item.state = sharing ? .on : .off
        note(sharing ? "New final captions are available to connected agents." : "New captions stay out of the live tool.")
    }
    @objc func checkPermissions() { showAccess() }
    @objc func keyHelp() {
        active.stopTouch()
        showShortcuts()
    }
    @objc func openFolder() {
        guard let root = directory?.deletingLastPathComponent() else { return }
        NSWorkspace.shared.open(root)
    }
    func confirm(_ message: String, label: String, onAccept: @escaping () -> Void) {
        let alert = NSAlert()
        alert.messageText = message
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: label)
        alert.beginSheetModal(for: window) { reply in
            if reply == .alertSecondButtonReturn { onAccept() }
        }
    }
    @objc func clearPaper() {
        guard directory != nil, !finishing, !switching, !disconnected else { return }
        active.commitText(); active.end()
        guard !active.inventory.isEmpty else { note("Nothing to clear."); return }
        guard canvasLink?.proposal == nil else {
            note("Keep or dismiss the blue suggestion before clearing.")
            return
        }
        if active.clearAll() { note(clearedNote) }
    }
    @objc func deleteMarks() {
        guard directory != nil, !finishing, !switching, !active.editing else { return }
        if active.selection.isEmpty { note((active.tool == .grab ? "Click a mark to choose it" : "Press V and choose what to delete")+". ⌘⌫ clears the page.") }
        else { active.deleteSelection() }
    }
    @objc func discardBoard() {
        guard overlayWindow == nil, !finishing else { return }
        confirm("Discard this unsaved board and any recordings?", label: "Discard") { self.finish(copy: false, discard: true) }
    }
    func handle(_ event: NSEvent) -> Bool {
        // Letters belong to the name being typed, not to the tools.
        if namePopover.isShown { return false }
        // The parent window can still receive keys with an anchored popover.
        // Escape must never dismiss an agent idea or leave Screen behind it.
        if inkPopover.isShown {
            let toggle = (active.tool == .eraser ? ["i","e"] : ["i"]).contains(event.charactersIgnoringModifiers?.lowercased()) &&
                event.modifierFlags.intersection([.command,.control,.option]).isEmpty
            if event.keyCode == 53 || toggle {
                if !event.isARepeat { inkPopover.performClose(nil) }
                return true
            }
            // The eraser's choices name this shortcut beside Clear page.
            if active.tool == .eraser, event.keyCode == 51 || event.keyCode == 117,
               event.modifierFlags.intersection([.command,.control,.option]) == .command {
                if !event.isARepeat { inkPopover.performClose(nil); clearPaper() }
                return true
            }
            return false
        }
        // Place the label. Never finish the board from the text editor.
        if active.editing, event.window === active.window, event.keyCode == 36 || event.keyCode == 76,
           event.modifierFlags.contains(.command) {
            active.commitText()
            return true
        }
        guard directory != nil, !finishing, !switching, active.window?.attachedSheet == nil,
              !active.editing, event.window === active.window || event.window === controlsWindow else { return false }
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let key = event.charactersIgnoringModifiers?.lowercased() ?? ""
        if usingApp {
            // A click-through window can remain key until the next app gets focus.
            // Do not start the microphone or finish a sketch as the user types.
            if event.keyCode == 53 && !event.isARepeat {
                if canvasLink?.proposal != nil { reviewSuggestion(keep:false) } else { back() }
                return true
            }
            return false
        }
        let deleting = event.keyCode == 51 || event.keyCode == 117
        if flags.contains(.command) {
            if deleting {
                if event.isARepeat { return true }
                if active.selection.isEmpty { clearPaper() } else { deleteMarks() }
                return true
            }
            switch key {
            case "z": active.edit(flags.contains(.shift) ? "redo" : "undo")
            case "0": if !active.screen { paper.home() }
            case "+", "=": if !active.screen { paper.zoom(by: zoomStep) }
            case "-", "_": if !active.screen { paper.zoom(by: 1/zoomStep) }
            case "9": if !active.screen { paper.fit() }
            case "a": guard active.hasInk else { return false }; selectAllMarks()
            case "d": if !event.isARepeat { active.duplicateSelection() }
            case "c":
                guard flags.contains(.shift) || !active.selection.isEmpty else { return false }
                if !event.isARepeat { copyAsImage() }
            case "\r": copyForAgent()
            case "n": if !event.isARepeat { newBoard() }
            case "[": if !event.isARepeat { previousPage() }
            case "]": if !event.isARepeat { nextPage() }
            case "w": if active.screen { back() } else { finish(copy: false) }
            default: return false
            }
            return true
        }
        if flags.contains(.control) || flags.contains(.option) { return false }
        if !active.selection.isEmpty {
            let far: CGFloat = flags.contains(.shift) ? 10 : 1
            switch event.keyCode {
            case 123: active.nudge(-far, 0); return true
            case 124: active.nudge(far, 0); return true
            case 125: active.nudge(0, far); return true
            case 126: active.nudge(0, -far); return true
            default: break
            }
        }
        if event.isARepeat { return true }
        if deleting { deleteMarks(); return true }
        if active.screen, canvasLink?.proposal != nil, event.keyCode == 36 {
            reviewSuggestion(keep:true)
            return true
        }
        if event.keyCode == 53 {
            if canvasLink?.proposal != nil { reviewSuggestion(keep:false) }
            else if !active.selection.isEmpty { active.select([]); refresh() }
            else if overlayWindow != nil { back() }
            else { choose(.pen) }
            return true
        }
        switch key {
        case "s": if active.screen { back() } else { showScreen() }
        case "h": toggleHand()
        case " ":
            if active.screen { interact() }
            else { paper.grabbing = true }
        case "p": choose(.pen)
        case "e": press(.eraser)
        case "v": choose(.grab)
        case "l": choose(.marker)
        case "a": choose(.arrow)
        case "b": choose(.box)
        case "t": choose(.text)
        case "i": showStyle()
        case "w": cycleWidth()
        case "m": toggleMic()
        case "1","2","3","4": chooseColor(Int(key)!-1)
        default: return false
        }
        return true
    }

    func quickCanvas() {
        guard !finishing, !switching, window.attachedSheet == nil else { return }
        if overlayWindow != nil { back(); return }
        if !window.isKeyWindow || !window.isVisible || window.isMiniaturized || ledger == nil {
            if window.isMiniaturized { window.deminiaturize(nil) }
            reopen()
        } else if directory != nil {
            finish(copy:false)
        }
    }

    func enableShortcut() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        statusItem = item
        item.button?.image = NSImage(systemSymbolName: "pencil.and.scribble", accessibilityDescription: "Grapho")
        item.button?.toolTip = "Show Grapho  ⌃⌥V"
        item.button?.target = self
        item.button?.action = #selector(reopen)
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let result = InstallEventHandler(GetApplicationEventTarget(), { _,event,_ in
            guard let event else { return OSStatus(eventNotHandledErr) }
            var id = EventHotKeyID()
            guard GetEventParameter(event,EventParamName(kEventParamDirectObject),EventParamType(typeEventHotKeyID),
                    nil,MemoryLayout<EventHotKeyID>.size,nil,&id)==noErr, id.signature==0x56534B31 else {
                return OSStatus(eventNotHandledErr)
            }
            let quick=id.id==2
            DispatchQueue.main.async {
                guard let app=NSApp.delegate as? SketchApp else { return }
                if quick { app.quickCanvas() } else { app.reopen() }
            }
            return noErr
        },1,&type,nil,nil)
        let legacy = EventHotKeyID(signature:0x56534B31,id:1)
        let quick = EventHotKeyID(signature:0x56534B31,id:2)
        let legacyOK = result == noErr && RegisterEventHotKey(UInt32(kVK_ANSI_V),UInt32(controlKey|optionKey),
                         legacy,GetApplicationEventTarget(),0,&hotKey)==noErr
        quickKeyUnavailable = result != noErr || RegisterEventHotKey(UInt32(kVK_Space),UInt32(optionKey),
                               quick,GetApplicationEventTarget(),0,&quickKey) != noErr
        if quickKeyUnavailable {
            note(legacyOK ? "⌥Space is in use. Open Grapho with ⌃⌥V." : "Use the menu bar pencil to open Grapho.",delay:10)
        }
    }
}
