import AppKit
import ApplicationServices

// A single ephemeral result for a human loop. Never put this on the layer,
// clipboard, ledger, or session files. The center is in Quartz display points.
struct ControlName: Equatable, Sendable {
    let app: String
    let role: String
    let label: String
    var message: [String: String] { ["app":app, "role":role, "label":label] }

    static let roles = ["AXButton":"button", "AXLink":"link", "AXCheckBox":"checkbox",
                        "AXRadioButton":"radio button", "AXPopUpButton":"pop-up button",
                        "AXMenuButton":"menu button", "AXSwitch":"switch"]
    static func short(_ value: String?) -> String? {
        guard let value, value.utf8.count <= 192,
              value.rangeOfCharacter(from:.controlCharacters) == nil,
              !value.unicodeScalars.contains(where: { $0.properties.generalCategory == .format }),
              !value.contains("@"), !value.contains("/"), !value.contains("://"),
              !value.lowercased().contains("www.") else { return nil }
        let s = value.trimmingCharacters(in:.whitespaces)
        return !s.isEmpty && s.count <= 48 ? s : nil
    }

    static func make(_ app:String, _ role:String, _ title:String?) -> ControlName? {
        guard let kind = roles[role], let name = short(app), let label = short(title) else { return nil }
        return ControlName(app:name, role:kind, label:label)
    }

    static func quartz(_ cocoa: CGPoint, primaryTop: CGFloat) -> CGPoint {
        CGPoint(x:cocoa.x, y:primaryTop - cocoa.y)
    }

    static func lookup(at point:CGPoint, below window:CGWindowID, deadline:CFTimeInterval) -> ControlName? {
        guard CACurrentMediaTime() < deadline, AXIsProcessTrusted(),
              let windows = CGWindowListCopyWindowInfo([.optionOnScreenBelowWindow, .excludeDesktopElements],
                                                      window) as? [[String:Any]] else { return nil }
        // Never fall through an inaccessible or overlapping window to another app.
        guard let front = windows.first(where: { row in
            guard (row[kCGWindowAlpha as String] as? NSNumber)?.doubleValue != 0,
                  let rect = row[kCGWindowBounds as String] as? NSDictionary,
                  let bounds = CGRect(dictionaryRepresentation:rect) else { return false }
            return bounds.contains(point)
        }), let pid = front[kCGWindowOwnerPID as String] as? Int32, pid > 0, pid != getpid(),
            let owner = short(front[kCGWindowOwnerName as String] as? String),
            CACurrentMediaTime() < deadline else { return nil }

        let app = AXUIElementCreateApplication(pid)
        guard AXUIElementSetMessagingTimeout(app,0.04) == .success else { return nil }
        var found: AXUIElement?
        guard AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &found) == .success,
              var node = found else { return nil }
        // Walk only through decorative children of an actionable element.
        // Never ask for AXValue, selected text, document URLs, or window titles.
        for _ in 0..<4 {
            var actual: pid_t = 0
            guard CACurrentMediaTime() < deadline, AXUIElementGetPid(node,&actual) == .success,
                  actual == pid, AXUIElementSetMessagingTimeout(node,0.035) == .success else { return nil }
            func attribute(_ key:String) -> CFTypeRef? {
                guard CACurrentMediaTime() < deadline else { return nil }
                var value:CFTypeRef?
                guard AXUIElementCopyAttributeValue(node,key as CFString,&value) == .success else { return nil }
                return value
            }
            guard let role = attribute(kAXRoleAttribute) as? String else { return nil }
            if roles[role] != nil {
                let title = attribute(kAXTitleAttribute) as? String
                let label = (title ?? "").isEmpty ? attribute(kAXDescriptionAttribute) as? String : title
                return make(owner,role,label)
            }
            guard ["AXStaticText","AXImage","AXGroup"].contains(role),
                  let parent = attribute(kAXParentAttribute),
                  CFGetTypeID(parent) == AXUIElementGetTypeID() else { return nil }
            node = parent as! AXUIElement
        }
        return nil
    }
}

