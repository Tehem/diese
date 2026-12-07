// Dessine l'icône de Dièse.  Usage : swift macos/icon.swift sortie.png
import AppKit

let size = 1024
let bitmap = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
    samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)

func rgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: r / 255, green: g / 255, blue: b / 255, alpha: a)
}

// Tuile au format des icônes macOS : 824 px centrés dans 1024.
let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186)

NSGraphicsContext.saveGraphicsState()
let drop = NSShadow()
drop.shadowColor = rgb(0, 0, 0, 0.30)
drop.shadowBlurRadius = 28
drop.shadowOffset = NSSize(width: 0, height: -14)
drop.set()
rgb(70, 52, 190).setFill()
tile.fill()
NSGraphicsContext.restoreGraphicsState()

NSGradient(starting: rgb(58, 40, 160), ending: rgb(130, 98, 245))!.draw(in: tile, angle: 90)

// Le signe ♯ : deux hampes droites, deux barres épaisses qui montent.
let sharp = NSBezierPath()
for x in [392.0, 584.0] {
    let lift = x > 500 ? 34.0 : 0.0
    sharp.append(NSBezierPath(roundedRect: NSRect(x: x, y: 232 + lift, width: 48, height: 526), xRadius: 10, yRadius: 10))
}
for y in [352.0, 562.0] {
    let bar = NSBezierPath()
    bar.move(to: NSPoint(x: 292, y: y))
    bar.line(to: NSPoint(x: 732, y: y + 92))
    bar.line(to: NSPoint(x: 732, y: y + 184))
    bar.line(to: NSPoint(x: 292, y: y + 92))
    bar.close()
    sharp.append(bar)
}
NSGraphicsContext.saveGraphicsState()
let glow = NSShadow()
glow.shadowColor = rgb(20, 10, 70, 0.35)
glow.shadowBlurRadius = 20
glow.shadowOffset = NSSize(width: 0, height: -10)
glow.set()
NSColor.white.setFill()
sharp.windingRule = .nonZero
sharp.fill()
NSGraphicsContext.restoreGraphicsState()

let png = bitmap.representation(using: .png, properties: [:])!
try! png.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
