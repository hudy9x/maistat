// Draws the app icon and packs it into maistat.icns:  swift assets/make-icon.swift
// Drawn on a 1024 pt canvas following the macOS icon grid (824 pt body, y up).
import AppKit
import SwiftUI

func c(_ v: Int, _ a: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat(v >> 16 & 255) / 255, green: CGFloat(v >> 8 & 255) / 255, blue: CGFloat(v & 255) / 255, alpha: a)
}
func squircle(_ r: CGRect, _ radius: CGFloat) -> NSBezierPath {
    NSBezierPath(cgPath: Path(roundedRect: r, cornerRadius: radius, style: .continuous).cgPath)
}
/// Rect with different left and right corner radii.
func block(_ r: CGRect, _ left: CGFloat, _ right: CGFloat) -> NSBezierPath {
    let p = CGMutablePath()
    p.move(to: CGPoint(x: r.minX + left, y: r.minY))
    p.addArc(tangent1End: CGPoint(x: r.maxX, y: r.minY), tangent2End: CGPoint(x: r.maxX, y: r.maxY), radius: right)
    p.addArc(tangent1End: CGPoint(x: r.maxX, y: r.maxY), tangent2End: CGPoint(x: r.minX, y: r.maxY), radius: right)
    p.addArc(tangent1End: CGPoint(x: r.minX, y: r.maxY), tangent2End: CGPoint(x: r.minX, y: r.minY), radius: left)
    p.addArc(tangent1End: CGPoint(x: r.minX, y: r.minY), tangent2End: CGPoint(x: r.maxX, y: r.minY), radius: left)
    p.closeSubpath()
    return NSBezierPath(cgPath: p)
}
/// Shadow sizes are in device pixels, so they need the scale passed in.
func shadowed(_ color: NSColor, dy: CGFloat, blur: CGFloat, _ k: CGFloat, _ draw: () -> Void) {
    NSGraphicsContext.saveGraphicsState()
    let s = NSShadow()
    s.shadowColor = color; s.shadowOffset = NSSize(width: 0, height: -dy * k); s.shadowBlurRadius = blur * k
    s.set(); draw()
    NSGraphicsContext.restoreGraphicsState()
}

func meter(_ r: CGRect, fill: CGFloat, thumb: CGFloat, gap: CGFloat, outer: CGFloat, inner: CGFloat, stripes: Bool, _ k: CGFloat) {
    let used = CGRect(x: r.minX, y: r.minY, width: r.width * fill, height: r.height)
    let path = block(used, outer, inner)
    shadowed(c(0x1cc53c, 0.45), dy: 14, blur: 54, k) { c(0x1cc53c).setFill(); path.fill() }
    NSGraphicsContext.saveGraphicsState()
    path.addClip()
    NSGradient(starting: c(0x17bf38), ending: c(0x36ea69))!.draw(in: used, angle: 0)
    if stripes {
        let s = NSBezierPath(); s.lineWidth = 9
        let lean = used.height * 0.27
        for x in stride(from: used.minX, to: used.maxX + lean, by: 42) {
            s.move(to: CGPoint(x: x, y: used.minY)); s.line(to: CGPoint(x: x - lean, y: used.maxY))
        }
        c(0xffffff, 0.26).setStroke(); s.stroke()
    }
    NSGraphicsContext.restoreGraphicsState()

    let t = CGRect(x: used.maxX + gap, y: r.minY + r.height * 0.09, width: thumb, height: r.height * 0.82)
    c(0x7fb08d).setFill(); squircle(t, thumb / 2).fill()
    let rest = CGRect(x: t.maxX + gap, y: r.minY, width: r.maxX - t.maxX - gap, height: r.height)
    c(0xd3d3dc).setFill(); block(rest, inner, outer).fill()
}

func icon(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        .retagging(with: .sRGB)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let k = CGFloat(px) / 1024
    NSGraphicsContext.current!.cgContext.scaleBy(x: k, y: k)

    // Frame: the light rounded card.
    let body = squircle(CGRect(x: 100, y: 100, width: 824, height: 824), 200)
    shadowed(c(0x1c2030, 0.32), dy: 12, blur: 26, k) { c(0xececf1).setFill(); body.fill() }
    NSGradient(starting: c(0xe6e6ec), ending: c(0xf7f7fa))!.draw(in: body, angle: 90)

    if px <= 32 {
        // Bars turn to mush this small; keep the frame and one bold meter.
        meter(CGRect(x: 208, y: 336, width: 608, height: 352), fill: 0.56, thumb: 44, gap: 30, outer: 60, inner: 100, stripes: false, k)
    } else {
        meter(CGRect(x: 220, y: 226, width: 584, height: 262), fill: 0.57, thumb: 20, gap: 20, outer: 40, inner: 88, stripes: true, k)
        let bars: [(CGFloat, NSColor)] = [
            (0.34, c(0xcfcfd8)), (0.52, c(0xcfcfd8)), (0.40, c(0xcfcfd8)), (0.64, c(0xb4d6be)),
            (0.50, c(0x86d99b)), (0.80, c(0x4fd873)), (1.00, c(0x1fca42)),
        ]
        for (i, (h, color)) in bars.enumerated() {
            color.setFill()
            squircle(CGRect(x: 220 + CGFloat(i) * 90, y: 562, width: 44, height: 236 * h), 22).fill()
        }
    }
    NSGraphicsContext.current!.flushGraphics()
    return rep.representation(using: .png, properties: [:])!
}

let here = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let set = FileManager.default.temporaryDirectory.appendingPathComponent("maistat-\(getpid()).iconset")
try FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)
for pt in [16, 32, 128, 256, 512] {
    try icon(pt).write(to: set.appendingPathComponent("icon_\(pt)x\(pt).png"))
    try icon(pt * 2).write(to: set.appendingPathComponent("icon_\(pt)x\(pt)@2x.png"))
}
let p = Process()
p.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
p.arguments = ["-c", "icns", set.path, "-o", here.appendingPathComponent("maistat.icns").path]
try p.run(); p.waitUntilExit()
try FileManager.default.removeItem(at: set)
exit(p.terminationStatus)
