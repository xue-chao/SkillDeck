import AppKit

let target = URL(fileURLWithPath: CommandLine.arguments[1])
for points in [16,32,128,256,512] {
    for scale in [1,2] {
        let size = points * scale
        let bitmap = NSBitmapImageRep(bitmapDataPlanes:nil, pixelsWide:size, pixelsHigh:size,
            bitsPerSample:8, samplesPerPixel:4, hasAlpha:true, isPlanar:false,
            colorSpaceName:.deviceRGB, bytesPerRow:0, bitsPerPixel:0)!
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
        let k = CGFloat(size)/100
        let rect = NSRect(x:6*k,y:6*k,width:88*k,height:88*k)
        NSColor(calibratedRed:0.08,green:0.095,blue:0.096,alpha:1).setFill()
        NSBezierPath(roundedRect:rect,xRadius:20*k,yRadius:20*k).fill()
        NSColor(calibratedRed:0.63,green:0.98,blue:0.36,alpha:1).setFill()
        for y in [36,50,64] {
            let p = NSBezierPath()
            p.move(to:NSPoint(x:50*k,y:CGFloat(y+14)*k))
            for (x,offset) in [(81,0),(50,-14),(19,0)]{
                p.line(to:NSPoint(x:CGFloat(x)*k,y:CGFloat(y+offset)*k))
            }
            p.close()
            p.lineWidth=3*k
            NSColor(calibratedWhite:0.08,alpha:1).setStroke()
            p.stroke()
            p.fill()
        }
        let suffix = scale==1 ? "" : "@2x"
        let filename = "icon_\(points)x\(points)\(suffix).png"
        try bitmap.representation(using:.png, properties:[:])!.write(to:target.appendingPathComponent(filename))
    }
}
