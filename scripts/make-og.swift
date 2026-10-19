// Renders the social preview image (1200x630). Usage: swift scripts/make-og.swift app/icons/icon-1024.png website/public/og-image.png
import AppKit
let icon = NSImage(contentsOfFile: CommandLine.arguments[1])!
let W = 1200, H = 630
let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: W, pixelsHigh: H, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
NSColor(red: 0.969, green: 0.965, blue: 0.953, alpha: 1).setFill()
NSRect(x: 0, y: 0, width: W, height: H).fill()
let glow = NSGradient(colors: [NSColor(red: 0.95, green: 0.44, blue: 0.11, alpha: 0.20), NSColor(red: 0.95, green: 0.44, blue: 0.11, alpha: 0)])!
glow.draw(fromCenter: NSPoint(x: 1000, y: 560), radius: 0, toCenter: NSPoint(x: 1000, y: 560), radius: 520, options: [])
icon.draw(in: NSRect(x: 90, y: 330, width: 190, height: 190))
func text(_ s: String, _ size: CGFloat, _ weight: NSFont.Weight, _ color: NSColor, _ x: CGFloat, _ y: CGFloat) {
    s.draw(at: NSPoint(x: x, y: y), withAttributes: [.font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: color, .kern: -size * 0.02])
}
let ink = NSColor(red: 0.12, green: 0.118, blue: 0.106, alpha: 1)
text("EditAI", 120, .bold, ink, 300, 372)
text("Every camera in, one cut out.", 64, .semibold, ink, 90, 220)
text("Multi-camera editing that Claude can drive. Free for macOS.", 34, .regular, NSColor(red: 0.36, green: 0.35, blue: 0.31, alpha: 1), 90, 150)
text("editai.mdnlabs.dev", 30, .medium, NSColor(red: 0.91, green: 0.40, blue: 0.06, alpha: 1), 90, 70)
NSGraphicsContext.restoreGraphicsState()
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[2]))
