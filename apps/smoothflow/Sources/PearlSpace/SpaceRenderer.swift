import CoreGraphics
import Foundation
import Metal
import MetalKit
import simd

/// Filter/highlight state sent to the Metal renderer.
struct SpaceRenderState: Equatable, Sendable {
    var selectedIndex: Int?
    var selectedProjectIndex: Int?
    var searchMatchIndices: Set<Int> = []
    var showClosed: Bool = true
    var isDark: Bool = true

    var hasFocusFilter: Bool {
        selectedIndex != nil || !searchMatchIndices.isEmpty
    }
}

// MARK: - 16-byte aligned GPU structs (byte-identical to MSL)

private struct PearlGPU {
    var posRadius: SIMD4<Float> // xyz: world pos, w: radius
    var meta: SIMD4<UInt32>     // x: shape (0..3 pearl, 4 projectCore, 5 youCenter), y: flags, z: seed, w: priority
}

private struct LinkGPU {
    var fromPos: SIMD4<Float> // xyz: from, w: arch lift
    var toPos: SIMD4<Float>   // xyz: to,   w: base width
    var meta: SIMD4<UInt32>   // x: flags,  y: linkKind (0 projectTether, 1 blocks, 2 partOf, 3 related, 4 follows, 5 duplicate)
}

private struct UniformsGPU {
    var viewProj: simd_float4x4
    var view: simd_float4x4
    var proj: simd_float4x4
    var cameraPosMode: SIMD4<Float> // xyz: cameraPos, w: isDark (1/0)
    var cameraRight: SIMD4<Float>   // xyz: right,     w: aspect
    var cameraUp: SIMD4<Float>      // xyz: up,        w: hasFocusFilter (1/0)
    var skyTop: SIMD4<Float>
    var skyHorizon: SIMD4<Float>
    var skyBottom: SIMD4<Float>
    var fogColor: SIMD4<Float>      // xyz: color,     w: fogEnd
    var colNeedsYou: SIMD4<Float>
    var colInProgress: SIMD4<Float>
    var colOpen: SIMD4<Float>
    var colClosed: SIMD4<Float>
    var colProjectCore: SIMD4<Float>
    var colYouCore: SIMD4<Float>
    var colYouGlow: SIMD4<Float>
    var colCoral: SIMD4<Float>
    var colLinkProject: SIMD4<Float>
    var colLinkActive: SIMD4<Float>
    var colLinkClosed: SIMD4<Float>
    var colLinkSelected: SIMD4<Float>
    var colLinkUrgent: SIMD4<Float>
}

/// Instanced Metal renderer for Pearl Space.
///
/// Draws the entire world — You at the centre, every project core, and all the pearls —
/// in ONE instanced body draw call, and all project tethers and pearl links in ONE
/// instanced link draw call over a 3-vertex studio sky backdrop. Shaders compile at runtime.
@MainActor
final class SpaceRenderer: NSObject, MTKViewDelegate {
    let device: MTLDevice
    private let queue: MTLCommandQueue
    private let skyPipeline: MTLRenderPipelineState
    private let linkPipeline: MTLRenderPipelineState
    private let pearlPipeline: MTLRenderPipelineState
    private let depthWriteState: MTLDepthStencilState
    private let depthReadOnlyState: MTLDepthStencilState

    private var pearlBuffer: MTLBuffer?
    private var linkBuffer: MTLBuffer?
    private var pearlCount: Int = 0
    private var linkCount: Int = 0

    private var layout: SpaceLayout
    var pose: CameraPose
    var state: SpaceRenderState {
        didSet {
            if oldValue.selectedIndex != state.selectedIndex
                || oldValue.selectedProjectIndex != state.selectedProjectIndex
                || oldValue.searchMatchIndices != state.searchMatchIndices
                || oldValue.showClosed != state.showClosed
            {
                uploadInstances()
            }
        }
    }

    /// Invoked right before each on-demand frame so active flights advance smoothly.
    var onWillDraw: ((CFTimeInterval) -> Void)?

    private static let linkSegments = 18

    init?(layout: SpaceLayout, initialPose: CameraPose, initialState: SpaceRenderState = SpaceRenderState()) {
        guard let device = MTLCreateSystemDefaultDevice() else {
            fputs("PearlSpace Metal init failed: MTLCreateSystemDefaultDevice() returned nil.\n", stderr)
            return nil
        }
        guard let queue = device.makeCommandQueue() else {
            fputs("PearlSpace Metal init failed: makeCommandQueue() returned nil.\n", stderr)
            return nil
        }
        self.device = device
        self.queue = queue
        self.layout = layout
        self.pose = initialPose
        self.state = initialState

        do {
            let lib = try device.makeLibrary(source: Self.shaderSource, options: nil)
            let pixelFormat: MTLPixelFormat = .bgra8Unorm
            let depthFormat: MTLPixelFormat = .depth32Float

            let skyDesc = MTLRenderPipelineDescriptor()
            skyDesc.vertexFunction = lib.makeFunction(name: "sky_vertex")
            skyDesc.fragmentFunction = lib.makeFunction(name: "sky_fragment")
            skyDesc.colorAttachments[0].pixelFormat = pixelFormat
            skyDesc.depthAttachmentPixelFormat = depthFormat
            skyPipeline = try device.makeRenderPipelineState(descriptor: skyDesc)

            let linkDesc = MTLRenderPipelineDescriptor()
            linkDesc.vertexFunction = lib.makeFunction(name: "link_vertex")
            linkDesc.fragmentFunction = lib.makeFunction(name: "link_fragment")
            linkDesc.colorAttachments[0].pixelFormat = pixelFormat
            linkDesc.colorAttachments[0].isBlendingEnabled = true
            linkDesc.colorAttachments[0].sourceRGBBlendFactor = .sourceAlpha
            linkDesc.colorAttachments[0].destinationRGBBlendFactor = .oneMinusSourceAlpha
            linkDesc.colorAttachments[0].sourceAlphaBlendFactor = .one
            linkDesc.colorAttachments[0].destinationAlphaBlendFactor = .oneMinusSourceAlpha
            linkDesc.depthAttachmentPixelFormat = depthFormat
            linkPipeline = try device.makeRenderPipelineState(descriptor: linkDesc)

            let pearlDesc = MTLRenderPipelineDescriptor()
            pearlDesc.vertexFunction = lib.makeFunction(name: "pearl_vertex")
            pearlDesc.fragmentFunction = lib.makeFunction(name: "pearl_fragment")
            pearlDesc.colorAttachments[0].pixelFormat = pixelFormat
            pearlDesc.colorAttachments[0].isBlendingEnabled = true
            pearlDesc.colorAttachments[0].sourceRGBBlendFactor = .sourceAlpha
            pearlDesc.colorAttachments[0].destinationRGBBlendFactor = .oneMinusSourceAlpha
            pearlDesc.colorAttachments[0].sourceAlphaBlendFactor = .one
            pearlDesc.colorAttachments[0].destinationAlphaBlendFactor = .oneMinusSourceAlpha
            pearlDesc.depthAttachmentPixelFormat = depthFormat
            pearlPipeline = try device.makeRenderPipelineState(descriptor: pearlDesc)

            let dw = MTLDepthStencilDescriptor()
            dw.depthCompareFunction = .lessEqual
            dw.isDepthWriteEnabled = true
            guard let dwState = device.makeDepthStencilState(descriptor: dw) else { return nil }
            depthWriteState = dwState

            let dr = MTLDepthStencilDescriptor()
            dr.depthCompareFunction = .lessEqual
            dr.isDepthWriteEnabled = false
            guard let drState = device.makeDepthStencilState(descriptor: dr) else { return nil }
            depthReadOnlyState = drState
        } catch {
            fputs("PearlSpace Metal shader/pipeline init failed: \(error)\n", stderr)
            return nil
        }

        super.init()
        uploadInstances()
    }

