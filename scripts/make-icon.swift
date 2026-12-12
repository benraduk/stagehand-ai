// Renders the Stagehand app icon (1024x1024) with CoreGraphics.
// Usage: swift scripts/make-icon.swift app/icons/icon-1024.png
import AppKit
import CoreGraphics

let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "icon-1024.png"
let S = 1024
let cs = CGColorSpace(name: CGColorSpace.sRGB)!
guard let ctx = CGContext(data: nil, width: S, height: S, bitsPerComponent: 8, bytesPerRow: 0, space: cs,
                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { fatalError("ctx") }

func color(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) -> CGColor {
    CGColor(colorSpace: cs, components: [r / 255, g / 255, b / 255, a])!
}

// macOS icon grid: 824pt tile centred in the 1024pt canvas
let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
let radius: CGFloat = 186
let shape = CGPath(roundedRect: tile, cornerWidth: radius, cornerHeight: radius, transform: nil)

ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -14), blur: 26, color: color(0, 0, 0, 0.35))
ctx.addPath(shape)
ctx.setFillColor(color(50, 48, 45))
ctx.fillPath()
ctx.restoreGState()

// warm gray gradient
ctx.saveGState()
ctx.addPath(shape)
ctx.clip()
let grad = CGGradient(colorsSpace: cs, colors: [color(74, 71, 66), color(46, 44, 41), color(30, 29, 27)] as CFArray, locations: [0, 0.55, 1])!
ctx.drawLinearGradient(grad, start: CGPoint(x: 300, y: 924), end: CGPoint(x: 720, y: 100), options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
let sheen = CGGradient(colorsSpace: cs, colors: [color(255, 255, 255, 0.16), color(255, 255, 255, 0)] as CFArray, locations: [0, 1])!
ctx.drawLinearGradient(sheen, start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 560), options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
ctx.restoreGState()

ctx.saveGState()
ctx.addPath(CGPath(roundedRect: tile.insetBy(dx: 1.5, dy: 1.5), cornerWidth: radius - 1.5, cornerHeight: radius - 1.5, transform: nil))
ctx.setStrokeColor(color(255, 255, 255, 0.22))
ctx.setLineWidth(3)
ctx.strokePath()
ctx.restoreGState()

// the mark: a video frame cut in two by a diagonal slash; the right half is pushed up in orange
let frame = CGRect(x: 232, y: 352, width: 560, height: 320)
let fr: CGFloat = 54
let framePath = CGPath(roundedRect: frame, cornerWidth: fr, cornerHeight: fr, transform: nil)
// slash: from top (x≈560) to bottom (x≈464)
func halfPlane(left: Bool) -> CGPath {
    let p = CGMutablePath()
    let topX: CGFloat = 574, botX: CGFloat = 450
    if left {
        p.move(to: CGPoint(x: 0, y: 1024)); p.addLine(to: CGPoint(x: topX - 12, y: 1024))
        p.addLine(to: CGPoint(x: botX - 12, y: 0)); p.addLine(to: CGPoint(x: 0, y: 0))
    } else {
        p.move(to: CGPoint(x: topX + 12, y: 1024)); p.addLine(to: CGPoint(x: 1024, y: 1024))
        p.addLine(to: CGPoint(x: 1024, y: 0)); p.addLine(to: CGPoint(x: botX + 12, y: 0))
    }
    p.closeSubpath()
    return p
}
// left half: soft white
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -10), blur: 22, color: color(0, 0, 0, 0.4))
ctx.addPath(framePath); ctx.clip()
ctx.addPath(halfPlane(left: true)); ctx.clip()
ctx.setFillColor(color(244, 241, 234))
ctx.fill(frame)
ctx.restoreGState()
// right half: orange, nudged up and right
ctx.saveGState()
ctx.translateBy(x: 14, y: 20)
ctx.setShadow(offset: CGSize(width: 0, height: -10), blur: 22, color: color(120, 40, 0, 0.5))
ctx.addPath(framePath); ctx.clip()
ctx.addPath(halfPlane(left: false)); ctx.clip()
let og = CGGradient(colorsSpace: cs, colors: [color(255, 150, 80), color(242, 113, 28)] as CFArray, locations: [0, 1])!
ctx.drawLinearGradient(og, start: CGPoint(x: 560, y: 700), end: CGPoint(x: 800, y: 340), options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
ctx.restoreGState()

// play triangle on the orange half
ctx.saveGState()
ctx.setFillColor(color(255, 255, 255, 0.95))
let tri = CGMutablePath()
tri.move(to: CGPoint(x: 640, y: 450)); tri.addLine(to: CGPoint(x: 640, y: 574)); tri.addLine(to: CGPoint(x: 748, y: 512)); tri.closeSubpath()
ctx.addPath(tri); ctx.fillPath()
ctx.restoreGState()

guard let img = ctx.makeImage() else { fatalError("img") }
let rep = NSBitmapImageRep(cgImage: img)
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out))
print("wrote \(out)")
