// Draws the background of Lyra's disk image window: Lyra's colours and fonts,
// faint strings like the app's home screen, and an arrow from where the app
// sits to where the Applications folder sits, with a line telling you to drag.
//
//     swift scripts/dmg-background.swift
//
// writes assets/dmg_background.png (660×400, the window's size in points) and
// assets/dmg_background@2x.png (1320×800, for Retina screens), which
// scripts/macos-dmg.sh puts in the disk image. Run it again after changing
// this file. `swift scripts/dmg-background.swift <out.png> <scale>` draws
// one size anywhere else.
//
// The icon positions here must match the ones in scripts/macos-dmg.sh.

import AppKit
import CoreText

let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
let args = CommandLine.arguments
let outputs: [(URL, Double)]
if args.count == 1 {
    let assets = root.appendingPathComponent("assets")
    outputs = [(assets.appendingPathComponent("dmg_background.png"), 1),
               (assets.appendingPathComponent("dmg_background@2x.png"), 2)]
} else if args.count == 3, let scale = Double(args[2]), scale > 0 {
    outputs = [(URL(fileURLWithPath: args[1]), scale)]
} else {
    FileHandle.standardError.write("usage: dmg-background.swift [<out.png> <scale>]\n".data(using: .utf8)!)
    exit(1)
}

// Lyra's own fonts, from ui/fonts
for name in ["InstrumentSerif-Regular.ttf", "InstrumentSerif-Italic.ttf"] {
    CTFontManagerRegisterFontsForURL(root.appendingPathComponent("ui/fonts/\(name)") as CFURL, .process, nil)
}

let width = 660.0, height = 400.0
// icon centres, in points from the top left (Finder's coordinates)
let appX = 170.0, appsX = 490.0, iconY = 190.0

func color(_ hex: UInt32, _ alpha: Double = 1) -> NSColor {
    NSColor(srgbRed: Double((hex >> 16) & 0xff) / 255, green: Double((hex >> 8) & 0xff) / 255,
            blue: Double(hex & 0xff) / 255, alpha: alpha)
}
// The app's light theme (ui/theme.slint). Finder draws the icon labels in
// black over a background picture, even in Dark Mode, so it has to be light.
let ink = color(0xf3eee4), bone = color(0x1f1b16), boneDim = color(0x6b6256), accent = color(0xa8781f)

for (out, scale) in outputs {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(width * scale), pixelsHigh: Int(height * scale),
                               bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                               colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: width, height: height)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    // draw with the origin at the top left, like Finder
    let flip = NSAffineTransform()
    flip.translateX(by: 0, yBy: height)
    flip.scaleX(by: 1, yBy: -1)
    flip.concat()

    ink.setFill()
    NSRect(x: 0, y: 0, width: width, height: height).fill()

    // faint strings, slightly bowed, fading out towards the edges
    for i in 0..<9 {
        let y = 34.0 + Double(i) * 42
        let line = NSBezierPath()
        line.move(to: NSPoint(x: -4, y: y))
        line.curve(to: NSPoint(x: width + 4, y: y), controlPoint1: NSPoint(x: width / 3, y: y + 2.5),
                   controlPoint2: NSPoint(x: width * 2 / 3, y: y + 2.5))
        line.lineWidth = 0.8 + Double(i) * 0.08
        color(0xa49b8c, i == 3 ? 0.6 : 0.38).setStroke()
        line.stroke()
    }

    // a clear pool behind the icons and their labels so the strings don't
    // run through the names
    for x in [appX, appsX] {
        let glow = NSGradient(colors: [ink, ink.withAlphaComponent(0)])!
        glow.draw(fromCenter: NSPoint(x: x, y: iconY + 14), radius: 0, toCenter: NSPoint(x: x, y: iconY + 14),
                  radius: 104, options: [])
    }

    // the arrow: a gentle arc from the app to Applications
    let start = NSPoint(x: appX + 80, y: iconY), end = NSPoint(x: appsX - 80, y: iconY)
    let control1 = NSPoint(x: start.x + 64, y: iconY - 24), control2 = NSPoint(x: end.x - 64, y: iconY - 24)
    // The head follows the direction the curve arrives in (from its last
    // control point), so it sits straight on the line at any curvature.
    let dx = end.x - control2.x, dy = end.y - control2.y
    let along = (dx * dx + dy * dy).squareRoot()
    let back = (x: -dx / along, y: -dy / along)
    func barb(_ degrees: Double) -> NSPoint {
        let a: Double = degrees * .pi / 180
        let c: Double = cos(a), s: Double = sin(a), length: Double = 13
        let x: Double = back.x * c - back.y * s
        let y: Double = back.x * s + back.y * c
        return NSPoint(x: end.x + length * x, y: end.y + length * y)
    }
    // one stroke, so the line and both barbs meet in a single rounded tip
    let arrow = NSBezierPath()
    arrow.move(to: start)
    arrow.curve(to: end, controlPoint1: control1, controlPoint2: control2)
    arrow.line(to: barb(32))
    arrow.move(to: barb(-32))
    arrow.line(to: end)
    arrow.lineWidth = 2.6
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    accent.setStroke()
    arrow.stroke()

    func text(_ string: String, font: String, size: Double, color: NSColor, centreY: Double) {
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont(name: font, size: size) ?? NSFont.systemFont(ofSize: size), .foregroundColor: color,
        ]
        let s = NSAttributedString(string: string, attributes: attributes)
        let box = s.size()
        // text draws upright in a flipped context only through a flipped graphics context
        NSGraphicsContext.saveGraphicsState()
        let t = NSAffineTransform()
        t.translateX(by: (width - box.width) / 2, yBy: centreY + box.height / 2)
        t.scaleX(by: 1, yBy: -1)
        t.concat()
        s.draw(at: .zero)
        NSGraphicsContext.restoreGraphicsState()
    }

    text("Lyra", font: "InstrumentSerif-Italic", size: 40, color: bone, centreY: 56)
    text("Drag Lyra into Applications to install it", font: "InstrumentSerif-Regular", size: 21, color: boneDim, centreY: 336)

    NSGraphicsContext.restoreGraphicsState()
    try! rep.representation(using: .png, properties: [:])!.write(to: out)
}
