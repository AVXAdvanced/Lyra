// Draws the background of Lyra's disk image window: Lyra's colours and fonts,
// faint strings like the app's home screen, and an arrow from where the app
// sits to where the Applications folder sits, with a line telling you to drag.
//
//     swift scripts/dmg-background.swift <out.png> <scale>
//
// The window is 660×400 points; scale 2 draws the Retina version. The icon
// positions here must match the ones in scripts/macos-dmg.sh.

import AppKit
import CoreText

let args = CommandLine.arguments
guard args.count == 3, let scale = Double(args[2]) else {
    FileHandle.standardError.write("usage: dmg-background.swift <out.png> <scale>\n".data(using: .utf8)!)
    exit(1)
}
let out = URL(fileURLWithPath: args[1])
let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()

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
let arc = NSBezierPath()
arc.move(to: start)
arc.curve(to: end, controlPoint1: NSPoint(x: start.x + 40, y: iconY - 26), controlPoint2: NSPoint(x: end.x - 40, y: iconY - 26))
arc.lineWidth = 2.6
arc.lineCapStyle = .round
accent.setStroke()
arc.stroke()
let head = NSBezierPath()
head.move(to: NSPoint(x: end.x - 13, y: end.y - 12))
head.line(to: end)
head.line(to: NSPoint(x: end.x - 16, y: end.y + 4))
head.lineWidth = 2.6
head.lineCapStyle = .round
head.lineJoinStyle = .round
head.stroke()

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
