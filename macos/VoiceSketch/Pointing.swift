import AppKit

/// The display overlay owns these contacts only while it is the key window.
/// Ink and pointer motion use relative physical distances, preserving circles.
struct ScreenGesture {
    struct Finger {
        let id: AnyHashable
        let position: CGPoint
        let size: CGSize
    }
    enum Action {
        case none, begin(CGPoint, CGPoint), draw(CGPoint), aim(CGPoint), finish, cancel
    }
    private enum Phase {
        case idle
        case ready(Finger, CGPoint)
        case ink(Finger, CGPoint)
        case moving(AnyHashable, AnyHashable, CGPoint, CGPoint)
        case blocked
    }
    private var phase = Phase.idle

    var drawing: Bool {
        if case .ink = phase { return true }
        return false
    }

    mutating func reset() { phase = .idle }

    mutating func accept(_ fingers: [Finger], pointer: CGPoint, bounds: CGRect,
                         cancelled: Bool = false) -> Action {
        let wasDrawing = drawing
        if cancelled || fingers.isEmpty {
            phase = .idle
            return wasDrawing ? (cancelled ? .cancel : .finish) : .none
        }
        if case .blocked = phase { return .none }
        guard !bounds.isEmpty, fingers.count <= 2,
              fingers.allSatisfy({ $0.position.x.isFinite && $0.position.y.isFinite }) else {
            phase = .blocked
            return wasDrawing ? .cancel : .none
        }
        let f = fingers[0]
        let ratio = f.size.width > 0 && f.size.height > 0 ? f.size.height / f.size.width : 0.625
        func position(_ point: CGPoint, from start: CGPoint, at origin: CGPoint, gain: CGFloat) -> CGPoint {
            let width = min(bounds.width, bounds.height / ratio) * gain
            let x = origin.x + (point.x - start.x) * width
            let y = origin.y - (point.y - start.y) * width * ratio
            return CGPoint(x: max(bounds.minX, min(x, bounds.maxX)),
                           y: max(bounds.minY, min(y, bounds.maxY)))
        }

        if fingers.count == 2 {
            let g = fingers[1]
            let midpoint = CGPoint(x: (f.position.x+g.position.x)/2, y: (f.position.y+g.position.y)/2)
            if case let .moving(a,b,last,tip) = phase,
               (a == f.id && b == g.id) || (a == g.id && b == f.id) {
                let next = position(midpoint, from: last, at: tip, gain: 1.65)
                phase = .moving(a,b,midpoint,next)
                return next == tip ? .none : .aim(next)
            }
            let tip: CGPoint
            switch phase {
            case .ready(_,let anchor), .ink(_,let anchor): tip = anchor
            default: tip = pointer
            }
            phase = .moving(f.id,g.id,midpoint,tip)
            return wasDrawing ? .finish : .none
        }

        switch phase {
        case .idle:
            // Plain trackpad travel is cursor movement, just like on paper.
            // A click-drag uses mouseDown. Only a two-to-one lift arms touch ink.
            return .none
        case let .moving(a,b,_,tip):
            // Lift either finger to switch from aiming to drawing. Discard
            // small release jitter so lifting both fingers leaves no dot.
            phase = (a == f.id || b == f.id) ? .ready(f,tip) : .blocked
        case let .ready(first,anchor):
            guard first.id == f.id else { phase = .blocked; return .none }
            let tip = position(f.position, from: first.position, at: anchor, gain: 0.72)
            guard hypot(tip.x-anchor.x,tip.y-anchor.y) >= 5 else { return .none }
            phase = .ink(f,tip)
            return .begin(anchor,tip)
        case let .ink(last,tip):
            guard last.id == f.id else { phase = .blocked; return .cancel }
            let next = position(f.position, from: last.position, at: tip, gain: 0.72)
            phase = .ink(f,next)
            return next == tip ? .none : .draw(next)
        case .blocked: break
        }
        return .none
    }
}
