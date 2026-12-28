import CoreMedia
import CoreVideo
import Foundation
import VideoToolbox

/// HEVC from the Mac to pictures a layer can show.
final class ScreenDecoder: @unchecked Sendable {
    struct Shown: @unchecked Sendable {
        var number: UInt32
        var display: UInt32
        var rect: CGRect
        var pixels: CVPixelBuffer
    }

    private let queue = DispatchQueue(label: "ai.smoo.smoothflow.screen", qos: .userInteractive)
    private var session: VTDecompressionSession?
    private var format: CMVideoFormatDescription?
    private var parameters: [Data] = []
    private let onShown: @Sendable (Shown) -> Void
    /// It needs a whole picture to go on.
    private let onLost: @Sendable () -> Void

    init(onShown: @escaping @Sendable (Shown) -> Void, onLost: @escaping @Sendable () -> Void) { (self.onShown, self.onLost) = (onShown, onLost) }
    deinit { if let session { VTDecompressionSessionInvalidate(session) } }

    func take(_ p: ScreenTalk.Picture) {
        queue.async { [self] in
            if p.isWhole, p.parameters != parameters || session == nil { open(p.parameters) }
            // Behind one that was lost: the whole one is on its way.
            guard let session, let sample = sample(p) else { if p.isWhole { lose() }; return }
            let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [._1xRealTimePlayback], infoFlagsOut: nil) { [weak self] status, _, image, _, _ in
                guard let self else { return }
                guard status == noErr, let image else { return self.queue.async { self.lose() } }
                self.onShown(Shown(number: p.number, display: p.display, rect: p.rect, pixels: image))
            }
            if status != noErr { lose() }
        }
    }

    private func lose() {
        if let session { VTDecompressionSessionInvalidate(session) }
        (session, format, parameters) = (nil, nil, [])
        onLost()
    }

    private func open(_ sets: [Data]) {
        if let session { VTDecompressionSessionInvalidate(session) }
        (session, format, parameters) = (nil, nil, sets)
        // One block of memory: the call wants all the pointers at the same time.
        let all = sets.reduce(into: Data()) { $0.append($1) }
        let made = all.withUnsafeBytes { raw -> CMVideoFormatDescription? in
            guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return nil }
            var at = 0
            let pointers = sets.map { s in defer { at += s.count }; return base + at }
            var f: CMFormatDescription?
            CMVideoFormatDescriptionCreateFromHEVCParameterSets(allocator: nil, parameterSetCount: sets.count, parameterSetPointers: pointers, parameterSetSizes: sets.map(\.count), nalUnitHeaderLength: 4, extensions: nil, formatDescriptionOut: &f)
            return f
        }
        guard let made else { return }
        let out = [kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA, kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary] as CFDictionary
        var s: VTDecompressionSession?
        guard VTDecompressionSessionCreate(allocator: nil, formatDescription: made, decoderSpecification: nil, imageBufferAttributes: out, outputCallback: nil, decompressionSessionOut: &s) == noErr, let s else { return }
        VTSessionSetProperty(s, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        (session, format) = (s, made)
    }

    private func sample(_ p: ScreenTalk.Picture) -> CMSampleBuffer? {
        guard let format, !p.data.isEmpty else { return nil }
        var block: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: p.data.count, blockAllocator: nil, customBlockSource: nil, offsetToData: 0, dataLength: p.data.count, flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block) == noErr, let block,
              p.data.withUnsafeBytes({ CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: p.data.count) }) == noErr else { return nil }
        var out: CMSampleBuffer?, size = p.data.count
        CMSampleBufferCreateReady(allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: 1, sampleTimingEntryCount: 0, sampleTimingArray: nil, sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &out)
        return out
    }
}
