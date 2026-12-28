import AppKit

// A quiet paper surface. Blue is reserved for an action or active tool.
let lapis = NSColor(hex: "#2858D7")
let paperColor = NSColor(hex: "#FCFBF7")
let surface = NSColor(hex: "#FFFEFC")
let hairline = NSColor(hex: "#E2E1DC")
let graphite = NSColor(hex: "#20242D")
let muted = NSColor(hex: "#616874")
let accent = NSColor(hex: "#B73528")

let zoomStep: CGFloat = 1.25
let dockSpacing: CGFloat = 5

// Use the same ink loop at every scale without bundling a bitmap.
@MainActor
final class GraphoMark: NSView {
    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        let line = NSBezierPath()
        line.move(to: CGPoint(x: 30, y: 12))
        line.curve(to: CGPoint(x: 5, y: 24), controlPoint1: CGPoint(x: 35, y: -2), controlPoint2: CGPoint(x: 7, y: 10))
        line.curve(to: CGPoint(x: 31, y: 14), controlPoint1: CGPoint(x: 3, y: 39), controlPoint2: CGPoint(x: 29, y: 27))
        line.curve(to: CGPoint(x: 14, y: 36), controlPoint1: CGPoint(x: 26, y: 30), controlPoint2: CGPoint(x: 23, y: 38))
        line.curve(to: CGPoint(x: 37, y: 23), controlPoint1: CGPoint(x: 5, y: 33), controlPoint2: CGPoint(x: 28, y: 22))
        line.transform(using: AffineTransform(scale: bounds.width / 40))
        line.lineCapStyle = .round
        line.lineJoinStyle = .round
        line.lineWidth = bounds.width * 0.082
        lapis.setStroke()
        line.stroke()
    }
}

@MainActor
final class Control: NSButton {
    enum Style {
        case plain, action, finish, tool, ink, voice, record
        var inDock: Bool { self == .tool || self == .ink || self == .voice || self == .record }
        var filled: Bool { self == .action || self == .finish || self == .voice }
    }
    private let actionBlock: () -> Void
    private let style: Style
    private var hovered = false
    private var standardWidth: CGFloat = 34
    private var fixedWidth: NSLayoutConstraint!
    private var cachedIcon: (name: String, color: NSColor, image: NSImage)?
    var compact = false {
        didSet {
            guard oldValue != compact else { return }
            fixedWidth.constant = compact ? (style.inDock ? 38 : 34) : standardWidth
            needsDisplay = true
        }
    }
    var selected = false {
        didSet {
            guard selected != oldValue else { return }
            setAccessibilitySelected(selected)
            needsDisplay = true
        }
    }
    var icon: String { didSet { if oldValue != icon { needsDisplay = true } } }
    var label: String { didSet { if oldValue != label { needsDisplay = true; fitLabel() } } }
    /// A menu's arrow goes after its name.
    var iconLast = false
    /// Grow with the label up to this width. In a narrow window the label is cut short instead.
    var widest: CGFloat? {
        didSet {
            fixedWidth.isActive = false
            fixedWidth.priority = .init(490)
            fixedWidth.isActive = true
            widthAnchor.constraint(greaterThanOrEqualToConstant: standardWidth).isActive = true
            fitLabel()
        }
    }
    var weight: CGFloat = 3 { didSet { if oldValue != weight { needsDisplay = true } } }
    var tint = graphite { didSet { if oldValue != tint { needsDisplay = true } } }
    private var hover: NSTrackingArea?
    var signal: Double? { didSet { if signal != oldValue { needsDisplay = true } } }

