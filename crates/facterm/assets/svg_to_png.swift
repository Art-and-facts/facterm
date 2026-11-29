// Renders assets/icon.svg to a 1024 px PNG (macOS 14+, AppKit reads SVG).
//   swift svg_to_png.swift icon.svg out.png square   -> full-bleed square (Windows, Linux)
//   swift svg_to_png.swift icon.svg out.png macos    -> Apple icon grid: 824 px rounded
//                                                       square with margins and shadow
// The SVG draws the glyphs as holes in a black square; they are filled white.
import AppKit

let args = CommandLine.arguments
guard args.count == 4, let svg = NSImage(contentsOfFile: args[1]) else {
    FileHandle.standardError.write("usage: svg_to_png <in.svg> <out.png> square|macos\n".data(using: .utf8)!)
    exit(2)
}
let size = 1024
let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size,
                           bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                           colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
NSGraphicsContext.current!.imageInterpolation = .high
let full = NSRect(x: 0, y: 0, width: size, height: size)
let tile: NSRect
if args[3] == "macos" {
    tile = NSRect(x: 100, y: 100, width: 824, height: 824)
    let path = NSBezierPath(roundedRect: tile, xRadius: 185.4, yRadius: 185.4)
    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    shadow.shadowOffset = NSSize(width: 0, height: -10)
    shadow.shadowBlurRadius = 20
    shadow.shadowColor = NSColor.black.withAlphaComponent(0.3)
    shadow.set()
    NSColor.white.setFill()
    path.fill()
    NSGraphicsContext.restoreGraphicsState()
    path.addClip()
} else {
    tile = full
    NSColor.white.setFill()
    tile.fill()
}
svg.draw(in: tile, from: .zero, operation: .sourceOver, fraction: 1.0)
NSGraphicsContext.restoreGraphicsState()
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: args[2]))