    func updateLayout(_ next: SpaceLayout) {
        layout = next
        uploadInstances()
    }

    private func uploadInstances() {
        let selected = state.selectedIndex
        let selectedProj = state.selectedProjectIndex
        var neighbors = Set<Int>()
        var highlightedProjects = Set<Int>()
        if let sel = selected {
            neighbors.insert(sel)
            highlightedProjects.insert(layout.pearls[sel].projectIndex)
            for item in layout.outgoingRelations(sel) {
                neighbors.insert(item.pearl.index)
                highlightedProjects.insert(item.pearl.projectIndex)
            }
            for item in layout.incomingRelations(sel) {
                neighbors.insert(item.pearl.index)
                highlightedProjects.insert(item.pearl.projectIndex)
            }
        }
        if let sp = selectedProj, layout.projects.indices.contains(sp) {
            highlightedProjects.insert(sp)
            for child in layout.projects[sp].childIndices { highlightedProjects.insert(child) }
            if let parent = layout.projects[sp].parentIndex { highlightedProjects.insert(parent) }
        }
        let matches = state.searchMatchIndices
        for m in matches where layout.pearls.indices.contains(m) {
            highlightedProjects.insert(layout.pearls[m].projectIndex)
        }
        let hasFocus = selected != nil || !matches.isEmpty

        // 1. Upload all 3D bodies in one instanced buffer: You + every Project Core + every Pearl.
        var gpuBodies: [PearlGPU] = []
        gpuBodies.reserveCapacity(1 + layout.projects.count + layout.pearls.count)

        // You at the centre (shape 5)
        let youFlags: UInt32 = hasFocus ? 8 : 0
        gpuBodies.append(PearlGPU(
            posRadius: SIMD4<Float>(layout.youPosition, layout.youRadius),
            meta: SIMD4<UInt32>(5, youFlags, 0xA51A_70BE, 0)
        ))

        // Project cores at the exact center of every project sphere (shape 4)
        for proj in layout.projects {
            var pFlags: UInt32 = 0
            if selectedProj == proj.index { pFlags |= 1 } // coral selection ring on tapped project core
            if hasFocus && !highlightedProjects.contains(proj.index) { pFlags |= 8 }
            gpuBodies.append(PearlGPU(
                posRadius: SIMD4<Float>(proj.center, proj.coreRadius),
                meta: SIMD4<UInt32>(4, pFlags, UInt32(truncatingIfNeeded: proj.index &* 2_654_435_761), UInt32(proj.depth))
            ))
        }

        // All pearls (shapes 0..3)
        for p in layout.pearls {
            if !state.showClosed && p.pearl.status == .closed && !neighbors.contains(p.index) && !matches.contains(p.index) {
                continue
            }
            var flags: UInt32 = 0
            if selected == p.index { flags |= 1 }
            if neighbors.contains(p.index) { flags |= 2 }
            if matches.contains(p.index) { flags |= 4 }
            let highlighted = (flags & 7) != 0
            if hasFocus && !highlighted { flags |= 8 }
            if p.isHighPriority && !p.needsYou { flags |= 16 } // dignified P0 distinction without amber
            gpuBodies.append(PearlGPU(
                posRadius: SIMD4<Float>(p.position, p.radius),
                meta: SIMD4<UInt32>(UInt32(p.shape.rawValue), flags, p.seed, UInt32(max(0, p.pearl.priority)))
            ))
        }

        pearlCount = gpuBodies.count
        if pearlCount > 0 {
            let bytes = pearlCount * MemoryLayout<PearlGPU>.stride
            if pearlBuffer == nil || pearlBuffer!.length < bytes {
                pearlBuffer = device.makeBuffer(length: bytes, options: .storageModeShared)
            }
            gpuBodies.withUnsafeBytes { raw in
                guard let base = raw.baseAddress else { return }
                pearlBuffer?.contents().copyMemory(from: base, byteCount: bytes)
            }
        }

        // 2. Upload all links in one instanced buffer: structural project tethers + all pearl links.
        var gpuLinks: [LinkGPU] = []
        gpuLinks.reserveCapacity(layout.projectTethers.count + layout.links.count)

        for tether in layout.projectTethers {
            let dist = simd_distance(tether.fromPos, tether.toPos)
            let lift = min(13.0, max(2.2, dist * 0.09))
            let isTopLevel = tether.parentProjectIndex == nil
            let baseW: Float = isTopLevel ? 0.68 : (tether.depth == 2 ? 0.36 : 0.24)
            var flags: UInt32 = 1
            if isTopLevel { flags |= 64 }
            let touchesSelectedProj = (selectedProj != nil) && (tether.childProjectIndex == selectedProj || tether.parentProjectIndex == selectedProj)
            if touchesSelectedProj { flags |= 4 }
            if hasFocus && !highlightedProjects.contains(tether.childProjectIndex) {
                flags |= 16
            }
            gpuLinks.append(LinkGPU(
                fromPos: SIMD4<Float>(tether.fromPos, lift),
                toPos: SIMD4<Float>(tether.toPos, baseW),
                meta: SIMD4<UInt32>(flags, 0, 0, 0)
            ))
        }

        for l in layout.links {
            let fromP = layout.pearls[l.fromIndex]
            let toP = layout.pearls[l.toIndex]
            let touchesSelected = (selected == l.fromIndex || selected == l.toIndex)
            let touchesMatch = matches.contains(l.fromIndex) || matches.contains(l.toIndex)
            if !state.showClosed && !l.isLive && !touchesSelected && !touchesMatch { continue }

            let dist = simd_distance(fromP.position, toP.position)
            let lift: Float
            if l.isCrossSphere {
                let variation = Float((l.fromIndex * 31 + l.toIndex * 17) % 11) * 1.4
                lift = min(36.0, max(7.0, dist * 0.22 + variation))
            } else {
                lift = min(6.2, max(0.85, dist * 0.14))
            }

            let width: Float
            if touchesSelected {
                width = l.isCrossSphere ? 0.20 : 0.16
            } else if l.touchesNeedsYou && l.kind == .blocks {
                width = 0.14
            } else if l.isCrossSphere {
                width = 0.08
            } else if l.kind == .blocks {
                width = l.isLive ? 0.11 : 0.06
            } else {
                width = l.isLive ? 0.075 : 0.05
            }

            var flags: UInt32 = 0
            if l.isLive { flags |= 1 }
            if l.touchesNeedsYou { flags |= 2 }
            if touchesSelected { flags |= 4 }
            if touchesMatch { flags |= 8 }
            if hasFocus && !touchesSelected && !touchesMatch { flags |= 16 }
            if l.isCrossSphere { flags |= 32 }

            gpuLinks.append(LinkGPU(
                fromPos: SIMD4<Float>(fromP.position, lift),
                toPos: SIMD4<Float>(toP.position, width),
                meta: SIMD4<UInt32>(flags, l.kind.gpuCode, 0, 0)
            ))
        }

        linkCount = gpuLinks.count
        if linkCount > 0 {
            let bytes = linkCount * MemoryLayout<LinkGPU>.stride
            if linkBuffer == nil || linkBuffer!.length < bytes {
                linkBuffer = device.makeBuffer(length: bytes, options: .storageModeShared)
            }
            gpuLinks.withUnsafeBytes { raw in
                guard let base = raw.baseAddress else { return }
                linkBuffer?.contents().copyMemory(from: base, byteCount: bytes)
            }
        }
    }