    init(_ symbol: String, _ name: String = "", help: String, style: Style = .plain,
         size: CGFloat = 34, height fixed: CGFloat? = nil, action: @escaping () -> Void) {
        self.icon = symbol
        self.label = name
        self.style = style
        self.actionBlock = action
        let height = fixed ?? (style.inDock ? 38 : 34)
        super.init(frame: CGRect(x: 0, y: 0, width: size, height: height))
        toolTip = help
        setAccessibilityLabel(help)
        isBordered = false
        title = ""
        focusRingType = .exterior
        target = self
        self.action = #selector(performAction)
        translatesAutoresizingMaskIntoConstraints = false
        standardWidth = size
        fixedWidth = widthAnchor.constraint(equalToConstant: size)
        fixedWidth.isActive = true
        heightAnchor.constraint(equalToConstant: height).isActive = true
    }
    required init?(coder: NSCoder) { fatalError() }
    @objc private func performAction() { actionBlock() }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let hover { removeTrackingArea(hover) }
        hover = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInActiveApp],
                               owner: self, userInfo: nil)
        addTrackingArea(hover!)
    }
    override func mouseEntered(with event: NSEvent) { hovered = true; needsDisplay = true }
    override func mouseExited(with event: NSEvent) { hovered = false; needsDisplay = true }
    private var labelFont: NSFont { .systemFont(ofSize: style.inDock ? 14 : 13, weight: style.filled ? .semibold : .medium) }
    private func fitLabel() {
        guard let widest else { return }
        let text = ceil((label as NSString).size(withAttributes: [.font: labelFont]).width)
        fixedWidth.constant = min(widest, max(standardWidth, text+44))
    }
    private func symbolImage(_ color: NSColor) -> NSImage? {
        guard !icon.isEmpty else { return nil }
        if let hit = cachedIcon, hit.name == icon, hit.color == color { return hit.image }
        let symbol = NSImage(systemSymbolName: icon, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: 15, weight: .medium))?
            .withSymbolConfiguration(.init(paletteColors: [color]))
        if let symbol { cachedIcon = (icon, color, symbol) }
        return symbol
    }

    override func draw(_ dirtyRect: NSRect) {
        let label = compact ? "" : self.label
        let alpha: CGFloat = isEnabled ? 1 : 0.38
        let hot = hovered && isEnabled
        let background: NSColor
        let fg: NSColor
        switch style {
        case .action, .finish, .voice:
            let base: NSColor
            switch style {
            case .finish: base = graphite
            case .voice: base = selected ? accent : NSColor(hex: "#3564EA")
            default: base = lapis
            }
            background = base.blended(withFraction: isHighlighted ? 0.24 : hot ? 0.12 : 0, of: .black) ?? base
            fg = .white
        case .record where selected:
            background = accent
            fg = .white
        case .record, .ink, .tool:
            background = selected ? surface : NSColor.white.withAlphaComponent(isHighlighted ? 0.19 : hot ? 0.11 : 0)
            fg = selected ? graphite : surface
        case .plain:
            if selected {
                background = (tint == accent ? accent : lapis).withAlphaComponent(isHighlighted ? 0.18 : 0.10)
            } else {
                background = graphite.withAlphaComponent(isHighlighted ? 0.11 : hot ? 0.055 : 0)
            }
            fg = selected && tint == graphite ? lapis : tint
        }
        background.withAlphaComponent(background.alphaComponent * alpha).setFill()
        let radius: CGFloat = style.filled ? bounds.midY : 11
        NSBezierPath(roundedRect: bounds, xRadius: radius, yRadius: radius).fill()
        if style == .ink {
            let radius = weight < 0 ? 4-weight*0.18 : 7+weight/2
            let center = CGPoint(x: bounds.midX-5, y: bounds.midY)
            let chip = NSBezierPath(ovalIn: NSRect(x: center.x-radius, y: center.y-radius,
                width: 2*radius, height: 2*radius))
            surface.withAlphaComponent(alpha).setStroke()
            if weight > 0 {
                tint.withAlphaComponent(alpha).setFill()
                chip.fill()
            }
            chip.lineWidth = 1.5
            chip.stroke()
            let arrow = NSBezierPath()
            arrow.move(to: CGPoint(x: center.x+13,y: center.y-1.5))
            arrow.line(to: CGPoint(x: center.x+16,y: center.y+1.5))
            arrow.line(to: CGPoint(x: center.x+19,y: center.y-1.5))
            arrow.lineWidth = 1.5
            arrow.lineCapStyle = .round; arrow.lineJoinStyle = .round
            arrow.stroke()
            return
        }
        let attr: [NSAttributedString.Key: Any] = [
            .font: labelFont,
            .foregroundColor: fg.withAlphaComponent(alpha)]
        var size = (label as NSString).size(withAttributes: attr)
        let iconWidth: CGFloat = icon.isEmpty ? 0 : 18
        let spacing: CGFloat = icon.isEmpty || label.isEmpty ? 0 : 6
        let room = bounds.width - iconWidth - spacing - 12
        let cut = widest != nil && size.width > room
        if cut { size.width = room }
        let x = (bounds.width - iconWidth - spacing - size.width) / 2
        if let signal, selected {
            fg.setFill()
            for i in 0..<5 {
                let weight = [0.42,0.72,1,0.65,0.34][i]
                let h = 3 + signal*16*weight
                let bar = NSRect(x: x+CGFloat(i)*4,y:bounds.midY-h/2,width:2.5,height:h)
                NSBezierPath(roundedRect:bar,xRadius:1.25,yRadius:1.25).fill()
            }
        } else if let image = symbolImage(fg) {
            let side: CGFloat = iconLast ? 11 : style.inDock ? 20 : label.isEmpty ? 19 : 17
            let ratio = min(side/image.size.width, side/image.size.height)
            let w = image.size.width*ratio, h = image.size.height*ratio
            let left = iconLast ? x+size.width+spacing : x
            image.draw(in: CGRect(x: left+(iconWidth-w)/2, y: bounds.midY-h/2, width: w, height: h),
                       from: .zero, operation: .sourceOver, fraction: alpha, respectFlipped: true, hints: nil)
        }
        let origin = CGPoint(x: iconLast ? x : x+iconWidth+spacing, y: round(bounds.midY-size.height/2))
        if cut {
            let tail = NSMutableParagraphStyle()
            tail.lineBreakMode = .byTruncatingTail
            (label as NSString).draw(in: CGRect(origin: origin, size: size), withAttributes: attr.merging([.paragraphStyle: tail]) { $1 })
        } else {
            (label as NSString).draw(at: origin, withAttributes: attr)
        }
    }
}

