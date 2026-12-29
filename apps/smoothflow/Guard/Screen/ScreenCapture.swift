import AppKit
import CoreImage
import ScreenCaptureKit
import VideoToolbox

/// The displays as HEVC: only the part the phone looks at, and only when something changed.
final class ScreenCapture: NSObject, ScreenSource, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    /// Everything below is used on this queue only.
    private let queue = DispatchQueue(label: "ai.smoo.smoothflow.screen", qos: .userInteractive)
    private let context = CIContext(options: [.cacheIntermediates: false])
    private var send: (@Sendable (ScreenTalk.Message) -> Void)?
    /// What is captured for the display looked at: that one, or each of them.
    private var streams: [UInt32: SCStream] = [:]
    private var streaming: UInt32?
    private var latest: [UInt32: CVPixelBuffer] = [:]
    private var look: ScreenTalk.Look?
    /// What `agentWindow` stands for, and which of them is captured.
    private var window: AgentWindow?
    private var captured: AgentWindow?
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
    /// Used on the phone's connection only.
    private let hand = ScreenInput(place: ScreenCapture.place)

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
            let ids = Self.active
            let names = DispatchQueue.main.sync { Dictionary(uniqueKeysWithValues: NSScreen.screens.compactMap { s in
                (s.deviceDescription[.init("NSScreenNumber")] as? CGDirectDisplayID).map { ($0, (s.localizedName, s.backingScaleFactor)) }
            }) }
            let isUsable = AXIsProcessTrusted()
            return ScreenTalk.choices(ids.map {
                let r = CGDisplayBounds($0)
                return .init(id: $0, name: names[$0]?.0 ?? "Display", size: r.size, scale: names[$0]?.1 ?? 1, origin: r.origin, takesInput: isUsable)
            })
        }
    }

    private static var active: [CGDirectDisplayID] {
        var ids = [CGDirectDisplayID](repeating: 0, count: 16), n: UInt32 = 0
        return CGGetActiveDisplayList(16, &ids, &n) == .success ? Array(ids.prefix(Int(n))) : []
    }

    /// The top left of all displays together.
    static var corner: CGPoint { place(ScreenTalk.everything)?.origin ?? .zero }

    private static func place(_ id: UInt32) -> CGRect? {
        if id != ScreenTalk.everything { return active.contains(id) ? CGDisplayBounds(id) : nil }
        let all = active.reduce(CGRect.null) { $0.union(CGDisplayBounds($1)) }
        return all.isNull ? nil : all
    }

    func input(_ m: ScreenTalk.FromPhone) { hand.take(m) }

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
        hand.letGo()
        queue.sync {
            pointer?.cancel()
            polish?.cancel()
            for s in streams.values { s.stopCapture { _ in } }
            if let encoder { VTCompressionSessionInvalidate(encoder) }
            (send, streams, streaming, latest, encoder, pointer, captured) = (nil, [:], nil, [:], nil, nil, nil)
        }
    }

    func look(_ l: ScreenTalk.Look) {
        queue.async { [self] in
            guard send != nil, look != l else { return }
            // It wasn't told meanwhile.
            if look?.display == ScreenTalk.agentWindow, l.display != ScreenTalk.agentWindow { lastPointer = nil }
            look = l
            if streaming == l.display { encode() } else { capture(l.display) }
        }
    }

    func follow(_ w: AgentWindow?) {
        queue.async { [self] in
            window = w
            guard send != nil, streaming == ScreenTalk.agentWindow, let w else { return }
            guard w.id == captured?.id, w.scale == captured?.scale, let s = streams[ScreenTalk.agentWindow] else { return capture(ScreenTalk.agentWindow) }
            // Moved only: the picture stays the same.
            guard w.frame.size != captured?.frame.size else { return }
            captured = w
            s.updateConfiguration(Self.configuration(Self.pixels(w))) { [weak self] error in
                guard error != nil, let self else { return }
                queue.async { if self.streams[ScreenTalk.agentWindow] === s { self.capture(ScreenTalk.agentWindow) } }
            }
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
        for s in streams.values { s.stopCapture { _ in } }
        (streams, streaming, latest, needsWhole, captured) = ([:], display, [:], true, nil)
        if display == ScreenTalk.agentWindow { return captureWindow() }
        let wanted = display == ScreenTalk.everything ? Self.active : [display]
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { [weak self] content, error in
            guard let self else { return }
            queue.async {
                guard self.send != nil, self.streaming == display else { return }
                let found = content?.displays.filter { wanted.contains($0.displayID) } ?? []
                guard !found.isEmpty else { return self.fail(error?.localizedDescription ?? "That display is gone.") }
                for d in found { self.begin(d) }
            }
        }
    }

    /// The window itself, without what covers it.
    private func captureWindow() {
        guard let w = window else { return }
        captured = w
        SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: false) { [weak self] content, _ in
            guard let self else { return }
            queue.async {
                guard self.send != nil, self.streaming == ScreenTalk.agentWindow, self.captured?.id == w.id, self.streams.isEmpty else { return }
                guard let found = content?.windows.first(where: { $0.windowID == w.id }) else { return self.captureWindowSoon() }
                self.begin(SCContentFilter(desktopIndependentWindow: found), Self.pixels(self.captured ?? w), as: ScreenTalk.agentWindow)
            }
        }
    }

    /// It may only have been about to open or close.
    private func captureWindowSoon() {
        (streams, captured) = ([:], nil)
        queue.asyncAfter(deadline: .now() + 1) { [weak self] in
            guard let self, send != nil, streaming == ScreenTalk.agentWindow, streams.isEmpty, captured == nil else { return }
            captureWindow()
        }
    }

    private static func pixels(_ w: AgentWindow) -> CGSize { CGSize(width: (w.frame.width * w.scale).rounded(), height: (w.frame.height * w.scale).rounded()) }

    private func begin(_ d: SCDisplay) {
        let filter = SCContentFilter(display: d, excludingWindows: []), k = CGFloat(filter.pointPixelScale)
        begin(filter, CGSize(width: filter.contentRect.width * k, height: filter.contentRect.height * k), as: d.displayID)
    }

    private static func configuration(_ pixels: CGSize) -> SCStreamConfiguration {
        let c = SCStreamConfiguration()
        (c.width, c.height) = (Int(pixels.width), Int(pixels.height))
        c.minimumFrameInterval = CMTime(value: 1, timescale: 60)
        c.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        c.colorSpaceName = CGColorSpace.sRGB
        // The phone draws its own, which moves at once.
        c.showsCursor = false
        c.queueDepth = 5
        // Only for a window: the picture starts at its edge.
        c.ignoreShadowsSingleWindow = true
        return c
    }

    private func begin(_ filter: SCContentFilter, _ pixels: CGSize, as id: UInt32) {
        let s = SCStream(filter: filter, configuration: Self.configuration(pixels), delegate: self)
        do { try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue) } catch { return fail(error.localizedDescription) }
        streams[id] = s
        s.startCapture { [self] error in if let error { queue.async { self.lost(s, error) } } }
    }

    func stream(_ s: SCStream, didOutputSampleBuffer b: CMSampleBuffer, of _: SCStreamOutputType) {
        let info = (CMSampleBufferGetSampleAttachmentsArray(b, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]])?.first
        // Without a picture nothing changed.
        guard let id = streams.first(where: { $0.value === s })?.key, let raw = info?[.status] as? Int, SCFrameStatus(rawValue: raw) == .complete, let p = b.imageBuffer else { return }
        // One from before the window changed its size would be stretched.
        if id == ScreenTalk.agentWindow, let want = captured.map(Self.pixels), abs(want.width - CGFloat(CVPixelBufferGetWidth(p))) > 2 || abs(want.height - CGFloat(CVPixelBufferGetHeight(p))) > 2 { return }
        latest[id] = p
        // Nothing to send for a display the phone doesn't look at right now.
        if let look, let r = part(id), r.intersects(look.rect) { encode() }
    }

    func stream(_ s: SCStream, didStopWithError error: any Error) {
        queue.async { [self] in lost(s, error) }
    }

    private func lost(_ s: SCStream, _ error: any Error) {
        guard let id = streams.first(where: { $0.value === s })?.key else { return }
        if id == ScreenTalk.agentWindow { captureWindowSoon() } else { fail(error.localizedDescription) }
    }

    private func fail(_ why: String) { send?(.said(.ended("Your Mac's screen can't be shown: \(why)"))) }

    private func tellPointer() {
        // Told as a place on what the phone looks at, so not before it said.
        guard let look, look.display != ScreenTalk.agentWindow, let p = CGEvent(source: nil)?.location else { return }
        var id: CGDirectDisplayID = 0, n: UInt32 = 0
        guard CGGetDisplaysWithPoint(p, 1, &id, &n) == .success, n > 0 else { return }
        if look.display == ScreenTalk.everything { id = look.display }
        guard let origin = Self.place(id)?.origin else { return }
        let at = CGPoint(x: p.x - origin.x, y: p.y - origin.y)
        guard lastPointer?.0 != id || lastPointer?.1 != at else { return }
        lastPointer = (id, at)
        send?(.said(.pointer(display: id, at: at)))
    }

    // MARK: encoding

    /// Where a captured display is on what the phone looks at.
    private func part(_ id: UInt32) -> CGRect? {
        if id == ScreenTalk.agentWindow { return captured.map { CGRect(origin: .zero, size: $0.frame.size) } }
        guard let streaming, let r = Self.place(id) else { return nil }
        if streaming != ScreenTalk.everything { return CGRect(origin: .zero, size: r.size) }
        return Self.place(streaming).map { r.offsetBy(dx: -$0.minX, dy: -$0.minY) }
    }

    /// Part of the displays in one picture, black where there is none.
    static func image(_ parts: [(picture: CVPixelBuffer, place: CGRect)], of rect: CGRect, size: CGSize, isFine: Bool = false) -> CIImage {
        let all = CGRect(origin: .zero, size: size), sx = size.width / rect.width, sy = size.height / rect.height
        return parts.reduce(CIImage(color: .black).cropped(to: all)) { below, p in
            guard p.place.intersects(rect) else { return below }
            let i = CIImage(cvPixelBuffer: p.picture)
            // Core Image counts from the bottom.
            let t = CGAffineTransform(scaleX: p.place.width * sx / i.extent.width, y: p.place.height * sy / i.extent.height)
                .concatenating(.init(translationX: (p.place.minX - rect.minX) * sx, y: (rect.maxY - p.place.maxY) * sy))
            return i.transformed(by: t, highQualityDownsample: isFine).cropped(to: all).composited(over: below)
        }
    }

    private func encode(isPolish: Bool = false) {
        guard send != nil, let look, streaming == look.display else { return }
        let parts = latest.compactMap { id, p in part(id).map { (picture: p, place: $0) } }.filter { $0.place.width > 0 && $0.place.height > 0 && $0.place.intersects(look.rect) }
        guard !parts.isEmpty else { return }
        guard number - drawn < Self.ahead else { isBehind = true; return }
        isBehind = false
        // No more than the sharpest display has: the rest would be made up.
        let s = parts.map { CGFloat(CVPixelBufferGetWidth($0.picture)) / $0.place.width }.max() ?? 1
        let want = CGSize(width: min(look.width, Int(look.rect.width * s)) & ~1, height: min(look.height, Int(look.rect.height * s)) & ~1)
        guard want.width >= 16, want.height >= 16, let encoder = encoder(want), let pool = VTCompressionSessionGetPixelBufferPool(encoder) else { return }
        var out: CVPixelBuffer?
        guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &out) == kCVReturnSuccess, let out else { return }
        context.render(Self.image(parts, of: look.rect, size: want, isFine: isPolish), to: out)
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