    private func makeUniforms(aspect: Float) -> UniformsGPU {
        let palette: Look.Palette = state.isDark ? .dark : .light
        let view = pose.viewMatrix()
        let proj = CameraPose.perspectiveMatrix(fovY: 0.88, aspect: aspect, near: 0.4, far: 1400)
        return UniformsGPU(
            viewProj: proj * view,
            view: view,
            proj: proj,
            cameraPosMode: SIMD4<Float>(pose.position, state.isDark ? 1.0 : 0.0),
            cameraRight: SIMD4<Float>(pose.right, aspect),
            cameraUp: SIMD4<Float>(pose.up, state.hasFocusFilter ? 1.0 : 0.0),
            skyTop: SIMD4<Float>(palette.skyTop, 1),
            skyHorizon: SIMD4<Float>(palette.skyHorizon, 1),
            skyBottom: SIMD4<Float>(palette.skyBottom, 1),
            fogColor: SIMD4<Float>(palette.fogColor, max(380, layout.worldRadius * 2.75)),
            colNeedsYou: SIMD4<Float>(palette.pearlNeedsYou, 1),
            colInProgress: SIMD4<Float>(palette.pearlInProgress, 1),
            colOpen: SIMD4<Float>(palette.pearlOpen, 1),
            colClosed: SIMD4<Float>(palette.pearlClosed, 1),
            colProjectCore: SIMD4<Float>(palette.projectCore, 1),
            colYouCore: SIMD4<Float>(palette.youCore, 1),
            colYouGlow: SIMD4<Float>(palette.youGlow, 1),
            colCoral: SIMD4<Float>(palette.selectionCoral, 1),
            colLinkProject: SIMD4<Float>(palette.linkProject, 1),
            colLinkActive: SIMD4<Float>(palette.linkActive, 1),
            colLinkClosed: SIMD4<Float>(palette.linkClosed, 1),
            colLinkSelected: SIMD4<Float>(palette.linkSelected, 1),
            colLinkUrgent: SIMD4<Float>(palette.linkUrgent, 1)
        )
    }

    private func encodeFrame(into encoder: MTLRenderCommandEncoder, aspect: Float) {
        var uniforms = makeUniforms(aspect: aspect)

        // 0. Studio sky dome backdrop (3-vertex fullscreen triangle).
        encoder.setRenderPipelineState(skyPipeline)
        encoder.setDepthStencilState(depthReadOnlyState)
        encoder.setFragmentBytes(&uniforms, length: MemoryLayout<UniformsGPU>.stride, index: 0)
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)

