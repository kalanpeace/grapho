import AppKit
import CoreText

// One layout for the editor, the committed label, its bounds, the saved PNG and
// the replay: system font, lines 1.3 apart, first baseline 0.876 below the top.
private let lineStep: CGFloat = 1.3
private let baseline: CGFloat = 0.876
let labelLimit = 4000

func labelSize(_ text: String, _ size: CGFloat) -> CGSize {
    let font = NSFont.systemFont(ofSize: size)
    let lines = text.components(separatedBy: "\n")
    let width = lines.map { ($0 as NSString).size(withAttributes: [.font: font]).width }.max() ?? 0
    return CGSize(width: width, height: size*26/22 + CGFloat(lines.count-1)*size*lineStep)
}

private func labelLines(_ stroke: Stroke, _ color: NSColor) -> [(line: CTLine, origin: CGPoint)] {
    let font = NSFont.systemFont(ofSize: stroke.fontSize), start = stroke.samples[0].point
    return stroke.text.components(separatedBy: "\n").enumerated().filter { !$0.element.isEmpty }.map { i, text in
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [
            .font: font, .foregroundColor: color]))
        return (line, CGPoint(x: start.x, y: start.y + (baseline + CGFloat(i)*lineStep)*stroke.fontSize))
    }
}

/// The shapes of the letters, so a label is only erased through its ink.
func labelInk(_ stroke: Stroke) -> CGPath {
    let ink = CGMutablePath()
    for (line, origin) in labelLines(stroke, .black) {
        for run in CTLineGetGlyphRuns(line) as! [CTRun] {
            let count = CTRunGetGlyphCount(run), all = CFRange(location: 0, length: count)
            var glyphs = [CGGlyph](repeating: 0, count: count), places = [CGPoint](repeating: .zero, count: count)
            CTRunGetGlyphs(run, all, &glyphs)
            CTRunGetPositions(run, all, &places)
            let attributes = CTRunGetAttributes(run) as! [NSAttributedString.Key: Any]
            let font = attributes[.font] as! CTFont
            for (glyph, place) in zip(glyphs, places) {
                let move = CGAffineTransform(a: 1, b: 0, c: 0, d: -1, tx: origin.x+place.x, ty: origin.y-place.y)
                if let shape = CTFontCreatePathForGlyph(font, glyph, nil) {
                    ink.addPath(shape, transform: move)
                } else {
                    // Emoji have no outline. Their cell stands in for it.
                    var code = glyph, box = CGRect.zero
                    CTFontGetBoundingRectsForGlyphs(font, .default, &code, &box, 1)
                    if !box.isEmpty { ink.addRect(box, transform: move) }
                }
            }
        }
    }
    return ink
}

final class LabelLayer: CALayer {
    private var stroke: Stroke
    private let color: NSColor
    private let screen: Bool
    private let margin: CGFloat

    init(_ stroke: Stroke, color: NSColor, screen: Bool, scale: CGFloat) {
        self.stroke = stroke; self.color = color; self.screen = screen
        // Room for italics, accents and emoji that reach past the text box.
        margin = stroke.fontSize*0.3
        super.init()
        frame = stroke.bounds.insetBy(dx: -margin, dy: -margin)
        sharpen(scale)
        setNeedsDisplay()
    }
    override init(layer: Any) {
        let other = layer as! LabelLayer
        stroke = other.stroke; color = other.color; screen = other.screen; margin = other.margin
        super.init(layer: layer)
    }
    required init?(coder: NSCoder) { fatalError() }

    func show(_ next: Stroke) {
        let same = next.text == stroke.text
        stroke = next
        frame = next.bounds.insetBy(dx: -margin, dy: -margin)
        if !same { setNeedsDisplay() }
    }
    /// Keep letters sharp when magnified, within a bounded bitmap.
    func sharpen(_ scale: CGFloat) {
        let area = max(1, bounds.width*bounds.height), side = max(1, bounds.width, bounds.height)
        let next = max(0.1, min(scale, (12_000_000/area).squareRoot(), 12000/side))
        guard contentsScale != next else { return }
        contentsScale = next
        setNeedsDisplay()
    }
    override func draw(in ctx: CGContext) {
        let origin = stroke.samples[0].point
        ctx.translateBy(x: margin-origin.x, y: margin-origin.y)
        if screen {
            ctx.setFillColor(NSColor.white.withAlphaComponent(0.85).cgColor)
            ctx.fill(stroke.bounds.insetBy(dx: -stroke.scale, dy: -2*stroke.scale))
        }
        ctx.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
        for (line, place) in labelLines(stroke, color) {
            ctx.textPosition = place
            CTLineDraw(line, ctx)
        }
    }
}

