#!/usr/bin/swift
// swift tools/icon.swift build/Grapho.icns [preview.png]
import AppKit

let space = CGColorSpace(name: CGColorSpace.sRGB)!
func color(_ rgb: Int, _ alpha: CGFloat = 1) -> CGColor {
    let values = [16, 8, 0].map { CGFloat(rgb >> $0 & 255) / 255 }
    return CGColor(colorSpace: space, components: values + [alpha])!
}

// Two cubic arcs per corner keep the curvature continuous into the paper edge.
func sheet() -> CGPath {
    let path = CGMutablePath()
    path.move(to: CGPoint(x: 512, y: 100))
    for index in 0..<4 {
        let spin = CGAffineTransform(translationX: 512, y: 512)
            .rotated(by: CGFloat(index) * .pi/2).translatedBy(x: -512, y: -512)
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: y).applying(spin) }
        path.addLine(to: p(631, 100))
        path.addCurve(to: p(867, 157), control1: p(767, 100), control2: p(815, 105))
        path.addCurve(to: p(924, 393), control1: p(919, 209), control2: p(924, 257))
        path.addLine(to: p(924, 512))
    }
    path.closeSubpath()
    return path
}

// Lowercase gamma, drawn as one ribbon with a loop below the writing line.
// The wide shoulder and tapered return are legible even in the smallest icon.
func gammaMark() -> CGPath {
    let path = CGMutablePath()
    path.move(to: CGPoint(x: 215,y: 424))
    func c(_ x1: CGFloat, _ y1: CGFloat, _ x2: CGFloat, _ y2: CGFloat, _ x: CGFloat, _ y: CGFloat) {
        path.addCurve(to: CGPoint(x:x, y:y), control1: CGPoint(x:x1,y:y1), control2: CGPoint(x:x2,y:y2))
    }
    c(239, 337, 289, 273, 355, 273)
    c(437, 273, 474, 365, 493, 526)
    c(536, 435, 615, 298, 704, 256)
    c(745, 237, 803, 248, 812, 277)
    c(817, 293, 801, 305, 782, 314)
    c(664, 366, 564, 487, 508, 596)
    c(526, 709, 499, 802, 430, 802)
    c(392, 802, 364, 773, 373, 723)
    c(381, 679, 402, 646, 424, 608)
    c(399, 460, 365, 377, 309, 377)
    c(279, 377, 262, 406, 241, 435)
    c(232, 448, 210, 445, 215, 424)
    path.closeSubpath()
    path.move(to: CGPoint(x: 441,y: 668))
    c(420, 705, 403, 751, 425, 753)
    c(442, 754, 451, 719, 441, 668)
    path.closeSubpath()
    return path
}

func png(_ size: Int) throws -> Data {
    let s = CGFloat(size) / 1024
    let ctx = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8,
                        bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.translateBy(x: 0, y: CGFloat(size))
    ctx.scaleBy(x: s, y: -s)
    func wash(_ path: CGPath, _ first: Int, _ last: Int, depth: CGFloat) {
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: -depth*s), blur: depth*1.7*s, color: color(0x15211C, 0.28))
        ctx.addPath(path)
        ctx.setFillColor(color(last))
        ctx.fillPath()
        ctx.restoreGState()
        let bounds = path.boundingBoxOfPath
        ctx.saveGState()
        ctx.addPath(path)
        ctx.clip()
        let gradient = CGGradient(colorsSpace: space, colors: [color(first), color(last)] as CFArray, locations: nil)!
        ctx.drawLinearGradient(gradient, start: CGPoint(x: bounds.midX, y: bounds.minY),
                               end: CGPoint(x: bounds.maxX, y: bounds.maxY), options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        ctx.restoreGState()
    }
    let page = sheet()
    wash(page, 0x365DC9, 0x142F80, depth: 13)
    ctx.saveGState()
    ctx.addPath(page)
    ctx.clip()
    ctx.addPath(page)
    ctx.setStrokeColor(color(0xFFFFFF, 0.24))
    ctx.setLineWidth(9)
    ctx.strokePath()
    ctx.restoreGState()
    ctx.addPath(gammaMark())
    ctx.setFillColor(color(0xFFF9ED))
    ctx.drawPath(using: .eoFill)
    let bitmap = NSBitmapImageRep(cgImage: ctx.makeImage()!)
    return bitmap.representation(using: .png, properties: [:])!
}

let args = CommandLine.arguments
guard (2...3).contains(args.count), args[1].hasSuffix(".icns") else {
    fputs("Usage: swift tools/icon.swift output.icns [preview.png]\n", stderr)
    exit(2)
}
let target = URL(fileURLWithPath: args[1])
let manager = FileManager.default
let icons = target.deletingLastPathComponent().appendingPathComponent(UUID().uuidString + ".iconset")
try manager.createDirectory(at: icons, withIntermediateDirectories: true)
defer { try? manager.removeItem(at: icons) }
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = "icon_\(size)x\(size)" + (scale == 2 ? "@2x" : "") + ".png"
        let data = try png(size * scale)
        try data.write(to: icons.appendingPathComponent(name))
        if args.count == 3 && size == 512 && scale == 1 {
            try data.write(to: URL(fileURLWithPath: args[2]), options: .atomic)
        }
    }
}
let pack = Process()
pack.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
pack.arguments = ["-c", "icns", "-o", target.path, icons.path]
try pack.run()
pack.waitUntilExit()
guard pack.terminationStatus == 0 else { exit(pack.terminationStatus) }