        // 1. All bodies (You + project cores + pearls) — single instanced draw call writing true 3D depth.
        if pearlCount > 0, let pearlBuffer {
            encoder.setRenderPipelineState(pearlPipeline)
            encoder.setDepthStencilState(depthWriteState)
            encoder.setVertexBuffer(pearlBuffer, offset: 0, index: 0)
            encoder.setVertexBytes(&uniforms, length: MemoryLayout<UniformsGPU>.stride, index: 1)
            encoder.setFragmentBytes(&uniforms, length: MemoryLayout<UniformsGPU>.stride, index: 1)
            encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4, instanceCount: pearlCount)
        }

        // 2. All links (project tethers + pearl links) — single instanced draw call depth-tested against bodies.
        if linkCount > 0, let linkBuffer {
            encoder.setRenderPipelineState(linkPipeline)
            encoder.setDepthStencilState(depthReadOnlyState)
            encoder.setVertexBuffer(linkBuffer, offset: 0, index: 0)
            encoder.setVertexBytes(&uniforms, length: MemoryLayout<UniformsGPU>.stride, index: 1)
            encoder.setFragmentBytes(&uniforms, length: MemoryLayout<UniformsGPU>.stride, index: 1)
            encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: (Self.linkSegments + 1) * 2, instanceCount: linkCount)
        }
    }

    // MARK: - MTKViewDelegate

    func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {}

    func draw(in view: MTKView) {
        onWillDraw?(CACurrentMediaTime())
        guard let drawable = view.currentDrawable,
              let rpd = view.currentRenderPassDescriptor,
              let cmd = queue.makeCommandBuffer()
        else { return }

        rpd.colorAttachments[0].loadAction = .dontCare
        rpd.depthAttachment.loadAction = .clear
        rpd.depthAttachment.clearDepth = 1.0

        guard let encoder = cmd.makeRenderCommandEncoder(descriptor: rpd) else { return }
        let sz = view.drawableSize
        let aspect = sz.height > 0 ? Float(sz.width / sz.height) : 1.5
        encodeFrame(into: encoder, aspect: aspect)
        encoder.endEncoding()

        cmd.present(drawable)
        cmd.commit()
    }

    // MARK: - Offscreen render for `--shot`

    func renderOffscreen(width: Int, height: Int) -> CGImage? {
        let colorDesc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: false)
        colorDesc.usage = [.renderTarget, .shaderRead]
        colorDesc.storageMode = .shared

        let depthDesc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .depth32Float, width: width, height: height, mipmapped: false)
        depthDesc.usage = [.renderTarget]
        depthDesc.storageMode = .private

        guard let colorTex = device.makeTexture(descriptor: colorDesc),
              let depthTex = device.makeTexture(descriptor: depthDesc),
              let cmd = queue.makeCommandBuffer()
        else { return nil }

        let rpd = MTLRenderPassDescriptor()
        rpd.colorAttachments[0].texture = colorTex
        rpd.colorAttachments[0].loadAction = .clear
        rpd.colorAttachments[0].storeAction = .store
        rpd.depthAttachment.texture = depthTex
        rpd.depthAttachment.loadAction = .clear
        rpd.depthAttachment.clearDepth = 1.0
        rpd.depthAttachment.storeAction = .dontCare

        guard let encoder = cmd.makeRenderCommandEncoder(descriptor: rpd) else { return nil }
        encodeFrame(into: encoder, aspect: Float(width) / Float(max(1, height)))
        encoder.endEncoding()

        cmd.commit()
        cmd.waitUntilCompleted()

        let bytesPerRow = width * 4
        var data = Data(count: bytesPerRow * height)
        data.withUnsafeMutableBytes { buf in
            guard let base = buf.baseAddress else { return }
            colorTex.getBytes(base, bytesPerRow: bytesPerRow, from: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0)
        }
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        let bitmapInfo = CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
        return CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: bytesPerRow,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: bitmapInfo,
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        )
    }

    // MARK: - Runtime-compiled Metal shaders

    private static let shaderSource = """
    #include <metal_stdlib>
    using namespace metal;

    struct PearlGPU {
        float4 posRadius;
        uint4  meta; // x: shape (0 needsYou, 1 inProgress, 2 open, 3 closed, 4 projectCore, 5 youCenter), y: flags, z: seed, w: prio
    };

    struct LinkGPU {
        float4 fromPos; // xyz: from, w: arch lift
        float4 toPos;   // xyz: to,   w: base width
        uint4  meta;    // x: flags,  y: kind (0 projectTether, 1 blocks, 2 partOf, 3 related, 4 follows, 5 duplicate)
    };

    struct Uniforms {
        float4x4 viewProj;
        float4x4 view;
        float4x4 proj;
        float4 cameraPosMode;   // xyz: pos, w: isDark
        float4 cameraRight;     // xyz: right, w: aspect
        float4 cameraUp;        // xyz: up, w: hasFocusFilter
        float4 skyTop;
        float4 skyHorizon;
        float4 skyBottom;
        float4 fogColor;        // xyz: fog, w: fogEnd
        float4 colNeedsYou;
        float4 colInProgress;
        float4 colOpen;
        float4 colClosed;
        float4 colProjectCore;
        float4 colYouCore;
        float4 colYouGlow;
        float4 colCoral;
        float4 colLinkProject;
        float4 colLinkActive;
        float4 colLinkClosed;
        float4 colLinkSelected;
        float4 colLinkUrgent;
    };

    // MARK: - 0. Studio Sky Backdrop

    struct SkyOut {
        float4 pos [[position]];
        float2 uv;
    };

    vertex SkyOut sky_vertex(uint vid [[vertex_id]]) {
        float2 p[3] = { float2(-1, -1), float2(3, -1), float2(-1, 3) };
        SkyOut o;
        o.pos = float4(p[vid], 0.9999, 1.0);
        o.uv = p[vid] * 0.5 + 0.5;
        return o;
    }

    fragment float4 sky_fragment(SkyOut in [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
        float y = clamp(in.uv.y, 0.0, 1.0);
        float3 col;
        if (y > 0.44) {
            float t = smoothstep(0.44, 1.0, y);
            col = mix(u.skyHorizon.rgb, u.skyTop.rgb, t);
        } else {
            float t = smoothstep(0.44, 0.0, y);
            col = mix(u.skyHorizon.rgb, u.skyBottom.rgb, t);
        }
        float2 d = in.uv - float2(0.5, 0.48);
        float vig = dot(d, d);
        float isDark = u.cameraPosMode.w;
        col *= mix(1.0 - vig * 0.08, 1.0 - vig * 0.24, isDark);
        return float4(col, 1.0);
    }

    // MARK: - 1. Instanced Project Tethers & Proximity-Scoped Pearl Links

    struct LinkOut {
        float4 pos [[position]];
        float2 uv;         // x: progress 0 (from) -> 1 (to), y: -1..1 across ribbon
        float  camDist;
        float  minEndDist; // distance from camera to the closer of the two endpoint pearls
        uint   flags;
        uint   kind;
    };

    vertex LinkOut link_vertex(
        uint vid [[vertex_id]],
        uint iid [[instance_id]],
        const device LinkGPU* links [[buffer(0)]],
        constant Uniforms& u [[buffer(1)]]
    ) {
        LinkGPU l = links[iid];
        float3 p0 = l.fromPos.xyz;
        float3 p2 = l.toPos.xyz;
        float3 p1 = (p0 + p2) * 0.5 + float3(0.0, l.fromPos.w, 0.0);

        uint seg = vid / 2;
        float side = (vid % 2 == 0) ? -1.0 : 1.0;
        float t = float(seg) / 18.0;
        float omt = 1.0 - t;

        float3 center = omt * omt * p0 + 2.0 * omt * t * p1 + t * t * p2;
        float3 tangent = normalize(2.0 * omt * (p1 - p0) + 2.0 * t * (p2 - p1) + float3(1e-4));
        float3 toCam = normalize(u.cameraPosMode.xyz - center);
        float3 perp = cross(tangent, toCam);
        float pl = length(perp);
        perp = (pl > 1e-4) ? (perp / pl) : u.cameraUp.xyz;

        float camDist = length(u.cameraPosMode.xyz - center);
        float minEndDist = min(length(p0 - u.cameraPosMode.xyz), length(p2 - u.cameraPosMode.xyz));
        uint kind = l.meta.y;

        // Top-level tethers radiate proudly from You (slightly thicker near You, tapering smoothly outward).
        bool isTopTether = (l.meta.x & 64u) != 0;
        float taper = (kind == 0u) ? (isTopTether ? mix(1.30, 0.85, t) : 1.0) : mix(0.75, 1.25, t);
        float pixelFloor = camDist * ((kind == 0u) ? 0.0024 : 0.0010);
        float nearCap = camDist * ((kind == 0u) ? 0.022 : 0.011);
        float halfW = min(max(l.toPos.w * taper, pixelFloor), max(pixelFloor, nearCap));

        float3 worldPos = center + perp * (side * halfW);
        LinkOut o;
        o.pos = u.viewProj * float4(worldPos, 1.0);
        o.uv = float2(t, side);
        o.camDist = camDist;
        o.minEndDist = minEndDist;
        o.flags = l.meta.x;
        o.kind = kind;
        return o;
    }

    fragment float4 link_fragment(LinkOut in [[stage_in]], constant Uniforms& u [[buffer(1)]]) {
        float edge = 1.0 - smoothstep(0.42, 1.0, abs(in.uv.y));
        if (edge < 0.02) { discard_fragment(); }

        bool isLive      = (in.flags & 1u) != 0;
        bool isUrgent    = (in.flags & 2u) != 0;
        bool isSelected  = (in.flags & 4u) != 0;
        bool isMatch     = (in.flags & 8u) != 0;
        bool isDimmed    = (in.flags & 16u) != 0;
        bool isCross     = (in.flags & 32u) != 0;
        bool isTopTether = (in.flags & 64u) != 0;
        bool isDark      = u.cameraPosMode.w > 0.5;

        // Distinct line patterns by link kind so relationships read without colour.
        if (in.kind == 3u) {
            float freq = isCross ? 22.0 : 12.0;
            if (fract(in.uv.x * freq) > 0.54) { discard_fragment(); }
        } else if (in.kind == 5u) {
            if (fract(in.uv.x * 20.0) > 0.34) { discard_fragment(); }
        }

        float3 baseCol = u.colLinkClosed.rgb;
        float alpha = 0.0;

        if (in.kind == 0u) {
            // Structural project tethers (You -> top-level project, parent -> child project)
            baseCol = isSelected ? mix(u.colLinkProject.rgb, u.colCoral.rgb, 0.35) : u.colLinkProject.rgb;
            alpha = isTopTether ? (isDark ? 0.78 : 0.72) : (isDark ? 0.50 : 0.46);
            if (isSelected) { alpha = max(alpha, 0.72); }
            else if (isDimmed) { alpha *= 0.28; }
        } else {
            // Proximity scoping: close up, ONLY show links belonging to the pearls right near you
            // so the inside of a dense sphere stays clean and never turns into a grey haze.
            float nearPearlVis = 1.0 - smoothstep(11.0, 20.5, in.minEndDist);
            float farOverviewVis = smoothstep(55.0, 120.0, in.camDist);

            if (in.kind == 1u) {
                // `blocks` ("Waits for"): visible right near you, or softly as key live arches from project/far distance.
                baseCol = isUrgent ? u.colLinkUrgent.rgb : (isLive ? u.colLinkActive.rgb : u.colLinkClosed.rgb);
                float baseA = isUrgent ? 0.62 : (isLive ? 0.42 : 0.14);
                float midA = isUrgent ? 0.48 : (isLive ? 0.24 : 0.0);
                alpha = max(baseA * nearPearlVis, midA * farOverviewVis);
            } else if (in.kind == 3u && isCross) {
                // Cross-sphere `related` bridges: whisper-soft from far away + clear if attached to a nearby pearl.
                baseCol = u.colLinkActive.rgb;
                float farCross = (isLive ? (isDark ? 0.08 : 0.095) : (isDark ? 0.03 : 0.04)) * farOverviewVis;
                alpha = max(farCross, (isLive ? 0.32 : 0.12) * nearPearlVis);
            } else {
                // `part-of`, `follows`, same-sphere `related`, `duplicate`:
                // strictly scoped to pearls right next to you unless selected/matched!
                baseCol = isLive ? u.colLinkActive.rgb : u.colLinkClosed.rgb;
                float closeA = (in.kind == 2u) ? (isLive ? 0.24 : 0.08) : (isLive ? 0.30 : 0.10);
                alpha = closeA * nearPearlVis;
            }

            if (isMatch) {
                baseCol = u.colLinkActive.rgb;
                alpha = max(alpha, 0.54);
            }
            if (isSelected) {
                baseCol = (in.kind == 1u) ? u.colLinkSelected.rgb : mix(u.colLinkSelected.rgb, u.colLinkActive.rgb, 0.24);
                alpha = 0.90;
            } else if (isDimmed) {
                // When focused on one pearl or search, clear unrelated threads completely so the focus sings.
                alpha *= 0.05;
            }
        }

        if (alpha < 0.015) { discard_fragment(); }

        float dirBoost = (in.kind == 0u) ? (isTopTether ? mix(1.16, 0.92, in.uv.x) : 1.0) : mix(0.84, 1.14, in.uv.x);
        float3 col = baseCol * dirBoost;

        float endFade = (in.kind == 0u)
            ? smoothstep(0.0, 0.03, in.uv.x) * smoothstep(1.0, 0.97, in.uv.x)
            : smoothstep(0.0, 0.06, in.uv.x) * smoothstep(1.0, 0.94, in.uv.x);
        float fog = clamp(1.0 - exp(-pow(in.camDist / (u.fogColor.w * 0.98), 1.85)), 0.0, 0.88);
        col = mix(col, u.fogColor.rgb, fog * ((in.kind == 0u || isSelected) ? 0.40 : 0.90));

        float finalAlpha = alpha * edge * endFade * (1.0 - fog * ((in.kind == 0u || isSelected) ? 0.35 : 0.85));
        if (finalAlpha < 0.01) { discard_fragment(); }
        return float4(col, finalAlpha);
    }

    // MARK: - 2. Instanced Organic Nacreous Pearls + Project Cores + Commanding You Hearth

    struct PearlOut {
        float4 pos [[position]];
        float2 localUV;
        float3 viewCenter;
        float  radius;
        uint   shape;
        uint   flags;
        uint   seed;
    };

    struct PearlFragOut {
        float4 color [[color(0)]];
        float  depth [[depth(any)]];
    };

    vertex PearlOut pearl_vertex(
        uint vid [[vertex_id]],
        uint iid [[instance_id]],
        const device PearlGPU* pearls [[buffer(0)]],
        constant Uniforms& u [[buffer(1)]]
    ) {
        PearlGPU p = pearls[iid];
        float2 corner[4] = { float2(-1, -1), float2(1, -1), float2(-1, 1), float2(1, 1) };
        bool isSelected = (p.meta.y & 1u) != 0;
        uint shape = p.meta.x;

        // Generous hearth billboard for You (`shape 5`), ringed pad for needsYou/projectCore/selected.
        float pad = 1.18;
        if (shape == 5u) pad = 3.55;
        else if (isSelected) pad = 1.62;
        else if (shape == 4u || shape == 0u) pad = 1.38;
        float2 uv = corner[vid] * pad;

        float r = p.posRadius.w;
        float3 worldPos = p.posRadius.xyz + (u.cameraRight.xyz * uv.x + u.cameraUp.xyz * uv.y) * r;
        float4 viewCenter = u.view * float4(p.posRadius.xyz, 1.0);

        PearlOut o;
        o.pos = u.viewProj * float4(worldPos, 1.0);
        o.localUV = uv;
        o.viewCenter = viewCenter.xyz;
        o.radius = r;
        o.shape = shape;
        o.flags = p.meta.y;
        o.seed = p.meta.z;
        return o;
    }

    static inline float3 rotXY(float3 p, float ax, float ay) {
        float cx = cos(ax), sx = sin(ax);
        float3 q = float3(p.x, p.y * cx - p.z * sx, p.y * sx + p.z * cx);
        float cy = cos(ay), sy = sin(ay);
        return float3(q.x * cy + q.z * sy, q.y, -q.x * sy + q.z * cy);
    }

    static inline float sdTorus(float3 p, float2 t) {
        float2 q = float2(length(p.xz) - t.x, p.y);
        return length(q) - t.y;
    }

    // Smooth subtraction for organic carved grooves without sharp machine edges.
    static inline float opSmoothSubtract(float dSub, float dBase, float k) {
        float h = clamp(0.5 - 0.5 * (dBase + dSub) / k, 0.0, 1.0);
        return mix(dBase, -dSub, h) + k * h * (1.0 - h);
    }

    static inline float3 seedTriple(uint seed) {
        float x = float(seed & 0x3FFu) / 511.5 - 1.0;
        float y = float((seed >> 10) & 0x3FFu) / 511.5 - 1.0;
        float z = float((seed >> 20) & 0x3FFu) / 511.5 - 1.0;
        return float3(x, y, z);
    }

    static inline float mapBody(float3 p, uint shape, float3 rnd) {
        // Gentle per-pearl organic baroque proportions so no two pearls look factory-identical.
        float3 baroque = float3(1.0 + rnd.x * 0.06, 1.0 + rnd.y * 0.055, 1.0 + rnd.z * 0.05);

        if (shape == 0u) {
            // Needs you (explicitly asking): luminous amber baroque pearl cradled by a tilted collar ring.
            float3 q = rotXY(p, rnd.x * 0.35, rnd.y * 0.5);
            float orb = (length(q / baroque) - 0.82) * 0.92;
            float ring = sdTorus(rotXY(p, 0.58 + rnd.z * 0.15, 0.38), float2(1.12, 0.085));
            return min(orb, ring);
        } else if (shape == 1u) {
            // In progress: plump, full-bodied, high-lustre round South Sea pearl.
            float3 q = rotXY(p, rnd.x * 0.6, rnd.y * 0.8);
            return (length(q / baroque) - 0.96) * 0.94;
        } else if (shape == 2u) {
            // Open: quiet satin baroque pearl with a delicate carved equatorial seam (NOT a doughnut!).
            float3 q = rotXY(p, 0.42 + rnd.x * 0.28, rnd.y * 0.7);
            float orb = (length(q / (baroque * float3(0.95, 1.03, 0.95))) - 0.90) * 0.92;
            float seam = sdTorus(q, float2(0.92, 0.125));
            return opSmoothSubtract(seam, orb, 0.065);
        } else if (shape == 3u) {
            // Finished: closed, calm, seamless oblate river-stone pearl.
            float3 q = rotXY(p, 0.36 + rnd.x * 0.25, rnd.y * 0.6);
            float3 s = baroque * float3(0.96, 0.68, 0.96);
            return (length(q / s) - 0.88) * 0.68;
        } else if (shape == 4u) {
            // Project core: sculpted ringed planetoid at the heart of every project sphere.
            float core = length(p) - 0.72;
            float ring = sdTorus(rotXY(p, 0.42, 0.30), float2(1.12, 0.105));
            return min(core, ring);
        } else {
            // You at the centre: luminous mother-of-pearl core inside twin gimbal rings + horizon halo.
            float core = length(p) - 0.66;
            float ringA = sdTorus(rotXY(p, 0.50, 0.34), float2(1.12, 0.082));
            float ringB = sdTorus(rotXY(p, -0.84, 0.62), float2(1.12, 0.082));
            float outer = sdTorus(rotXY(p, 1.18, 0.12), float2(1.42, 0.048));
            return min(min(core, outer), min(ringA, ringB));
        }
    }

    static inline float3 calcNormal(float3 p, uint shape, float3 rnd) {
        const float e = 0.012;
        float2 k = float2(1.0, -1.0);
        return normalize(
            k.xyy * mapBody(p + k.xyy * e, shape, rnd) +
            k.yyx * mapBody(p + k.yyx * e, shape, rnd) +
            k.yxy * mapBody(p + k.yxy * e, shape, rnd) +
            k.xxx * mapBody(p + k.xxx * e, shape, rnd)
        );
    }

    fragment PearlFragOut pearl_fragment(PearlOut in [[stage_in]], constant Uniforms& u [[buffer(1)]]) {
        bool isSelected = (in.flags & 1u) != 0;
        bool isMatch    = (in.flags & 4u) != 0;
        bool isDimmed   = (in.flags & 8u) != 0;
        bool isP0       = (in.flags & 16u) != 0;
        bool isDark     = u.cameraPosMode.w > 0.5;

        float dist2D = length(in.localUV);
        float camDist = max(0.5, -in.viewCenter.z);
        float3 rnd = seedTriple(in.seed);

        float solidBound = (in.shape == 5u) ? 1.56 : ((in.shape == 4u || in.shape == 0u) ? 1.32 : 1.12);
        if (in.shape != 5u && !isSelected && dist2D > solidBound) { discard_fragment(); }

        float startZ = (in.shape >= 4u || in.shape == 0u) ? 1.85 : 1.45;
        float3 ro = float3(in.localUV, startZ);
        float3 rd = float3(0.0, 0.0, -1.0);

        bool hit = false;
        float t = 0.0;
        if (dist2D <= solidBound) {
            int steps = (in.shape >= 4u || in.shape == 0u) ? 22 : ((in.shape == 2u) ? 18 : 14);
            for (int i = 0; i < steps; ++i) {
                float d = mapBody(ro + rd * t, in.shape, rnd);
                if (d < 0.007) { hit = true; break; }
                t += d;
                if (t > startZ * 2.15) { break; }
            }
        }

        // Non-solid halo elements:
        //  - Commanding luminous hearth + compass rings behind You (`shape 5`) so the eye starts there.
        //  - Crisp coral selection ring around selected pearl or tapped project core.
        if (!hit) {
            if (in.shape == 5u && !isDimmed) {
                float glowAlpha = 0.0;
                float3 glowCol = u.colYouGlow.rgb;
                if (isDark) {
                    // Warm observatory hearth radiance + delicate concentric astrolabe compass circles.
                    float radial = exp(-dist2D * 1.18) * 0.42;
                    float ring1 = (1.0 - smoothstep(0.015, 0.048, abs(dist2D - 1.92))) * 0.34;
                    float ring2 = (1.0 - smoothstep(0.012, 0.042, abs(dist2D - 2.68))) * 0.18;
                    glowAlpha = (radial + ring1 + ring2) * smoothstep(3.52, 2.75, dist2D);
                } else {
                    // Sunlit ceramic compass medallion: refined architectural concentric ink circles + warm vignette.
                    float wash = exp(-dist2D * 1.35) * 0.14;
                    float ring1 = (1.0 - smoothstep(0.015, 0.046, abs(dist2D - 1.92))) * 0.36;
                    float ring2 = (1.0 - smoothstep(0.012, 0.040, abs(dist2D - 2.68))) * 0.20;
                    glowAlpha = (wash + ring1 + ring2) * smoothstep(3.52, 2.75, dist2D);
                }
                if (glowAlpha > 0.008) {
                    PearlFragOut out;
                    out.color = float4(glowCol, glowAlpha);
                    // Background depth so the aura never occludes foreground tethers or spheres.
                    out.depth = 0.9990;
                    return out;
                }
            }
            if (isSelected) {
                float ringR = (in.shape == 4u || in.shape == 0u) ? 1.40 : 1.26;
                float ring = 1.0 - smoothstep(0.038, 0.085, abs(dist2D - ringR));
                if (ring > 0.02) {
                    float4 clip = u.proj * float4(in.viewCenter.xy, in.viewCenter.z, 1.0);
                    PearlFragOut out;
                    out.color = float4(u.colCoral.rgb, ring * 0.92);
                    out.depth = clip.z / clip.w;
                    return out;
                }
            }
            discard_fragment();
        }

        float3 pLocal = ro + rd * t;
        float3 n = calcNormal(pLocal, in.shape, rnd);

        // Subtle close-up organic nacre surface depth (soft natural growth undulation, fades cleanly at distance).
        float detailFade = 1.0 - smoothstep(14.0, 44.0, camDist);
        if (detailFade > 0.01 && in.shape <= 3u) {
            float3 gp = pLocal * 4.4 + rnd * 7.5;
            float3 micro = float3(
                cos(gp.x) * sin(gp.y * 1.15),
                sin(gp.y) * cos(gp.z * 1.15),
                cos(gp.z) * sin(gp.x * 1.15)
            );
            n = normalize(n + micro * (0.040 * detailFade));
        }

        // Base material colour + subtle per-pearl natural nacre orient shift (rose-cream / champagne / silver).
        float3 baseCol;
        if (in.shape == 0u) baseCol = u.colNeedsYou.rgb;
        else if (in.shape == 1u) baseCol = u.colInProgress.rgb;
        else if (in.shape == 2u) baseCol = u.colOpen.rgb;
        else if (in.shape == 3u) baseCol = u.colClosed.rgb;
        else if (in.shape == 4u) baseCol = u.colProjectCore.rgb;
        else baseCol = u.colYouCore.rgb;

        if (in.shape <= 3u) {
            float3 orient = float3(rnd.x * 0.048, rnd.y * 0.026, -rnd.x * 0.036);
            baseCol = clamp(baseCol + orient * (in.shape == 3u ? 0.55 : 1.0), 0.04, 0.98);
        }

        // Subtle natural seam shadow inside the equatorial cleft of open pearls so state reads cleanly without colour.
        float seamShade = 1.0;
        if (in.shape == 2u) {
            float3 q = rotXY(pLocal, 0.42 + rnd.x * 0.28, rnd.y * 0.7);
            float eqBand = 1.0 - smoothstep(0.05, 0.19, abs(q.y));
            seamShade = 1.0 - eqBand * (isDark ? 0.36 : 0.42);
        }

        // Dignified non-amber sheen band for Priority 0 live pearls so importance reads subtly.
        float p0Band = 0.0;
        if (isP0 && in.shape <= 2u) {
            float3 q = rotXY(pLocal, 0.32, 0.25);
            p0Band = 1.0 - smoothstep(0.03, 0.095, abs(q.y));
        }

        // Pearl lighting: wrapped subsurface translucency + soft broad nacre sheen + crisp wet specular pinpoint.
        float3 keyDir = normalize(float3(-0.42, 0.72, 0.55));
        float3 fillDir = normalize(float3(0.58, -0.32, 0.44));
        float3 viewDir = float3(0.0, 0.0, 1.0);

        float ndlRaw = dot(n, keyDir);
        float wrapDiff = clamp((ndlRaw + 0.46) / 1.46, 0.0, 1.0);
        float fill = max(dot(n, fillDir), 0.0);
        float3 halfV = normalize(keyDir + viewDir);
        float ndh = max(dot(n, halfV), 0.0);
        float fresnel = pow(1.0 - max(dot(n, viewDir), 0.0), 2.3);

        // Lustre hierarchy: in-progress & You gleam deepest; open is quiet satin; finished is calm velvet matte.
        float broadSheen = pow(ndh, (in.shape == 3u) ? 9.0 : 14.0);
        float wetPinpoint = pow(ndh, (in.shape == 1u || in.shape == 5u) ? 84.0 : ((in.shape == 0u || in.shape == 4u) ? 62.0 : 38.0));

        float3 nacreHighlight = mix(float3(1.0, 0.97, 0.92), float3(0.96, 0.98, 1.0), clamp(rnd.z * 0.5 + 0.5, 0.0, 1.0));
        float3 col;

        if (isDark) {
            float ambient = (in.shape == 5u) ? 0.40 : ((in.shape == 3u) ? 0.25 : ((in.shape == 2u) ? 0.27 : 0.32));
            float diffWeight = (in.shape == 5u) ? 0.56 : ((in.shape == 2u) ? 0.58 : ((in.shape == 3u) ? 0.52 : 0.66));
            float sheenW = (in.shape == 1u) ? 0.28 : ((in.shape == 5u) ? 0.24 : ((in.shape == 0u || in.shape == 4u) ? 0.26 : ((in.shape == 2u) ? 0.16 : 0.09)));
            float pinW   = (in.shape == 1u) ? 0.46 : ((in.shape == 5u) ? 0.42 : ((in.shape == 0u || in.shape == 4u) ? 0.44 : ((in.shape == 2u) ? 0.20 : 0.08)));

            col = baseCol * (ambient + wrapDiff * diffWeight + fill * 0.18) * seamShade;
            col += mix(baseCol, nacreHighlight, 0.52) * (broadSheen * sheenW);
            col += nacreHighlight * (wetPinpoint * pinW);

            // Soft translucent nacre orient at grazing angles (stronger on active pearls & You, restrained on open/closed).
            float rimBoost = (in.shape == 5u) ? 0.34 : ((in.shape == 1u) ? 0.28 : ((in.shape == 0u) ? 0.34 : ((in.shape == 4u) ? 0.26 : ((in.shape == 2u) ? 0.14 : 0.06))));
            col += mix(baseCol, nacreHighlight, 0.35) * fresnel * rimBoost;
            if (in.shape == 1u || in.shape == 0u) {
                col += baseCol * 0.07;
            } else if (in.shape == 5u) {
                col += baseCol * 0.05;
            }
            if (p0Band > 0.01) {
                col = mix(col, nacreHighlight * 0.92, p0Band * 0.38);
            }
        } else {
            // Sunlit ceramic & pearl studio: soft creamy daylight wrap + glossy wet pinpoint + tactile dark-edge rim.
            float ambient = (in.shape == 3u) ? 0.58 : ((in.shape == 2u) ? 0.52 : ((in.shape == 5u) ? 0.42 : 0.46));
            float diffWeight = (in.shape == 2u) ? 0.48 : 0.56;
            float sheenW = (in.shape == 1u || in.shape == 5u) ? 0.34 : ((in.shape == 0u || in.shape == 4u) ? 0.28 : ((in.shape == 2u) ? 0.18 : 0.10));
            float pinW   = (in.shape == 1u || in.shape == 5u) ? 0.68 : ((in.shape == 0u || in.shape == 4u) ? 0.52 : ((in.shape == 2u) ? 0.24 : 0.12));

            col = baseCol * (ambient + wrapDiff * diffWeight + fill * 0.16) * seamShade;
            col += mix(baseCol, nacreHighlight, 0.65) * (broadSheen * sheenW);
            col += float3(1.0, 0.99, 0.97) * (wetPinpoint * pinW);

            float edgeShade = (in.shape == 3u) ? 0.16 : ((in.shape == 2u) ? 0.22 : 0.26);
            col *= (1.0 - fresnel * edgeShade);
            if (p0Band > 0.01) {
                col = mix(col, float3(0.96, 0.94, 0.90), p0Band * 0.34);
            }
        }

        if (isSelected) {
            col = mix(col, u.colCoral.rgb, 0.16);
        } else if (isMatch) {
            col = mix(col, float3(1.0, 0.98, 0.93), isDark ? 0.15 : 0.09);
        }

        if (isDimmed) {
            col = mix(col, u.fogColor.rgb, isDark ? 0.72 : 0.68);
        }

        float fog = clamp(1.0 - exp(-pow(camDist / u.fogColor.w, 1.85)), 0.0, 0.88);
        col = mix(col, u.fogColor.rgb, fog * ((isSelected || isMatch || in.shape == 5u) ? 0.25 : 1.0));

        float3 hitView = in.viewCenter + float3(pLocal.xy, pLocal.z) * in.radius;
        float4 clip = u.proj * float4(hitView, 1.0);
        float outDepth = clamp(clip.z / clip.w, 0.0, 0.9999);

        PearlFragOut out;
        out.color = float4(col, 1.0);
        out.depth = outDepth;
        return out;
    }
    """
}