/// Words that lie over the paper. The pen and the eraser go through them.
@MainActor
final class Hint: NSTextField {
    convenience init(_ text: String, size: CGFloat, weight: NSFont.Weight) {
        self.init(labelWithString: text)
        style(self, size: size, weight: weight, color: muted)
    }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}
@MainActor
private func style(_ v: NSTextField, size: CGFloat, weight: NSFont.Weight, color: NSColor) {
    v.lineBreakMode = .byTruncatingTail
    v.font = .systemFont(ofSize: size, weight: weight)
    v.textColor = color
    v.translatesAutoresizingMaskIntoConstraints = false
}
@MainActor
func caption(_ text: String, size: CGFloat = 13, weight: NSFont.Weight = .regular, color: NSColor = muted) -> NSTextField {
    let v = NSTextField(labelWithString: text)
    style(v, size: size, weight: weight, color: color)
    return v
}

@MainActor
func stack(_ items: [NSView], gap: CGFloat = 5) -> NSStackView {
    let s = NSStackView(views: items)
    s.orientation = .horizontal
    s.alignment = .centerY
    s.spacing = gap
    s.translatesAutoresizingMaskIntoConstraints = false
    return s
}

@MainActor
func divider(dark: Bool = false) -> NSView {
    let rule = NSView()
    rule.wantsLayer = true
    rule.layer?.backgroundColor = dark ? NSColor.white.withAlphaComponent(0.2).cgColor : hairline.cgColor
    rule.widthAnchor.constraint(equalToConstant: 1).isActive = true
    rule.heightAnchor.constraint(equalToConstant: 18).isActive = true
    return rule
}

@MainActor
func tray(_ items: [NSView], dark: Bool = false) -> NSStackView {
    let s = stack(items, gap: dark ? dockSpacing : 4)
    s.edgeInsets = dark ? NSEdgeInsets(top: 8, left: 8, bottom: 8, right: 8)
                        : NSEdgeInsets(top: 7, left: 10, bottom: 7, right: 10)
    s.wantsLayer = true
    let l = s.layer!
    l.backgroundColor = (dark ? graphite : surface).cgColor
    l.cornerRadius = dark ? 21 : 19
    l.cornerCurve = .continuous
    l.borderWidth = dark ? 0 : 0.8
    l.borderColor = hairline.cgColor
    let shadow = NSShadow()
    shadow.shadowOffset = NSSize(width: 0, height: -3)
    shadow.shadowBlurRadius = dark ? 18 : 12
    shadow.shadowColor = graphite.withAlphaComponent(dark ? 0.23 : 0.13)
    s.shadow = shadow
    return s
}

final class OverlayWindow: NSWindow {
    override var canBecomeKey: Bool { true }
}
