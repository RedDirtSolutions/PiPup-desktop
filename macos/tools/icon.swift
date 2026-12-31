// Draws the app icon in every size: swift tools/icon.swift
import AppKit

let folder = "PiPup-desktop/Assets.xcassets/AppIcon.appiconset"
func color(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
    CGColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: alpha)
}

func draw(_ pixels: Int) -> Data {
    let c = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    c.scaleBy(x: CGFloat(pixels) / 1024, y: CGFloat(pixels) / 1024)
    func rounded(_ r: CGRect, _ radius: CGFloat) -> CGPath { CGPath(roundedRect: r, cornerWidth: radius, cornerHeight: radius, transform: nil) }
    func gradient(_ top: UInt32, _ bottom: UInt32, _ r: CGRect) {
        let g = CGGradient(colorsSpace: nil, colors: [color(top), color(bottom)] as CFArray, locations: [0, 1])!
        c.drawLinearGradient(g, start: CGPoint(x: r.midX, y: r.maxY), end: CGPoint(x: r.midX, y: r.minY), options: [])
    }
    // Apple's grid: an 824 px tile inside 1024
    let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
    c.saveGState()
    c.setShadow(offset: CGSize(width: 0, height: -10 * CGFloat(pixels) / 1024), blur: 20 * CGFloat(pixels) / 1024, color: color(0, 0.3))
    c.addPath(rounded(tile, 186)); c.setFillColor(color(0x14548F)); c.fillPath()
    c.restoreGState()
    c.saveGState()
    c.addPath(rounded(tile, 186)); c.clip()
    gradient(0x36B4F2, 0x11508C, tile)
    c.restoreGState()
    // the screen
    let screen = CGRect(x: 222, y: 312, width: 580, height: 400)
    c.addPath(rounded(screen, 58)); c.setFillColor(color(0x062B50, 0.55)); c.fillPath()
    c.addPath(rounded(screen, 58)); c.setStrokeColor(color(0xFFFFFF)); c.setLineWidth(36); c.strokePath()
    // the popup, breaking out of its corner
    let popup = CGRect(x: 520, y: 512, width: 342, height: 250)
    c.saveGState()
    c.setShadow(offset: CGSize(width: 0, height: -12 * CGFloat(pixels) / 1024), blur: 36 * CGFloat(pixels) / 1024, color: color(0, 0.45))
    c.addPath(rounded(popup, 48)); c.setFillColor(color(0xFFFFFF)); c.fillPath()
    c.restoreGState()
    // a house, for home
    c.setFillColor(color(0x1769AA)); c.setStrokeColor(color(0x1769AA)); c.setLineJoin(.round); c.setLineWidth(18)
    c.move(to: CGPoint(x: 691, y: 716)); c.addLine(to: CGPoint(x: 777, y: 640)); c.addLine(to: CGPoint(x: 751, y: 640))
    c.addLine(to: CGPoint(x: 751, y: 566)); c.addLine(to: CGPoint(x: 631, y: 566)); c.addLine(to: CGPoint(x: 631, y: 640))
    c.addLine(to: CGPoint(x: 605, y: 640)); c.closePath(); c.drawPath(using: .fillStroke)
    return NSBitmapImageRep(cgImage: c.makeImage()!).representation(using: .png, properties: [:])!
}

var images: [String] = []
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = "icon-\(size)@\(scale)x.png"
        try draw(size * scale).write(to: URL(filePath: "\(folder)/\(name)"))
        images.append(#"{"idiom":"mac","size":"\#(size)x\#(size)","scale":"\#(scale)x","filename":"\#(name)"}"#)
    }
}
try #"{"images":[\#(images.joined(separator: ","))],"info":{"author":"xcode","version":1}}"#
    .write(toFile: "\(folder)/Contents.json", atomically: true, encoding: .utf8)
