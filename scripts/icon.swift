// Draws assets/AppIcon.icns and assets/logo.png: swift scripts/icon.swift
import AppKit

func color(_ hex: Int, _ alpha: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255,
            blue: CGFloat(hex & 255) / 255, alpha: alpha)
}

func rounded(_ rect: NSRect, _ radius: CGFloat) -> NSBezierPath {
    NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius)
}

/// Keeps clips and shadows inside of `body`.
func separately(_ body: () -> Void) {
    NSGraphicsContext.saveGraphicsState()
    body()
    NSGraphicsContext.restoreGraphicsState()
}

/// Draws on a canvas of 1024 by 1024, with the margin that icons on macOS have.
func drawIcon(scale: CGFloat) {
    // Shadows ignore the scale of the canvas.
    func shadow(_ color: NSColor, blur: CGFloat, down: CGFloat = 0) {
        let shadow = NSShadow()
        shadow.shadowColor = color
        shadow.shadowBlurRadius = blur * scale
        shadow.shadowOffset = NSSize(width: 0, height: -down * scale)
        shadow.set()
    }

    // The desktop.
    let square = NSRect(x: 100, y: 100, width: 824, height: 824)
    let desktop = rounded(square, 186)
    separately {
        shadow(color(0, 0.35), blur: 28, down: 12)
        color(0xf2542d).setFill()
        desktop.fill()
    }
    desktop.addClip()
    NSGradient(colors: [color(0xffc457), color(0xff9838), color(0xf2542d)])!
        .draw(in: NSRect(x: 100, y: 100, width: 824, height: 400), angle: -90)

    // The terminal that hangs from its top edge.
    let panel = rounded(NSRect(x: 100, y: 322, width: 824, height: 800), 104)
    separately {
        shadow(color(0x3a0e00, 0.6), blur: 60, down: 20)
        color(0x15171c).setFill()
        panel.fill()
    }
    separately {
        panel.addClip()
        NSGradient(colors: [color(0x343945), color(0x1b1e25), color(0x121317)])!
            .draw(in: NSRect(x: 100, y: 322, width: 824, height: 602), angle: -90)
        color(0xffffff, 0.16).setStroke()
        panel.lineWidth = 6
        panel.stroke()
    }
    color(0xffffff, 0.32).setFill()
    rounded(NSRect(x: 430, y: 366, width: 164, height: 22), 11).fill()

    // The prompt.
    let prompt = NSBezierPath()
    prompt.move(to: NSPoint(x: 276, y: 768))
    prompt.line(to: NSPoint(x: 412, y: 644))
    prompt.line(to: NSPoint(x: 276, y: 520))
    prompt.lineWidth = 72
    prompt.lineCapStyle = .round
    prompt.lineJoinStyle = .round
    separately {
        shadow(color(0, 0.4), blur: 18, down: 8)
        color(0xf4f6fa).setStroke()
        prompt.stroke()
    }

    // The cursor, which looks back at you.
    let eye = NSBezierPath(ovalIn: NSRect(x: 560, y: 532, width: 224, height: 224))
    separately {
        shadow(color(0xff7a1f, 0.95), blur: 110)
        color(0xf2451f).setFill()
        eye.fill()
        eye.fill()
    }
    NSGradient(colors: [color(0xfff3d6), color(0xffb13b), color(0xf2451f)],
               atLocations: [0, 0.45, 1], colorSpace: .sRGB)!
        .draw(in: eye, relativeCenterPosition: NSPoint(x: 0, y: 0.1))
}

func png(_ pixels: Int) -> Data {
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    let scale = CGFloat(pixels) / 1024
    NSGraphicsContext.current!.cgContext.scaleBy(x: scale, y: scale)
    drawIcon(scale: scale)
    NSGraphicsContext.current!.flushGraphics()
    return bitmap.representation(using: .png, properties: [:])!
}

let assets = URL(fileURLWithPath: "assets")
try! png(512).write(to: assets.appendingPathComponent("logo.png"))

let iconset = FileManager.default.temporaryDirectory.appendingPathComponent("Terminaltor.iconset")
try? FileManager.default.removeItem(at: iconset)
try! FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    try! png(size).write(to: iconset.appendingPathComponent("icon_\(size)x\(size).png"))
    try! png(size * 2).write(to: iconset.appendingPathComponent("icon_\(size)x\(size)@2x.png"))
}
let iconutil = Process()
iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
iconutil.arguments = ["-c", "icns", iconset.path, "-o", assets.appendingPathComponent("AppIcon.icns").path]
try! iconutil.run()
iconutil.waitUntilExit()
exit(iconutil.terminationStatus)
