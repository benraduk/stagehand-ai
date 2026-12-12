// Renders the UI glyphs (white on transparent, 96px) from SVG sources with AppKit.
// Usage: swift scripts/make-ui-icons.swift app/assets/icons
import AppKit

let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "icons"
let stroke = "fill=\"none\" stroke=\"white\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\""
let fill = "fill=\"white\" stroke=\"none\""
let icons: [String: String] = [
  "undo": "<g \(stroke)><path d=\"M9 14L4 9l5-5\"/><path d=\"M4 9h10a6 6 0 010 12h-3\"/></g>",
  "redo": "<g \(stroke)><path d=\"M15 14l5-5-5-5\"/><path d=\"M20 9H10a6 6 0 000 12h3\"/></g>",
  "play": "<path \(fill) d=\"M7 4l13 8-13 8z\"/>",
  "pause": "<path \(fill) d=\"M7 4h4v16H7zM13 4h4v16h-4z\"/>",
  "skip_back": "<g \(stroke)><path d=\"M6 5v14M18 6l-9 6 9 6z\"/></g>",
  "skip_next": "<g \(stroke)><path d=\"M18 5v14M6 6l9 6-9 6z\"/></g>",
  "plus": "<g \(stroke)><path d=\"M12 5v14M5 12h14\"/></g>",
  "x": "<g \(stroke)><path d=\"M6 6l12 12M18 6L6 18\"/></g>",
  "check": "<path fill=\"none\" stroke=\"white\" stroke-width=\"3\" stroke-linecap=\"round\" stroke-linejoin=\"round\" d=\"M5 12.5l4.5 4.5L19 7.5\"/>",
  "back": "<g \(stroke)><path d=\"M15 6l-6 6 6 6\"/></g>",
  "upload": "<g \(stroke)><path d=\"M12 16V4M7 9l5-5 5 5M5 20h14\"/></g>",
  "zoom_in": "<g \(stroke)><circle cx=\"11\" cy=\"11\" r=\"6\"/><path d=\"M21 21l-5-5M11 8v6M8 11h6\"/></g>",
  "zoom_out": "<g \(stroke)><circle cx=\"11\" cy=\"11\" r=\"6\"/><path d=\"M21 21l-5-5M8 11h6\"/></g>",
  "folder": "<g \(stroke)><path d=\"M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z\"/></g>",
  "xlogo": "<path \(fill) d=\"M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z\"/>",
  "github": "<path \(fill) d=\"M12 .5a11.5 11.5 0 0 0-3.64 22.41c.58.1.79-.25.79-.56v-2c-3.2.7-3.87-1.37-3.87-1.37-.52-1.33-1.28-1.69-1.28-1.69-1.04-.71.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.76 2.7 1.25 3.36.96.1-.75.4-1.25.73-1.54-2.55-.29-5.24-1.28-5.24-5.69 0-1.26.45-2.28 1.18-3.09-.12-.29-.51-1.46.11-3.05 0 0 .97-.31 3.17 1.18a11 11 0 0 1 5.77 0c2.2-1.49 3.17-1.18 3.17-1.18.62 1.59.23 2.76.11 3.05.74.81 1.18 1.83 1.18 3.09 0 4.42-2.69 5.39-5.25 5.68.41.36.78 1.06.78 2.14v3.17c0 .31.21.67.8.56A11.5 11.5 0 0 0 12 .5Z\"/>",
  "chev_down": "<g \(stroke)><path d=\"M6 9l6 6 6-6\"/></g>",
  "chev_right": "<g \(stroke)><path d=\"M9 6l6 6-6 6\"/></g>",
  "split": "<g \(stroke)><circle cx=\"6\" cy=\"6\" r=\"3\"/><circle cx=\"6\" cy=\"18\" r=\"3\"/><path d=\"M20 4L8.1 15.9M14.5 14.5L20 20M8.1 8.1L12 12\"/></g>",
  "trash": "<g \(stroke)><path d=\"M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 002 2h6a2 2 0 002-2l1-12M9 7V4h6v3\"/></g>",
  "sync": "<g \(stroke)><path d=\"M20 11a8 8 0 00-14.9-3M4 4v4h4M4 13a8 8 0 0014.9 3M20 20v-4h-4\"/></g>",
  "speaker": "<g \(stroke)><path d=\"M4 9v6h4l5 4V5L8 9zM16.5 8.5a5 5 0 010 7M19 6a8.5 8.5 0 010 12\"/></g>",
  "wand": "<g \(stroke)><path d=\"M12 3l1.8 4.7L18.5 9.5l-4.7 1.8L12 16l-1.8-4.7L5.5 9.5l4.7-1.8zM19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8zM5 15l.6 1.4L7 17l-1.4.6L5 19l-.6-1.4L3 17l1.4-.6z\"/></g>",
  "camera": "<g \(stroke)><rect x=\"3\" y=\"7\" width=\"14\" height=\"10\" rx=\"2\"/><path d=\"M17 11l4-2.5v7L17 13\"/></g>",
  "fit": "<g \(stroke)><path d=\"M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5\"/></g>",
  "film": "<g \(stroke)><rect x=\"3\" y=\"4\" width=\"18\" height=\"16\" rx=\"2.5\"/><path d=\"M8 4v16M16 4v16M3 9h5M3 15h5M16 9h5M16 15h5\"/></g>",
]
try? FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true)
let S = 96
for (name, body) in icons {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"\(S)\" height=\"\(S)\" viewBox=\"0 0 24 24\">\(body)</svg>"
    guard let img = NSImage(data: svg.data(using: .utf8)!) else { print("failed \(name)"); continue }
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: S, pixelsHigh: S, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    img.draw(in: NSRect(x: 0, y: 0, width: S, height: S))
    NSGraphicsContext.restoreGraphicsState()
    try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: "\(out)/\(name).png"))
}
print("wrote \(icons.count) icons")
