import AppKit
import CoreImage
import ScreenCaptureKit
import VideoToolbox

/// The display as HEVC: only the part the phone looks at, and only when something changed.
final class ScreenCapture: NSObject, ScreenSource, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    /// Everything below is used on this queue only.
    private let queue = DispatchQueue(label: "ai.smoo.smoothflow.screen", qos: .userInteractive)
    private let context = CIContext(options: [.cacheIntermediates: false])
    private var send: (@Sendable (ScreenTalk.Message) -> Void)?
    private var stream: SCStream?
    private var streaming: UInt32?
    private var latest: CVPixelBuffer?
    private var look: ScreenTalk.Look?
    private var encoder: VTCompressionSession?
    private var size = CGSize.zero
    private var number: UInt32 = 0
    private var drawn: UInt32 = 0
    private var needsWhole = true
    private var isBehind = false
    private var polish: DispatchWorkItem?
    private var pointer: DispatchSourceTimer?
    private var lastPointer: (UInt32, CGPoint)?
    /// Pictures on the way before new ones are skipped: about 70 ms.
    private static let ahead: UInt32 = 4

    /// Throws what the phone should say when it can't work.
    static func make() throws -> ScreenCapture {
        guard CGPreflightScreenCaptureAccess() else {
            throw ScreenShare.Problem("On your Mac, open SmoothFlow, Settings, Permissions, and switch on “See the screen”.")
        }
        guard !isLocked else { throw ScreenShare.Problem("Your Mac is locked. Unlock it there first.") }
        return ScreenCapture()
    }

    static var isLocked: Bool { (CGSessionCopyCurrentDictionary() as? [String: Any])?["CGSSessionScreenIsLocked"] as? Bool ?? false }

    var displays: [ScreenTalk.Display] {
        get throws {
            var ids = [CGDirectDisplayID](repeating: 0, count: 16), n: UInt32 = 0
            guard CGGetActiveDisplayList(16, &ids, &n) == .success else { return [] }
            let names = DispatchQueue.main.sync { Dictionary(uniqueKeysWithValues: NSScreen.screens.compactMap { s in
                (s.deviceDescription[.init("NSScreenNumber")] as? CGDirectDisplayID).map { ($0, (s.localizedName, s.backingScaleFactor)) }
            }) }
            return ids.prefix(Int(n)).map { .init(id: $0, name: names[$0]?.0 ?? "Display", size: CGDisplayBounds($0).size, scale: names[$0]?.1 ?? 1) }
        }
    }

    func start(_ send: @escaping @Sendable (ScreenTalk.Message) -> Void) throws {
        queue.sync {
            self.send = send
            let t = DispatchSource.makeTimerSource(queue: queue)
            t.schedule(deadline: .now(), repeating: .milliseconds(16), leeway: .milliseconds(2))
            t.setEventHandler { [weak self] in self?.tellPointer() }
            t.resume()
            pointer = t
        }
    }

    func stop() {
        queue.sync {
            pointer?.cancel()
            polish?.cancel()
            stream?.stopCapture { _ in }
            if let encoder { VTCompressionSessionInvalidate(encoder) }
            (send, stream, streaming, latest, encoder, pointer) = (nil, nil, nil, nil, nil, nil)
        }
    }

    func look(_ l: ScreenTalk.Look) {
        queue.async { [self] in
            guard send != nil, look != l else { return }
            look = l
            if streaming == l.display { encode() } else { capture(l.display) }
        }
    }

    func drew(_ n: UInt32) {
        queue.async { [self] in
            guard n <= number, n > drawn else { return }
            drawn = n
            if isBehind { encode() }
        }
    }

    func whole() {
        queue.async { [self] in
            needsWhole = true
            // What was on the way may never have been drawn.
            drawn = number
            encode()
        }
    }

    // MARK: capturing

    private func capture(_ display: UInt32) {
        stream?.stopCapture { _ in }
        (stream, streaming, latest, needsWhole) = (nil, display, nil, true)
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { [weak self] content, error in
            guard let self else { return }
            queue.async {
                guard self.send != nil, self.streaming == display else { return }
                guard let d = content?.displays.first(where: { $0.displayID == display }) else {
                    return self.fail(error?.localizedDescription ?? "That display is gone.")
                }
                let filter = SCContentFilter(display: d, excludingWindows: []), c = SCStreamConfiguration()
                (c.width, c.height) = (Int(filter.contentRect.width * CGFloat(filter.pointPixelScale)), Int(filter.contentRect.height * CGFloat(filter.pointPixelScale)))
                c.minimumFrameInterval = CMTime(value: 1, timescale: 60)
                c.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
                c.colorSpaceName = CGColorSpace.sRGB
                // The phone draws its own, which moves at once.
                c.showsCursor = false
                c.queueDepth = 5
                let s = SCStream(filter: filter, configuration: c, delegate: self)
                do { try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: self.queue) } catch { return self.fail(error.localizedDescription) }
                self.stream = s
                s.startCapture { error in if let error { self.queue.async { self.fail(error.localizedDescription) } } }
            }
        }
    }

    func stream(_ s: SCStream, didOutputSampleBuffer b: CMSampleBuffer, of _: SCStreamOutputType) {
        let info = (CMSampleBufferGetSampleAttachmentsArray(b, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first
        // Without a picture nothing changed.
        guard s === stream, let raw = info?[.status] as? Int, SCFrameStatus(rawValue: raw) == .complete, let p = b.imageBuffer else { return }
        latest = p
        encode()
    }

    func stream(_ s: SCStream, didStopWithError error: any Error) {
        queue.async { [self] in if s === stream { fail(error.localizedDescription) } }
    }

    private func fail(_ why: String) { send?(.said(.ended("Your Mac's screen can't be shown: \(why)"))) }

    private func tellPointer() {
        guard let p = CGEvent(source: nil)?.location else { return }
        var id: CGDirectDisplayID = 0, n: UInt32 = 0
        guard CGGetDisplaysWithPoint(p, 1, &id, &n) == .success, n > 0 else { return }
        let origin = CGDisplayBounds(id).origin, at = CGPoint(x: p.x - origin.x, y: p.y - origin.y)
        guard lastPointer?.0 != id || lastPointer?.1 != at else { return }
        lastPointer = (id, at)
        send?(.said(.pointer(display: id, at: at)))
    }

    // MARK: encoding

    private func encode(isPolish: Bool = false) {
        guard send != nil, let latest, let look, let stream = streaming, stream == look.display else { return }
        guard number - drawn < Self.ahead else { isBehind = true; return }
        isBehind = false
        let points = CGDisplayBounds(look.display).size, whole = CGSize(width: CVPixelBufferGetWidth(latest), height: CVPixelBufferGetHeight(latest))
        guard points.width > 0, points.height > 0 else { return }
        let sx = whole.width / points.width, sy = whole.height / points.height
        // No more than the display has: the rest would be made up.
        let want = CGSize(width: min(look.width, Int(look.rect.width * sx)) & ~1, height: min(look.height, Int(look.rect.height * sy)) & ~1)
        guard want.width >= 16, want.height >= 16, let encoder = encoder(want), let pool = VTCompressionSessionGetPixelBufferPool(encoder) else { return }
        var out: CVPixelBuffer?
        guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &out) == kCVReturnSuccess, let out else { return }
        let part = CGRect(x: look.rect.minX * sx, y: whole.height - look.rect.maxY * sy, width: look.rect.width * sx, height: look.rect.height * sy)
        let image = CIImage(cvPixelBuffer: latest).cropped(to: part).transformed(by: .init(translationX: -part.minX, y: -part.minY))
            .transformed(by: .init(scaleX: want.width / part.width, y: want.height / part.height))
        context.render(image, to: out)
        number += 1
        let n = number, isWhole = needsWhole, rect = look.rect
        needsWhole = false
        let options = isWhole ? [kVTEncodeFrameOptionKey_ForceKeyFrame: true] as CFDictionary : nil
        let time = CMClockGetTime(CMClockGetHostTimeClock())
        let status = VTCompressionSessionEncodeFrame(encoder, imageBuffer: out, presentationTimeStamp: time, duration: .invalid, frameProperties: options, infoFlagsOut: nil) { [weak self] status, _, sample in
            guard let self else { return }
            queue.async {
                guard status == noErr, let sample, let p = Self.picture(sample, n, look.display, rect) else {
                    // Lost: the next one can't build on it.
                    self.needsWhole = true
                    self.drawn = max(self.drawn, n)
                    return
                }
                self.send?(.picture(p))
            }
        }
        if status != noErr { (needsWhole, drawn) = (true, n) }
        // Movement is encoded coarsely; once it rests, the same again makes it sharp.
        polish?.cancel()
        guard !isPolish else { return }
        let item = DispatchWorkItem { [weak self] in self?.encode(isPolish: true) }
        polish = item
        queue.asyncAfter(deadline: .now() + 0.15, execute: item)
    }

    private func encoder(_ want: CGSize) -> VTCompressionSession? {
        if let encoder, size == want { return encoder }
        if let encoder { VTCompressionSessionInvalidate(encoder) }
        encoder = nil
        var s: VTCompressionSession?
        let source = [kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary] as CFDictionary
        guard VTCompressionSessionCreate(allocator: nil, width: Int32(want.width), height: Int32(want.height), codecType: kCMVideoCodecType_HEVC,
                                         encoderSpecification: [kVTVideoEncoderSpecification_EnableLowLatencyRateControl: true] as CFDictionary,
                                         imageBufferAttributes: source, compressedDataAllocator: nil, outputCallback: nil, refcon: nil, compressionSessionOut: &s) == noErr, let s else { return nil }
        let set: [(CFString, CFTypeRef)] = [(kVTCompressionPropertyKey_RealTime, kCFBooleanTrue), (kVTCompressionPropertyKey_AllowFrameReordering, kCFBooleanFalse),
                                            (kVTCompressionPropertyKey_AverageBitRate, 12_000_000 as CFNumber), (kVTCompressionPropertyKey_ExpectedFrameRate, 60 as CFNumber),
                                            // Whole ones only when asked for.
                                            (kVTCompressionPropertyKey_MaxKeyFrameInterval, Int32.max as CFNumber)]
        for (k, v) in set { VTSessionSetProperty(s, key: k, value: v) }
        (encoder, size, needsWhole) = (s, want, true)
        return s
    }

    static func picture(_ b: CMSampleBuffer, _ n: UInt32, _ display: UInt32, _ rect: CGRect) -> ScreenTalk.Picture? {
        guard let block = b.dataBuffer, let data = try? block.dataBytes(), let format = b.formatDescription else { return nil }
        let info = (CMSampleBufferGetSampleAttachmentsArray(b, createIfNecessary: false) as? [[CFString: Any]])?.first
        var parameters: [Data] = []
        if !(info?[kCMSampleAttachmentKey_NotSync] as? Bool ?? false) {
            var count = 0
            CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(format, parameterSetIndex: 0, parameterSetPointerOut: nil, parameterSetSizeOut: nil, parameterSetCountOut: &count, nalUnitHeaderLengthOut: nil)
            for i in 0 ..< count {
                var p: UnsafePointer<UInt8>?, size = 0
                guard CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(format, parameterSetIndex: i, parameterSetPointerOut: &p, parameterSetSizeOut: &size, parameterSetCountOut: nil, nalUnitHeaderLengthOut: nil) == noErr, let p else { return nil }
                parameters.append(Data(bytes: p, count: size))
            }
            guard !parameters.isEmpty else { return nil }
        }
        return .init(number: n, display: display, rect: rect, parameters: parameters, data: data)
    }
}
