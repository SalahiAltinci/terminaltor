// Draws assets/AppIcon.icns: swift scripts/icon.swift
import AppKit

let output = URL(fileURLWithPath: "assets/AppIcon.icns")
let iconset = FileManager.default.temporaryDirectory.appendingPathComponent("Terminaltor.iconset")
try? FileManager.default.removeItem(at: iconset)
try! FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)

func color(_ hex: Int) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255,
            blue: CGFloat(hex & 255) / 255, alpha: 1)
}

func draw(_ pixels: Int) -> Data {
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    let scale = CGFloat(pixels) / 1024
    NSGraphicsContext.current!.cgContext.scaleBy(x: scale, y: scale)

    // The desktop, with the terminal hanging from its top edge.
    let desktop = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186)
    desktop.addClip()
    NSGradient(starting: color(0xf3c56a), ending: color(0xd98a2b))!.draw(in: desktop, angle: -90)

    let panel = NSBezierPath(roundedRect: NSRect(x: 100, y: 330, width: 824, height: 700), xRadius: 70, yRadius: 70)
    color(0x16181d).setFill()
    panel.fill()

    // Prompt and cursor.
    let prompt = NSBezierPath()
    prompt.move(to: NSPoint(x: 262, y: 740))
    prompt.line(to: NSPoint(x: 392, y: 625))
    prompt.line(to: NSPoint(x: 262, y: 510))
    prompt.lineWidth = 62
    prompt.lineCapStyle = .round
    prompt.lineJoinStyle = .round
    color(0xf2f4f8).setStroke()
    prompt.stroke()
    color(0xe8b04b).setFill()
    NSBezierPath(roundedRect: NSRect(x: 500, y: 479, width: 240, height: 62), xRadius: 31, yRadius: 31).fill()

    NSGraphicsContext.current!.flushGraphics()
    return bitmap.representation(using: .png, properties: [:])!
}

for size in [16, 32, 128, 256, 512] {
    try! draw(size).write(to: iconset.appendingPathComponent("icon_\(size)x\(size).png"))
    try! draw(size * 2).write(to: iconset.appendingPathComponent("icon_\(size)x\(size)@2x.png"))
}
let iconutil = Process()
iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
iconutil.arguments = ["-c", "icns", iconset.path, "-o", output.path]
try! iconutil.run()
iconutil.waitUntilExit()
exit(iconutil.terminationStatus)
