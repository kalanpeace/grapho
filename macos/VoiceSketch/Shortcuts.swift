import AppKit

/// Grouped shortcuts with key caps. Opens over Paper or Screen.
extension SketchApp {
    var shortcutGroups: [(String, [(String, String)])] {
        [("Tools", [("P", "Pen"), ("L", "Highlighter"), ("E", "Eraser"), ("V", "Select and move"), ("B", "Box"),
                    ("A", "Arrow"), ("T", "Text"), ("H", "Pan with hand"), ("⇧ drag", "Point without ink")]),
         ("Ink", [("1 – 4", "Color"), ("W", "Thickness"), ("I", "Ink settings"), ("Hold still", "Straighten a shape"),
                  ("⌘Z", "Undo"), ("⇧⌘Z", "Redo")]),
         ("Selection", [("Drag", "Select around marks"), ("⇧ click", "Add or remove"), ("⌘A", "Select all"),
                        ("⌘D", "Duplicate"), ("⌫", "Delete"), ("← ↑ → ↓", "Nudge, ⇧ for more"), ("⌘C", "Copy as image")]),
         ("View", [("Scroll", "Move the paper"), ("Space drag", "Grab the paper"), ("⌘+  ⌘−", "Zoom"),
                   ("⌘0", "Reset view"), ("⌘9", "Fit drawing")]),
         ("Pages", [("⌘N", "New page"), ("⌘[  ⌘]", "Previous, next"), ("⌘↩", "Copy for an agent"),
                    ("⇧⌘C", "Copy page as image"), ("⌘⌫", "Clear, if nothing chosen"), ("M", "Dictate")]),
         ("Anywhere", [("⌥Space", "Open or close Grapho"), ("⌃⌥V", "Show Grapho"), ("S", "Paper or Screen"),
                       ("Space", "On Screen, use the app"), ("Esc", "Back")])]
    }

    func showShortcuts() {
        let host = overlayWindow ?? window
        guard host.attachedSheet == nil else { return }
        let sheet = NSPanel(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
        sheet.contentView = shortcutsView { [weak host, weak sheet] in
            if let host, let sheet { host.endSheet(sheet) }
        }
        sheet.setContentSize(sheet.contentView!.fittingSize)
        host.beginSheet(sheet)
    }

    func shortcutsView(close: @escaping () -> Void) -> NSView {
        func column(_ groups: ArraySlice<(String, [(String, String)])>) -> NSView {
            let rows = groups.flatMap { title, keys -> [NSView] in
                let heading = caption(title, size: 13, weight: .semibold, color: graphite)
                heading.widthAnchor.constraint(greaterThanOrEqualToConstant: ceil(heading.intrinsicContentSize.width)+2).isActive = true
                return [heading] + keys.map { key, name in
                    let text = caption(name, size: 13, color: muted)
                    text.widthAnchor.constraint(greaterThanOrEqualToConstant: ceil(text.intrinsicContentSize.width)+2).isActive = true
                    let row = stack([KeyCap(key), text], gap: 10)
                    row.setAccessibilityElement(true)
                    row.setAccessibilityLabel("\(name), \(key)")
                    return row
                }
            }
            let list = NSStackView(views: rows)
            list.orientation = .vertical
            list.alignment = .leading
            list.spacing = 7
            for (i, view) in rows.enumerated() where i > 0 && view is NSTextField {
                list.setCustomSpacing(20, after: rows[i-1])
            }
            return list
        }
        let groups = shortcutGroups
        let columns = stack([column(groups[0..<2]), column(groups[2..<4]), column(groups[4..<6])], gap: 34)
        columns.alignment = .top
        let done = Control("", "Done", help: "Close shortcuts  Esc", style: .action, size: 84, action: close)
        done.keyEquivalent = "\u{1b}"
        let page = NSStackView(views: [caption("Shortcuts", size: 19, weight: .bold, color: graphite), columns, done])
        page.orientation = .vertical
        page.alignment = .leading
        page.spacing = 18
        page.edgeInsets = NSEdgeInsets(top: 26, left: 30, bottom: 24, right: 30)
        columns.trailingAnchor.constraint(lessThanOrEqualTo: page.trailingAnchor, constant: -30).isActive = true
        page.wantsLayer = true
        page.layer?.backgroundColor = surface.cgColor
        page.appearance = NSAppearance(named: .aqua)
        return page
    }
}

private final class KeyCap: NSView {
    private let text: NSAttributedString
    init(_ key: String) {
        text = NSAttributedString(string: key, attributes: [
            .font: NSFont.systemFont(ofSize: 12, weight: .medium), .foregroundColor: graphite])
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        widthAnchor.constraint(equalToConstant: 82).isActive = true
        heightAnchor.constraint(equalToConstant: 22).isActive = true
    }
    required init?(coder: NSCoder) { fatalError() }
    override func draw(_ dirtyRect: NSRect) {
        let size = text.size(), w = max(24, size.width+14)
        let cap = NSBezierPath(roundedRect: NSRect(x: bounds.maxX-w-0.5, y: 1, width: w, height: 20), xRadius: 5, yRadius: 5)
        paperColor.setFill(); cap.fill()
        hairline.setStroke(); cap.stroke()
        text.draw(at: CGPoint(x: bounds.maxX-w/2-size.width/2-0.5, y: 11-size.height/2))
    }
}