@MainActor
final class CircleLookup {
    var enabled = false { didSet { clear() } }
    private let queue = DispatchQueue(label:"grapho.circled-control",qos:.userInitiated)
    private var generation = 0
    private var result:ControlName?
    private var pending = false
    private var revision = -1
    private var token = ""
    private var deadline:CFTimeInterval = 0
    // Installed only by offscreen tests. No lookup runs on other apps in diagnostics.
    var sample: ((CGPoint) -> ControlName?)?

    func clear() {
        generation &+= 1
        revision = -1
        token = ""
        pending = false
        result = nil
    }

    func identify(_ owner:SketchApp) {
        guard enabled, !owner.usingApp, let stage = owner.overlayWindow, let link = owner.canvasLink,
              let loop = owner.overlay.latestLoop else { return }
        let point = CGPoint(x:loop.midX,y:loop.midY)
        guard owner.overlay.bounds.contains(point), owner.reservedControls?.contains(point) != true else { return }
        clear()
        revision = owner.overlay.revision
        token = link.token
        if owner.isTesting {
            result = sample?(point)
            return
        }
        guard let top = NSScreen.screens.first?.frame.maxY, stage.windowNumber > 0 else { return }
        let cocoa = stage.convertPoint(toScreen:owner.overlay.convert(point,to:nil))
        let global = ControlName.quartz(cocoa,primaryTop:top)
        let window = CGWindowID(stage.windowNumber), epoch = generation
        let until = CACurrentMediaTime() + 0.12
        pending = true
        deadline = until
        queue.async { [weak self] in
            let name = ControlName.lookup(at:global,below:window,deadline:until)
            DispatchQueue.main.async { [weak self] in
                guard let self, self.generation == epoch else { return }
                self.pending = false
                if CACurrentMediaTime() <= until { self.result = name }
            }
        }
    }

    func enrich(_ mark:inout Message, revision:Int, token:String) {
        guard enabled, mark["loop"] as? Bool == true, revision == self.revision, token == self.token else { return }
        if pending && CACurrentMediaTime() < deadline { mark["identifying"] = true }
        if let result { mark["control"] = result.message }
    }
}

extension SketchApp {
    @objc func toggleControlNames() {
        guard let stage = overlayWindow, !finishing, !switching else { return }
        if circleLookup.enabled {
            circleLookup.enabled = false
            syncAgentMenus()
            refresh()
            return
        }
        guard let link = canvasLink, !isTesting else {
            note("Resume drawing and turn on Co-draw first.")
            return
        }
        if usingApp { interact() }
        let alert = NSAlert()
        let trusted = AXIsProcessTrusted()
        alert.messageText = trusted ? "Share circled control names?" : "Allow Grapho in Accessibility"
        alert.informativeText = trusted ?
            "Until you leave Screen or pause Co-draw, each new circle can share the app, control type and short label with connected agents and their providers. Labels can be private. Grapho reads no field values or pixels for this." :
            "In System Settings, turn on Grapho under Privacy & Security → Accessibility. Come back and choose Identify circled controls again to share names for this Screen session."
        alert.addButton(withTitle:trusted ? "Share for this screen" : "Request access")
        alert.addButton(withTitle:"Cancel").keyEquivalent = "\u{1b}"
        alert.beginSheetModal(for:stage) { [weak self] response in
            guard let self, response == .alertFirstButtonReturn, self.overlayWindow === stage,
                  self.canvasLink === link, !self.usingApp, !self.finishing else { return }
            guard trusted && AXIsProcessTrusted() else {
                // Let the user click the macOS prompt through the overlay.
                self.interact()
                let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
                _ = AXIsProcessTrustedWithOptions([key:true] as CFDictionary)
                return
            }
            self.circleLookup.enabled = true
            self.syncAgentMenus()
            self.refresh()
        }
    }
}
