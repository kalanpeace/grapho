import AppKit

extension SketchApp {
    var extraTools: [(Tool,String,String,String)] {
        [(.marker,"highlighter","Highlighter","l"), (.box,"rectangle","Box","b"),
         (.arrow,"arrow.up.right","Arrow","a"), (.text,"textformat","Text","t")]
    }

    func showTools() {
        let menu = NSMenu()
        for (index, tool) in extraTools.enumerated() {
            if index == 1 { menu.addItem(.separator()) }
            let item = menu.addItem(withTitle: tool.2, action: #selector(selectTool(_:)), keyEquivalent: tool.3)
            item.keyEquivalentModifierMask = []
            item.image = NSImage(systemSymbolName:tool.1,accessibilityDescription:nil)
            item.tag = index
            item.target = self
            if active.tool == tool.0 { item.state = .on }
        }
        menu.popUp(positioning:nil, at:CGPoint(x:0,y:toolMenuButton.bounds.maxY+5), in:toolMenuButton)
    }
    @objc func selectTool(_ sender:NSMenuItem) {
        guard extraTools.indices.contains(sender.tag) else { return }
        choose(extraTools[sender.tag].0)
    }

    func undoMenu() -> NSMenu {
        let menu = NSMenu()
        for (name,action) in [("Undo   ⌘Z",#selector(undoStroke)),("Redo   ⇧⌘Z",#selector(redoStroke))] {
            menu.addItem(withTitle:name,action:action,keyEquivalent:"").target = self
        }
        return menu
    }
    func undoOrRedo() {
        if active.canUndo { undoStroke() } else if active.canRedo { redoStroke() }
    }
    @objc func undoStroke() { active.edit("undo") }
    @objc func redoStroke() { active.edit("redo") }
    @objc func finishAndCopy() { finish(copy:true) }
    @objc func previousPage() { showPage(pageIndex-1) }
    @objc func nextPage() { showPage(pageIndex+1) }
    @objc func selectPage(_ sender:NSMenuItem) { showPage(sender.tag) }
    func showPage(_ index:Int) {
        guard pageIDs.indices.contains(index), index != pageIndex else { return }
        replaceBoard(with:pageIDs[index],page:index)
    }
    func pageTitle(_ index: Int) -> String { pageNames[index] ?? "Page \(index+1)" }

    @objc func renamePage() {
        guard directory != nil, !finishing, !switching, !disconnected, !paper.restoring, overlayWindow == nil,
              !namePopover.isShown else { return }
        paper.commitText(); paper.end(); paper.stopTouch()
        namePopover.behavior = .transient
        namePopover.animates = false
        namePopover.contentViewController = NamePanel(self)
        namePopover.show(relativeTo: historyButton.bounds, of: historyButton, preferredEdge: .maxY)
    }
    /// Keeps the name being typed, while its page is still the open one.
    func closeNaming() {
        (namePopover.contentViewController as? NamePanel)?.done(keep: true)
        namePopover.close()
    }
    /// An empty name goes back to the page's number.
    func namePage(_ text: String) {
        guard directory != nil, !finishing, let ledger else { return }
        // Leave the invisible joiners in emoji and Persian words alone.
        let separators = CharacterSet.whitespacesAndNewlines.union(CharacterSet(charactersIn: "\u{0}"..."\u{1F}"))
            .union(CharacterSet(charactersIn: "\u{7F}"..."\u{9F}"))
        let words = text.components(separatedBy: separators)
        let clean = String(words.filter { !$0.isEmpty }.joined(separator: " ").prefix(60))
        let name = clean.isEmpty || clean == "Page \(pageIndex+1)" ? nil : clean
        let old = pageNames[pageIndex], index = pageIndex, session = sessionNumber
        guard name != old else { return }
        pageNames[index] = name
        ledger.submit(["action":"name","name":name ?? ""]) { [weak self] reply in
            guard let self, reply["refused"] != nil else { return }
            note("Couldn’t save the page name.")
            // Another page may be open by now, and the numbers may have moved.
            if session == sessionNumber, !finishing { pageNames[index] = old; refresh() }
        }
        refresh()
    }

    /// Takes the page out of this window. Its drawing is saved first and stays with
    /// the saved boards, so a page deleted by mistake can come back.
    @objc func deletePage() {
        guard directory != nil, !finishing, !switching, !disconnected, !paper.restoring, !micBusy, overlayWindow == nil else { return }
        guard canvasLink?.proposal == nil, canvasLink?.draft == nil else {
            note("Keep or dismiss the blue suggestion before deleting this page.")
            return
        }
        paper.commitText(); paper.end()
        closeNaming()
        let gone = pageIndex, title = pageTitle(gone)
        leavingPageID = nil
        // Runs only once the page is saved. If saving fails, the page stays.
        onOpen = { [weak self] in
            guard let self else { return }
            let saved = leavingPageID
            pageIDs.remove(at: gone); pageNames.remove(at: gone)
            var kept = [Int: PageMemory]()
            for (index, memory) in pageRemovals where index != gone { kept[index > gone ? index-1 : index] = memory }
            pageRemovals = kept
            let fresh = pageIDs.isEmpty
            if fresh { pageIDs = [nil]; pageNames = [nil] }
            pageIndex = max(0, gone-1)
            if let saved { deletedPage = (saved, title) }
            fillPage(pageIDs[pageIndex], earlier: pageRemovals[pageIndex])
            // A new page is for drawing on.
            if fresh, [.grab, .eraser].contains(paper.tool) { choose(.pen) }
            note(saved == nil ? "\(title) deleted." : "\(title) deleted. \(bringBackNote)")
        }
        finish(copy: false)
    }
    @objc func restorePage() {
        guard let deletedPage, directory != nil, !finishing, !switching, !disconnected, !paper.restoring, overlayWindow == nil else { return }
        paper.commitText(); paper.end(); closeNaming()
        // An untouched page takes the drawing itself, instead of staying empty beside it.
        // A following agent agreed to the page that is open now, so it never gets the old one.
        if watcher == nil, canvasLink?.proposal == nil, canvasLink?.draft == nil, pageNames[pageIndex] == nil,
           !paper.hasInk, !paper.canUndo, !paper.canRedo {
            fillPage(deletedPage.id, earlier: nil)
        } else {
            replaceBoard(with: deletedPage.id)
        }
    }
}

/// The small field under the page name. Return or a click elsewhere keeps the name. Esc doesn't.
final class NamePanel: NSViewController, NSTextFieldDelegate {
    private weak var app: SketchApp?
    let field = NSTextField(string: "")
    private var finished = false

    init(_ app: SketchApp) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        field.stringValue = app.pageTitle(app.pageIndex)
        field.placeholderString = "Page \(app.pageIndex+1)"
    }
    required init?(coder: NSCoder) { fatalError() }

    override func loadView() {
        let panel = NSView(frame: NSRect(x: 0, y: 0, width: 260, height: 48))
        field.frame = NSRect(x: 12, y: 12, width: 236, height: 24)
        field.font = .systemFont(ofSize: 13)
        field.usesSingleLineMode = true
        field.cell?.isScrollable = true
        field.setAccessibilityLabel("Page name")
        field.delegate = self
        panel.addSubview(field)
        view = panel
        preferredContentSize = panel.frame.size
    }
    override func viewDidAppear() {
        super.viewDidAppear()
        view.window?.makeFirstResponder(field)
        field.selectText(nil)
    }
    override func viewWillDisappear() {
        super.viewWillDisappear()
        done(keep: true)
    }
    func done(keep: Bool) {
        guard !finished else { return }
        finished = true
        if keep { app?.namePage(field.stringValue) }
    }
    func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        switch command {
        case #selector(NSResponder.insertNewline(_:)): done(keep: true)
        case #selector(NSResponder.cancelOperation(_:)): done(keep: false)
        default: return false
        }
        app?.namePopover.close()
        return true
    }
}