/// Types directly on the paper. The view is laid out in paper units, then
/// scaled as a whole, so committing never changes a letter's place or size.
final class LabelEditor: NSView {
    private(set) var anchor: CGPoint
    /// A label written in a box stays in the middle of it.
    var center: CGPoint?
    let template: Stroke
    /// The committed label being changed, hidden while it is edited.
    let original: CALayer?
    let wrap: CGFloat
    private let field: LabelText
    private let pad: CGFloat
    var done: () -> Void = {}
    var refused: () -> Void = {}
    private var viewport = Viewport()
    private let rightEdge: CGFloat
    private let screen: Bool
    override var isFlipped: Bool { true }
    var textView: NSTextView { field }
    /// Words came from the clipboard, a drag or a service, not the keyboard.
    var pasted: Bool { field.pasted }

    init(_ stroke: Stroke, replacing original: CALayer?, rightEdge: CGFloat, room space: CGFloat? = nil, color: NSColor, screen: Bool) {
        template = stroke
        self.rightEdge = rightEdge
        self.screen = screen
        anchor = stroke.samples[0].point
        self.original = original
        let size = stroke.fontSize
        // Reopening must not reflow. Wrapped text keeps its own column, or the
        // width of the box it is in.
        let own = stroke.text.isEmpty ? 0 : stroke.bounds.width + size*0.05
        let room = rightEdge - anchor.x
        if let space { wrap = max(space, stroke.soft.isEmpty ? own : 0, size*2.9) }
        else if original == nil { wrap = max(room, 160*stroke.scale) }
        else { wrap = stroke.soft.isEmpty ? max(room, own, size*3) : own }
        pad = 4*stroke.scale
        field = LabelText(size: size, wrap: wrap, color: color)
        super.init(frame: .zero)
        wantsLayer = true
        addSubview(field)
        field.load(stroke.text, soft: stroke.soft)
        field.owner = self
        field.setAccessibilityLabel("Label text")
    }
    required init?(coder: NSCoder) { fatalError() }

    func place(_ view: Viewport) {
        viewport = view
        resize()
    }
    func resize() {
        let size = template.fontSize
        let height = field.contentHeight + size*lineStep
        let area = CGSize(width: wrap+size+2*pad, height: height+2*pad)
        // Let a new label grow to the left only when it runs out of space.
        // Keep the same paper edge through pan and zoom. Existing marks stay put.
        if let center {
            anchor = CGPoint(x: center.x-field.width/2, y: center.y-(field.contentHeight-size*(lineStep-26/22))/2)
        } else if original == nil { anchor.x = min(template.samples[0].point.x, rightEdge - field.used.maxX) }
        let zoom = viewport.zoom
        setFrameOrigin(CGPoint(x: (anchor.x-pad-viewport.origin.x)*zoom, y: (anchor.y-pad-viewport.origin.y)*zoom))
        setFrameSize(CGSize(width: area.width*zoom, height: area.height*zoom))
        setBoundsSize(area)
        field.frame = CGRect(x: pad, y: pad + size*baseline - field.firstBaseline, width: wrap+size, height: height)
        if screen { needsDisplay = true }
    }
    // The text container needs room to wrap. Leave the app behind that unused space visible.
    private var textRect: CGRect { field.used.offsetBy(dx: field.frame.minX, dy: field.frame.minY) }
    override func draw(_ dirtyRect: NSRect) {
        guard screen else { return }
        NSColor.white.withAlphaComponent(0.85).setFill()
        textRect.insetBy(dx: -pad/2, dy: -pad/2).fill()
    }
    /// Only the text itself takes clicks. The rest of the paper commits it.
    override func hitTest(_ point: NSPoint) -> NSView? {
        let p = convert(point, from: superview), reach = 8*template.scale
        let area = textRect.insetBy(dx: -reach, dy: -reach)
        return area.contains(p) ? field : nil
    }
    /// Where the first letter is drawn, for tests of a jump-free commit.
    var firstBaseline: CGPoint {
        CGPoint(x: field.frame.minX-pad+anchor.x, y: field.frame.minY+field.firstBaseline-pad+anchor.y)
    }
    var result: (text: String, soft: [Int]) { field.result }
    /// Where the saved text goes. Empty lines at the end are dropped, so they
    /// may not push the rest off the middle of its box.
    func settled(_ text: String) -> CGPoint {
        guard let center else { return anchor }
        return CGPoint(x: anchor.x, y: center.y-labelSize(text, template.fontSize).height/2)
    }
}

