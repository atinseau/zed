// Builds the 1024×1024 iOS app icon from the macOS app icon.
//
// Usage: xcrun swift script/ios/app-icon.swift <macOS icon PNG> <iOS icon PNG>
//
// The macOS icon draws an opaque square tile inside transparent padding and a shadow.
// iOS applies its own rounded mask and rejects icons with transparency, so this keeps
// only the tile and writes it without an alpha channel.

import AppKit

let arguments = CommandLine.arguments
guard arguments.count == 3 else {
    FileHandle.standardError.write("Usage: app-icon.swift <macOS icon PNG> <iOS icon PNG>\n".data(using: .utf8)!)
    exit(2)
}

guard let source = NSBitmapImageRep(data: try Data(contentsOf: URL(fileURLWithPath: arguments[1]))) else {
    fatalError("Could not read \(arguments[1]) as an image")
}
// Work in pixels even when the PNG declares a 144 dpi resolution.
source.size = NSSize(width: source.pixelsWide, height: source.pixelsHigh)

var left = source.pixelsWide, top = source.pixelsHigh, right = -1, bottom = -1
for y in 0..<source.pixelsHigh {
    for x in 0..<source.pixelsWide where source.colorAt(x: x, y: y)!.alphaComponent > 0.99 {
        left = min(left, x)
        top = min(top, y)
        right = max(right, x)
        bottom = max(bottom, y)
    }
}
let side = right - left + 1
precondition(side > 0 && side == bottom - top + 1, "The opaque tile of the macOS icon must be square")

// The rounded corners of the tile are transparent. Fill them with the colour of the
// tile edge, which iOS hides under its own mask.
let edge = source.colorAt(x: left, y: (top + bottom) / 2)!.cgColor
let tile = source.cgImage!.cropping(to: CGRect(x: left, y: top, width: side, height: side))!

let size = 1024
let context = CGContext(
    data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
    space: CGColorSpace(name: CGColorSpace.sRGB)!,
    bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
context.interpolationQuality = .high
context.setFillColor(edge)
context.fill(CGRect(x: 0, y: 0, width: size, height: size))
context.draw(tile, in: CGRect(x: 0, y: 0, width: size, height: size))

let destination = CGImageDestinationCreateWithURL(
    URL(fileURLWithPath: arguments[2]) as CFURL, "public.png" as CFString, 1, nil)!
CGImageDestinationAddImage(destination, context.makeImage()!, nil)
precondition(CGImageDestinationFinalize(destination), "Could not write \(arguments[2])")
