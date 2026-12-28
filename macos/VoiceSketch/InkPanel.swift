import AppKit

/// Keep customization behind a single chip in the shared Paper / Screen dock.
final class InkPanel: NSViewController {
    private weak var app: SketchApp?
    private let erasing: Bool
    private let widths: [CGFloat] = [2,3,6]
    private let names = ["Black", "Blue", "Red", "Green"]
    private var colors = [InkOption]()
    private var sizes = [InkOption]()
    private let feel = NSSegmentedControl(labels: ["Natural","Uniform"], trackingMode: .selectOne, target: nil, action: nil)
    private let reach = NSSegmentedControl(labels: ["Part","Whole mark"], trackingMode: .selectOne, target: nil, action: nil)
    private let hold = NSButton(checkboxWithTitle: "Draw and hold", target: nil, action: nil)

    init(_ app: SketchApp) {
        self.app = app
        erasing = app.active.tool == .eraser
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { fatalError() }

    override func loadView() {
        let height: CGFloat = erasing ? 186 : 260
        let panel = NSView(frame: NSRect(x: 0, y: 0, width: 252, height: height))
        func label(_ title: String, _ top: CGFloat, hint: Bool = false) {
            let text = NSTextField(labelWithString: title)
            text.font = NSFont.systemFont(ofSize: hint ? 11 : 12, weight: hint ? .regular : .semibold)
            text.textColor = hint ? muted : graphite
            text.frame = NSRect(x: hint ? 36 : 16, y: height-top-17, width: 208, height: 17)
            panel.addSubview(text)
        }
        func place(_ option: InkOption, _ i: Int, _ top: CGFloat, _ step: CGFloat, _ name: String, _ action: Selector) {
            option.frame = CGRect(x: 12 + CGFloat(i)*step, y: height-top-38, width: step-4, height: 38)
            option.title = ""
            option.isBordered = false
            option.focusRingType = .exterior
            option.setAccessibilityLabel(name)
            option.toolTip = name
            option.tag = i
            option.target = self
            option.action = action
            panel.addSubview(option)
        }
        if !erasing {
            label("Color", 13)
            for (i, color) in palette.enumerated() {
                let button = InkOption()
                button.swatch = NSColor(hex: color)
                place(button, i, 34, 58, names[i], #selector(colorChanged))
                colors.append(button)
            }
            feel.frame = CGRect(x: 14, y: 68, width: 224, height: 28)
            feel.segmentDistribution = .fillEqually
            feel.setAccessibilityLabel("Pen feel")
            feel.toolTip = "Natural narrows as you speed up. Uniform keeps a constant width."
            feel.target = self; feel.action = #selector(feelChanged)
            panel.addSubview(feel)
            hold.frame = CGRect(x: 14, y: 32, width: 221, height: 22)
            hold.toolTip = "Pause at the end of a stroke. Move again to return to freehand."
            hold.target = self; hold.action = #selector(holdChanged)
            panel.addSubview(hold)
            label("Lines, boxes and ellipses", 229, hint: true)
        }
        if erasing {
            label("Erase", 13)
            reach.frame = CGRect(x: 14, y: 122, width: 224, height: 28)
            reach.segmentDistribution = .fillEqually
            reach.setAccessibilityLabel("What the eraser removes")
            reach.toolTip = "Part rubs out only what you touch. Whole mark deletes everything it touches."
            reach.target = self; reach.action = #selector(reachChanged)
            panel.addSubview(reach)
            let clear = Control("trash", "Clear page", help: "Delete everything on this page  ⌘⌫. Undo brings it back. The board’s history keeps it, where agents can still read it.", size: 224) { [weak self] in
                self?.app?.inkPopover.performClose(nil)
                self?.app?.clearPaper()
            }
            clear.tint = accent
            clear.isEnabled = app?.active.inventory.isEmpty == false
            clear.translatesAutoresizingMaskIntoConstraints = true
            clear.frame = CGRect(x: 14, y: 10, width: 224, height: 34)
            panel.addSubview(clear)
        }
        label(erasing ? "Size" : "Thickness", erasing ? 74 : 84)
        for (i,width) in widths.enumerated() {
            let button = InkOption()
            button.line = erasing ? 0 : width
            button.radius = erasing ? eraserSizes[i].radius : 0
            let name = erasing ? eraserSizes[i].name + " eraser" : "\(Int(width)) pt"
            place(button, i, erasing ? 95 : 106, 77, name, #selector(sizeChanged))
            sizes.append(button)
        }
        view = panel
        preferredContentSize = panel.frame.size
        updateSelection()
    }

    private func updateSelection() {
        guard let canvas = app?.active else { return }
        for (i,button) in colors.enumerated() { button.select(palette[i] == canvas.color) }
        for (i,button) in sizes.enumerated() {
            button.ink = NSColor(hex: canvas.color)
            button.select(erasing ? button.radius == canvas.eraserRadius : widths[i] == canvas.width)
        }
        reach.selectedSegment = canvas.erasesWhole ? 1 : 0
        feel.selectedSegment = canvas.naturalInk ? 0 : 1
        hold.state = canvas.drawAndHold ? .on : .off
    }

    @objc private func colorChanged(_ button: NSButton) {
        app?.chooseColor(button.tag)
        updateSelection()
    }
    @objc private func sizeChanged(_ button: NSButton) {
        guard let app else { return }
        if erasing { app.chooseEraser(button.tag) }
        else { app.paper.width = widths[button.tag]; app.overlay.width = app.paper.width; app.active.restyle(width: app.paper.width); app.refresh() }
        updateSelection()
    }
    @objc private func reachChanged() { app?.chooseErasing(whole: reach.selectedSegment == 1) }
    @objc private func feelChanged() {
        guard let app else { return }
        app.paper.naturalInk = feel.selectedSegment == 0
        app.overlay.naturalInk = app.paper.naturalInk
        if !app.isTesting { UserDefaults.standard.set(!app.paper.naturalInk, forKey: "UniformInk") }
        app.refresh()
    }
    @objc private func holdChanged() {
        guard let app else { return }
        app.paper.drawAndHold = hold.state == .on
        app.overlay.drawAndHold = app.paper.drawAndHold
        if !app.isTesting { UserDefaults.standard.set(!app.paper.drawAndHold, forKey: "DisableInkHold") }
    }
}

private final class InkOption: NSButton {
    var swatch: NSColor?
    var ink = graphite
    var line: CGFloat = 0
    var radius: CGFloat = 0

    func select(_ on: Bool) {
        state = on ? .on : .off
        setAccessibilitySelected(on)
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        let x = bounds.midX, y = bounds.midY
        func circle(_ r: CGFloat) -> NSBezierPath {
            NSBezierPath(ovalIn: NSRect(x: x-r, y: y-r, width: 2*r, height: 2*r))
        }
        if let swatch {
            swatch.setFill(); circle(isHighlighted ? 10 : 12).fill()
            if state == .on {
                let ring = circle(15.5)
                swatch.setStroke(); ring.lineWidth = 2; ring.stroke()
            }
        } else {
            let tile = NSBezierPath(roundedRect: bounds.insetBy(dx: 2, dy: 1), xRadius: 9, yRadius: 9)
            (state == .on ? lapis : graphite).withAlphaComponent(isHighlighted ? 0.17 : state == .on ? 0.09 : 0.04).setFill()
            tile.fill()
            if state == .on { lapis.setStroke(); tile.lineWidth = 1.5; tile.stroke() }
            if radius > 0 {
                graphite.setStroke(); circle(radius*0.5).stroke()
            } else {
                let bar = NSBezierPath()
                bar.move(to: CGPoint(x: x-19,y: y)); bar.line(to: CGPoint(x: x+19,y: y))
                bar.lineCapStyle = .round; bar.lineWidth = line; ink.setStroke(); bar.stroke()
            }
        }
    }
}

extension SketchApp: NSPopoverDelegate {
    func popoverDidClose(_ notification: Notification) { help.isHidden = false }
}