final class LabelText: NSTextView {
    weak var owner: LabelEditor?
    private let size: CGFloat
    private(set) var pasted = false
    private let history = UndoManager()
    private let storage = NSTextStorage()
    let firstBaseline: CGFloat
    private let space: CGFloat
    override var undoManager: UndoManager? { history }
    // The paper behind this answers the Edit menu too. While a label is being
    // typed, undo and redo must stop here and change only the typing.
    @objc func undo(_ sender: Any?) { if history.canUndo { history.undo() } }
    @objc func redo(_ sender: Any?) { if history.canRedo { history.redo() } }
    private func typing(allows action: Selector?) -> Bool? {
        switch action {
        case #selector(undo(_:)): return history.canUndo
        case #selector(redo(_:)): return history.canRedo
        default: return nil
        }
    }
    override func validateMenuItem(_ item: NSMenuItem) -> Bool {
        typing(allows: item.action) ?? super.validateMenuItem(item)
    }
    override func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        typing(allows: item.action) ?? super.validateUserInterfaceItem(item)
    }

    init(size: CGFloat, wrap: CGFloat, color: NSColor) {
        self.size = size
        let font = NSFont.systemFont(ofSize: size)
        space = (" " as NSString).size(withAttributes: [.font: font]).width
        let style = LabelText.style(size, hang: 0)
        func layout(_ storage: NSTextStorage, _ width: CGFloat) -> (NSLayoutManager, NSTextContainer) {
            let manager = NSLayoutManager(), box = NSTextContainer(size: CGSize(width: width, height: 1e7))
            box.lineFragmentPadding = 0
            storage.addLayoutManager(manager)
            manager.addTextContainer(box)
            return (manager, box)
        }
        let sample = NSTextStorage(string: "X", attributes: [.font: font, .paragraphStyle: style])
        let (probe, box) = layout(sample, 1000*size)
        probe.ensureLayout(for: box)
        firstBaseline = probe.lineFragmentRect(forGlyphAt: 0, effectiveRange: nil).minY + probe.location(forGlyphAt: 0).y
        let (_, container) = layout(storage, wrap)
        super.init(frame: .zero, textContainer: container)
        textContainerInset = .zero
        drawsBackground = false
        isRichText = false; importsGraphics = false; allowsUndo = true
        isVerticallyResizable = false; isHorizontallyResizable = false
        // Substitutions would fight the list markers and change committed text.
        isAutomaticDashSubstitutionEnabled = false; isAutomaticQuoteSubstitutionEnabled = false
        isAutomaticTextReplacementEnabled = false; isAutomaticSpellingCorrectionEnabled = false
        isContinuousSpellCheckingEnabled = false; isGrammarCheckingEnabled = false
        usesFindBar = false; usesFontPanel = false
        insertionPointColor = color
        typingAttributes = [.font: font, .foregroundColor: color, .paragraphStyle: style]
    }
    override init(frame: NSRect, textContainer: NSTextContainer?) { fatalError() }
    required init?(coder: NSCoder) { fatalError() }

    private static func style(_ size: CGFloat, hang: CGFloat) -> NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = size*lineStep
        style.maximumLineHeight = size*lineStep
        style.headIndent = hang
        style.lineBreakMode = .byWordWrapping
        return style
    }

    func load(_ text: String, soft: [Int]) {
        let continued = Set(soft)
        var value = ""
        for (i, line) in text.components(separatedBy: "\n").enumerated() {
            if continued.contains(i) { value += line.drop { $0 == " " } }
            else { value += (i == 0 ? "" : "\n") + line }
        }
        storage.setAttributedString(NSAttributedString(string: value, attributes: typingAttributes))
        restyle()
        setSelectedRange(NSRange(location: storage.length, length: 0))
    }

    // Wrapped lines of a bullet line up with its text. Whole spaces reproduce
    // the same indent in the saved label.
    private func hang(_ line: String) -> Int {
        guard let marker = bullet(line) else { return 0 }
        let width = (marker as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: size)]).width
        return Int((width/space).rounded())
    }
    private func bullet(_ line: String) -> String? {
        let indent = line.prefix { $0 == " " }
        return line.dropFirst(indent.count).hasPrefix("• ") ? indent + "• " : nil
    }
    private func restyle() {
        let text = string as NSString
        storage.beginEditing()
        text.enumerateSubstrings(in: NSRange(location: 0, length: text.length), options: .byParagraphs) { line, _, whole, _ in
            self.storage.addAttribute(.paragraphStyle,
                value: Self.style(self.size, hang: CGFloat(self.hang(line ?? ""))*self.space), range: whole)
        }
        storage.endEditing()
        layoutManager!.ensureLayout(for: textContainer!)
    }
    override func didChangeText() {
        super.didChangeText()
        if !hasMarkedText() { restyle() }
        owner?.resize()
        needsDisplay = true
    }

    /// The widest line. After a Return the layout's own area is as wide as the
    /// column, which would move a centered label to the left.
    var width: CGFloat {
        let manager = layoutManager!
        manager.ensureLayout(for: textContainer!)
        var widest: CGFloat = 0
        manager.enumerateLineFragments(forGlyphRange: NSRange(location: 0, length: manager.numberOfGlyphs)) { _, used, _, _, _ in
            widest = max(widest, used.maxX)
        }
        return widest
    }
    var used: CGRect {
        var area = layoutManager!.usedRect(for: textContainer!)
        area.size.width = max(width, size*3)
        area.size.height = contentHeight
        return area
    }
    var contentHeight: CGFloat {
        max(size*lineStep, layoutManager!.usedRect(for: textContainer!).maxY, layoutManager!.extraLineFragmentRect.maxY)
    }

    /// The text as displayed. Soft lists the lines begun by wrapping.
    var result: (text: String, soft: [Int]) {
        let manager = layoutManager!, text = string as NSString
        var lines = [String](), soft = [Int]()
        text.enumerateSubstrings(in: NSRange(location: 0, length: text.length), options: .byParagraphs) { value, range, _, _ in
            guard range.length > 0 else { lines.append(""); return }
            let indent = String(repeating: " ", count: self.hang(value ?? ""))
            var first = true
            let glyphs = manager.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
            manager.enumerateLineFragments(forGlyphRange: glyphs) { _, _, _, part, _ in
                let chars = NSIntersectionRange(manager.characterRange(forGlyphRange: part, actualGlyphRange: nil), range)
                guard chars.length > 0 else { return }
                if !first { soft.append(lines.count) }
                lines.append((first ? "" : indent) + text.substring(with: chars))
                first = false
            }
        }
        while let last = lines.last {
            let kept = String(last.reversed().drop { $0.isWhitespace }.reversed())
            if kept.isEmpty { lines.removeLast() } else { lines[lines.count-1] = kept; break }
        }
        if lines.allSatisfy({ $0.allSatisfy { $0 == "•" || $0.isWhitespace } }) { return ("", []) }
        return (lines.joined(separator: "\n"), soft.filter { $0 < lines.count })
    }

    // Keep one kind of line break and no invisible characters in saved text.
    private func clean(_ value: String) -> String {
        var text = value.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\t", with: "    ")
        for other in ["\r", "\u{2028}", "\u{2029}", "\u{b}", "\u{c}"] { text = text.replacingOccurrences(of: other, with: "\n") }
        return String(String.UnicodeScalarView(text.unicodeScalars.filter { $0 == "\n" || $0.value >= 32 && $0.value != 127 }))
    }
    override func shouldChangeText(in range: NSRange, replacementString text: String?) -> Bool {
        if let text, storage.length - range.length + (text as NSString).length > labelLimit {
            // Refuse the change as a whole. Never drop part of it silently.
            NSSound.beep()
            owner?.refused()
            return false
        }
        return super.shouldChangeText(in: range, replacementString: text)
    }
    private func replace(_ range: NSRange, _ text: String) {
        guard shouldChangeText(in: range, replacementString: text) else { return }
        storage.replaceCharacters(in: range, with: NSAttributedString(string: text, attributes: typingAttributes))
        didChangeText()
    }
    private var line: NSRange {
        let text = string as NSString
        var range = text.lineRange(for: NSRange(location: selectedRange().location, length: 0))
        if range.length > 0, text.character(at: NSMaxRange(range)-1) == 10 { range.length -= 1 }
        return range
    }

    override func insertText(_ value: Any, replacementRange: NSRange) {
        let text = clean((value as? NSAttributedString)?.string ?? value as? String ?? "")
        super.insertText(text, replacementRange: replacementRange)
        guard text == " ", !hasMarkedText() else { return }
        let line = line, caret = selectedRange().location
        let start = (string as NSString).substring(with: NSRange(location: line.location, length: caret-line.location))
        let marker = start.drop { $0 == " " }
        if marker == "- " || marker == "* " {
            breakUndoCoalescing()
            replace(NSRange(location: caret-2, length: 1), "•")
            setSelectedRange(NSRange(location: caret, length: 0))
        }
    }
    override func insertNewline(_ sender: Any?) {
        breakUndoCoalescing()
        let line = line, value = (string as NSString).substring(with: line)
        guard let marker = bullet(value), selectedRange().location >= line.location + (marker as NSString).length else {
            insertText("\n", replacementRange: selectedRange())
            return
        }
        if value == marker { replace(line, "") }
        else { insertText("\n" + marker, replacementRange: selectedRange()) }
    }
    override func insertLineBreak(_ sender: Any?) { insertNewline(sender) }
    override func insertTab(_ sender: Any?) { indent(1) }
    override func insertBacktab(_ sender: Any?) { indent(-1) }
    private func indent(_ step: Int) {
        let text = string as NSString, chosen = selectedRange()
        var starts = [Int]()
        text.enumerateSubstrings(in: text.lineRange(for: chosen), options: [.byLines, .substringNotRequired]) { _, range, _, _ in
            starts.append(range.location)
        }
        if starts.isEmpty { starts = [chosen.location] }
        breakUndoCoalescing()
        history.beginUndoGrouping()
        var shift = 0, first = 0
        for start in starts {
            let at = start+shift
            if step > 0 {
                let before = storage.length
                replace(NSRange(location: at, length: 0), "    ")
                shift += storage.length-before
            } else {
                let rest = (string as NSString).substring(from: at)
                let count = min(4, rest.prefix { $0 == " " }.count)
                if count > 0 { replace(NSRange(location: at, length: count), "") }
                shift -= count
            }
            if start == starts[0] { first = shift }
        }
        history.endUndoGrouping()
        let start = max(starts[0], chosen.location+first)
        setSelectedRange(NSRange(location: start, length: max(0, chosen.length == 0 ? 0 : chosen.length+shift-first)))
    }

    override func paste(_ sender: Any?) {
        guard let text = NSPasteboard.general.string(forType: .string) else { return }
        noting { insertText(text, replacementRange: selectedRange()) }
    }
    // Control-Y puts back what Control-K cut, maybe from another label.
    override func yank(_ sender: Any?) {
        noting { super.yank(sender) }
    }
    // AppKit's own route for drops, services and other pasteboards.
    override func readSelection(from board: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        noting { super.readSelection(from: board, type: type) }
    }
    // A refused paste adds no words, so the label still counts as typed.
    private func noting<T>(_ insert: () -> T) -> T {
        let before = string
        defer { if string != before { pasted = true } }
        return insert()
    }
    override func cancelOperation(_ sender: Any?) { owner?.done() }
    override func complete(_ sender: Any?) { owner?.done() }
    override func resignFirstResponder() -> Bool {
        let ok = super.resignFirstResponder()
        // Keep the text if focus moves to another control. Wait for AppKit to
        // finish the change before removing this view. A triple-click gives the
        // focus straight back, and then the label stays open.
        if ok {
            DispatchQueue.main.async { [weak self] in
                guard let self, let owner = self.owner, owner.superview != nil, self.window?.firstResponder !== self else { return }
                owner.done()
            }
        }
        return ok
    }
    override func resetCursorRects() { addCursorRect(visibleRect, cursor: .iBeam) }
    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        if string.isEmpty {
            ("Label" as NSString).draw(at: CGPoint(x: 0, y: firstBaseline-NSFont.systemFont(ofSize: size).ascender), withAttributes: [
                .font: NSFont.systemFont(ofSize: size), .foregroundColor: NSColor.tertiaryLabelColor])
        }
    }
}
