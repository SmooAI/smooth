import Combine
import MetalKit
import SwiftUI
import simd

#if os(macOS)
import AppKit
#elseif os(iOS)
import UIKit
#endif

// MARK: - Projected overlay items

struct ProjectedProjectLabel: Identifiable {
    let project: ProjectSphere
    let point: CGPoint
    let depth: Float
    let compact: Bool
    let isSelected: Bool
    var id: String { project.id }

    /// A name made for a folder can be a whole sentence.
    static func short(_ name: String) -> String {
        name.count > 26 ? "\(name.prefix(15))…\(name.suffix(8))" : name
    }

    /// About how wide it is drawn, to keep names off each other.
    static func width(of project: ProjectSphere, compact: Bool) -> CGFloat {
        let name = CGFloat(short(project.name).count)
        guard !compact else { return name * 6.4 + 18 }
        let count = project.liveCount > 0 ? CGFloat("\(project.liveCount) live".count) * 6 + 8 : 0
        return name * 7.4 + count + (project.needsYouCount > 0 ? 34 : 0) + 24
    }
}

struct ProjectedPearlLabel: Identifiable {
    let placed: PlacedPearl
    let point: CGPoint
    let depth: Float
    let isSelected: Bool
    var id: String { placed.id }
}

// MARK: - Interactive state & flight controller

@MainActor
final class SpaceController: ObservableObject {
    let layout: SpaceLayout
    @Published var pose: CameraPose
    @Published var selectedIndex: Int?
    @Published var selectedProjectIndex: Int?
    @Published var searchQuery: String = "" {
        didSet {
            if !searchQuery.isEmpty { cancelEntrance() }
            updateSearch()
        }
    }
    @Published var isSearchOpen: Bool = false
    @Published var showClosed: Bool = true {
        didSet { syncRenderState() }
    }
    @Published var showInViewList: Bool = false
    /// What the controls cover: no name goes under them.
    var chrome = EdgeInsets(top: 68, leading: 0, bottom: 58, trailing: 0)
    @Published var viewportSize: CGSize = CGSize(width: 1280, height: 800) {
        // The far view fits the window it is seen in.
        didSet {
            guard flight == nil, pose == layout.homePose(aspect: Self.aspect(oldValue)), oldValue != viewportSize else { return }
            pose = home
            onRequestDraw?()
        }
    }

    @Published private(set) var searchProjectResults: [ProjectSphere] = []
    @Published private(set) var searchResults: [PlacedPearl] = []
    @Published private(set) var searchMatchIndices: Set<Int> = []

    // Active flight / keyboard movement state (idle = zero frames drawn).
    private var flight: CameraFlight?
    private var isEntranceFlight: Bool = false
    private var hasPlayedEntrance: Bool = false
    private let shouldPlayEntranceOnAppear: Bool
    private var heldKeys: Set<String> = []
    private var velocity: SIMD3<Float> = .zero
    private var lastTickTime: CFTimeInterval = 0
    var onRequestDraw: (() -> Void)?
    var onAnimationStateChange: ((Bool) -> Void)?
    var onClose: (() -> Void)?
    var reduceMotion: Bool = false

    init(layout: SpaceLayout, initialPose: CameraPose? = nil, playEntrance: Bool = true) {
        self.layout = layout
        if let initialPose {
            self.pose = initialPose
            self.shouldPlayEntranceOnAppear = false
        } else {
            self.pose = layout.homePose()
            self.shouldPlayEntranceOnAppear = playEntrance
        }
    }

    private static func aspect(_ size: CGSize) -> Float { size.height > 0 ? Float(size.width / size.height) : 1.6 }
    private var aspect: Float { Self.aspect(viewportSize) }
    var home: CameraPose { layout.homePose(aspect: aspect) }

    var selectedPearl: PlacedPearl? {
        guard let i = selectedIndex, layout.pearls.indices.contains(i) else { return nil }
        return layout.pearls[i]
    }

    var selectedProject: ProjectSphere? {
        guard let i = selectedProjectIndex, layout.projects.indices.contains(i) else { return nil }
        return layout.projects[i]
    }

    var hasOpenCard: Bool {
        selectedPearl != nil || selectedProject != nil
    }

    var isAnimating: Bool {
        flight != nil || !heldKeys.isEmpty || simd_length_squared(velocity) > 0.0004
    }

    func renderState(isDark: Bool) -> SpaceRenderState {
        SpaceRenderState(
            selectedIndex: selectedIndex,
            selectedProjectIndex: selectedProjectIndex,
            searchMatchIndices: searchMatchIndices,
            showClosed: showClosed,
            isDark: isDark
        )
    }

    // MARK: - Entrance pullback (starts close to You, pulls back once to far view)

    func beginEntranceIfNeeded(reduceMotion: Bool) {
        self.reduceMotion = reduceMotion
        guard shouldPlayEntranceOnAppear, !hasPlayedEntrance else { return }
        hasPlayedEntrance = true
        if reduceMotion {
            pose = home
            onAnimationStateChange?(false)
            onRequestDraw?()
            return
        }
        let start = layout.entrancePose(aspect: aspect)
        let end = home
        pose = start
        let now = CACurrentMediaTime()
        flight = CameraFlight(from: start, to: end, startTime: now, duration: 2.1, easeOutOnly: true)
        isEntranceFlight = true
        lastTickTime = now
        onAnimationStateChange?(true)
        onRequestDraw?()
    }

    private func cancelEntrance() {
        if isEntranceFlight {
            flight = nil
            isEntranceFlight = false
            onAnimationStateChange?(isAnimating)
            onRequestDraw?()
        }
    }

    /// A hand on the camera ends its flight, and the frames that go with it.
    private func stopFlight() {
        guard flight != nil else { return }
        flight = nil
        onAnimationStateChange?(isAnimating)
    }

    // MARK: - Navigation

    func flyHome() {
        cancelEntrance()
        selectedIndex = nil
        selectedProjectIndex = nil
        fly(to: home)
    }

    func flyToProject(_ projectIndex: Int, select: Bool = true) {
        guard layout.projects.indices.contains(projectIndex) else { return }
        cancelEntrance()
        selectedIndex = nil
        selectedProjectIndex = select ? projectIndex : nil
        fly(to: beside(layout.projectPose(index: projectIndex, offsetRight: select && !isNarrow), layout.projects[projectIndex].center, isCovered: select))
    }

    func flyToPearl(_ index: Int, select: Bool = true, offsetForCard: Bool = true) {
        guard layout.pearls.indices.contains(index) else { return }
        cancelEntrance()
        selectedProjectIndex = nil
        if select { selectedIndex = index }
        fly(to: beside(layout.pearlPose(index: index, offsetRight: select && offsetForCard && !isNarrow), layout.pearls[index].position, isCovered: select && offsetForCard))
    }

    private var isNarrow: Bool { viewportSize.width < 680 }
    /// The list of what was found covers the left; on a phone a card replaces it.
    var isListingHits: Bool { isSearchOpen || !searchQuery.isEmpty && !(isNarrow && hasOpenCard) }

    /// On a phone the card is below: back off a bit and look lower, so that what
    /// it is about is above it.
    private func beside(_ pose: CameraPose, _ target: SIMD3<Float>, isCovered: Bool) -> CameraPose {
        guard isNarrow, isCovered else { return pose }
        var seen = pose
        seen.position = target - pose.forward * simd_distance(pose.position, target) * 1.7
        seen.pitch = (seen.pitch - 0.16).clamped(to: -1.42 ... 1.42)
        return seen
    }

    func selectPearl(_ index: Int?) {
        cancelEntrance()
        selectedProjectIndex = nil
        selectedIndex = index
        syncRenderState()
    }

    func selectProject(_ index: Int?) {
        cancelEntrance()
        selectedIndex = nil
        selectedProjectIndex = index
        syncRenderState()
    }

    func fly(to target: CameraPose) {
        isEntranceFlight = false
        velocity = .zero
        if reduceMotion {
            flight = nil
            pose = target
            onAnimationStateChange?(false)
            onRequestDraw?()
        } else {
            let now = CACurrentMediaTime()
            flight = CameraFlight(from: pose, to: target, startTime: now, duration: 0.70)
            lastTickTime = now
            onAnimationStateChange?(true)
            onRequestDraw?()
        }
    }

    func escape() {
        if isEntranceFlight {
            // Skipping the entrance cleanly lands at the far overview.
            flight = nil
            isEntranceFlight = false
            pose = home
            onAnimationStateChange?(false)
            onRequestDraw?()
            return
        }
        if isSearchOpen || !searchQuery.isEmpty {
            searchQuery = ""
            isSearchOpen = false
            syncRenderState()
            return
        }
        if showInViewList {
            showInViewList = false
            return
        }
        if selectedIndex != nil || selectedProjectIndex != nil {
            selectedIndex = nil
            selectedProjectIndex = nil
            syncRenderState()
            return
        }
        onClose?()
    }

    // MARK: - Direct camera controls

    func look(deltaX: Float, deltaY: Float) {
        cancelEntrance()
        stopFlight()
        pose.yaw += deltaX * 0.0048
        pose.pitch = (pose.pitch - deltaY * 0.0048).clamped(to: -1.42 ... 1.42)
        onRequestDraw?()
    }

    func move(forward: Float, right: Float, up: Float) {
        cancelEntrance()
        stopFlight()
        let speedScale = max(0.35, min(3.4, simd_length(pose.position) / 72.0))
        let delta = pose.forward * (forward * speedScale)
            + pose.right * (right * speedScale)
            + SIMD3<Float>(0, up * speedScale, 0)
        pose.position = clampedPosition(pose.position + delta)
        onRequestDraw?()
    }

    func setKey(_ key: String, down: Bool) {
        if down {
            cancelEntrance()
            flight = nil
            if heldKeys.isEmpty { lastTickTime = CACurrentMediaTime() }
            heldKeys.insert(key)
            onAnimationStateChange?(true)
        } else {
            heldKeys.remove(key)
        }
        onRequestDraw?()
    }

    func clearKeys() {
        heldKeys.removeAll()
        velocity = .zero
        onAnimationStateChange?(isAnimating)
    }

    func tick(now: CFTimeInterval) {
        // Runs in every frame. A still camera must not ask for the next one.
        guard isAnimating else { return }
        let dt = Float(min(0.05, max(0.001, now - lastTickTime)))
        lastTickTime = now

        if let active = flight {
            let res = active.pose(at: now)
            pose = res.pose
            if res.done {
                flight = nil
                isEntranceFlight = false
            }
        }

        if !heldKeys.isEmpty || simd_length_squared(velocity) > 0.0004 {
            var wish = SIMD3<Float>.zero
            if heldKeys.contains("w") || heldKeys.contains("up") { wish += pose.forward }
            if heldKeys.contains("s") || heldKeys.contains("down") { wish -= pose.forward }
            if heldKeys.contains("d") || heldKeys.contains("right") { wish += pose.right }
            if heldKeys.contains("a") || heldKeys.contains("left") { wish -= pose.right }
            if heldKeys.contains("e") || heldKeys.contains("space") { wish.y += 1 }
            if heldKeys.contains("q") || heldKeys.contains("c") { wish.y -= 1 }

            let boost: Float = heldKeys.contains("shift") ? 2.4 : 1.0
            let baseSpeed = max(24.0, min(160.0, simd_length(pose.position) * 0.72)) * boost
            if simd_length_squared(wish) > 1e-4 {
                wish = simd_normalize(wish) * baseSpeed
                velocity = simd_mix(velocity, wish, SIMD3<Float>(repeating: min(1.0, dt * 11.0)))
            } else {
                velocity *= exp(-dt * 12.0)
                if simd_length_squared(velocity) < 0.0004 { velocity = .zero }
            }
            pose.position = clampedPosition(pose.position + velocity * dt)
        }

        if !isAnimating {
            onAnimationStateChange?(false)
        }
    }

    func tap(at point: CGPoint, in size: CGSize) {
        if isEntranceFlight {
            // Tap during entrance skips straight to far view (or focuses whatever you tapped).
            flight = nil
            isEntranceFlight = false
            if let target = pose.pickTarget(at: point, viewport: size, layout: layout) {
                handlePick(target)
            } else {
                pose = home
                onAnimationStateChange?(false)
                onRequestDraw?()
            }
            return
        }
        if let target = pose.pickTarget(at: point, viewport: size, layout: layout) {
            handlePick(target)
        } else if selectedIndex != nil || selectedProjectIndex != nil {
            selectedIndex = nil
            selectedProjectIndex = nil
            syncRenderState()
        }
    }

    private func handlePick(_ target: PickTarget) {
        switch target {
        case .you:
            flyHome()
        case let .project(pIdx):
            flyToProject(pIdx, select: true)
        case let .pearl(i):
            flyToPearl(i, select: true)
        }
    }

    private func clampedPosition(_ p: SIMD3<Float>) -> SIMD3<Float> {
        let maxR = max(380, layout.worldRadius * 2.8, simd_length(home.position) * 1.2)
        let len = simd_length(p)
        if len > maxR {
            return p * (maxR / len)
        }
        return p
    }

    // MARK: - Search

    private func updateSearch() {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        if q.isEmpty {
            searchProjectResults = []
            searchResults = []
            searchMatchIndices = []
        } else {
            searchProjectResults = layout.searchProjects(q, limit: 4)
            let hits = layout.search(q, limit: 24)
            searchResults = hits
            searchMatchIndices = Set(hits.map(\.index))
        }
        syncRenderState()
    }

    func commitTopSearchResult() {
        if let first = searchResults.first {
            isSearchOpen = false
            flyToPearl(first.index, select: true)
        } else if let proj = searchProjectResults.first {
            isSearchOpen = false
            flyToProject(proj.index, select: true)
        }
    }

    private func syncRenderState() {
        onRequestDraw?()
    }

    // MARK: - Projected 2D labels (collision-culled)

    var isCloseUpView: Bool {
        if let sel = selectedPearl, simd_distance(pose.position, sel.position) < 28 {
            return true
        }
        if selectedProjectIndex != nil {
            return false
        }
        for proj in layout.projects {
            let d = simd_distance(pose.position, proj.center)
            if d < proj.radius + 24 && d > proj.radius - 18 {
                return true
            }
        }
        return false
    }

    func projectedYouPoint(in size: CGSize) -> CGPoint? {
        guard size.width > 100, size.height > 100, !isCloseUpView else { return nil }
        let anchor = layout.youPosition + SIMD3<Float>(0, layout.youRadius * 1.48 + 3.2, 0)
        guard let proj = pose.project(anchor, viewport: size) else { return nil }
        let leftSafe: CGFloat = isListingHits ? 452 : 64
        let rightSafe: CGFloat = hasOpenCard && size.width > 760 ? size.width - 376 : size.width - 64
        guard proj.point.x > leftSafe, proj.point.x < rightSafe,
              proj.point.y > chrome.top, proj.point.y < size.height - chrome.bottom
        else { return nil }
        return proj.point
    }

    func projectedProjects(in size: CGSize) -> [ProjectedProjectLabel] {
        guard size.width > 100, size.height > 100 else { return [] }
        if isCloseUpView { return [] }

        let leftSafe: CGFloat = isListingHits ? 452 : 12
        let rightSafe: CGFloat = hasOpenCard && size.width > 760 ? size.width - 376 : size.width - 12
        let topSafe = chrome.top
        let bottomSafe = size.height - chrome.bottom

        var candidates: [(ProjectSphere, CGPoint, Float, Int, Bool)] = []
        for proj in layout.projects {
            let camDistToCenter = simd_distance(pose.position, proj.center)
            let isSel = (selectedProjectIndex == proj.index)
            let yLift = (isSel || camDistToCenter < proj.radius * 3.5) ? (proj.coreRadius + 2.6) : (proj.radius + 3.4)
            let anchor = proj.center + SIMD3<Float>(0, yLift, 0)
            guard let p2 = pose.project(anchor, viewport: size) else { continue }
            guard p2.point.x > leftSafe, p2.point.x < rightSafe,
                  p2.point.y > topSafe, p2.point.y < bottomSafe
            else { continue }

            var rank = Int(max(0, 320 - p2.depth))
            if isSel { rank += 1200 }
            else if proj.depth == 1 { rank += 380 }
            else if proj.totalCount >= 20 { rank += 220 }
            else if proj.totalCount >= 6 { rank += 130 }
            else { rank += 40 }
            if proj.liveCount > 0 { rank += 35 }
            let compact = !isSel && proj.totalCount < 30 && p2.depth > 140
            candidates.append((proj, p2.point, p2.depth, rank, compact))
        }

        candidates.sort { $0.3 > $1.3 }

        var occupied: [CGRect] = []
        if let youPt = projectedYouPoint(in: size) {
            occupied.append(CGRect(x: youPt.x - 48, y: youPt.y - 18, width: 96, height: 36))
        }

        var out: [ProjectedProjectLabel] = []
        for (proj, pt, depth, _, compact) in candidates {
            let w = ProjectedProjectLabel.width(of: proj, compact: compact)
            // A long name near the edge moves in rather than being cut off.
            let pt = CGPoint(x: min(max(pt.x, w * 0.5 + 8), max(size.width - w * 0.5 - 8, w * 0.5 + 8)), y: pt.y)
            let rect = CGRect(x: pt.x - w * 0.5 - 3, y: pt.y - 16, width: w + 6, height: 32)
            if occupied.contains(where: { $0.intersects(rect) }) { continue }
            occupied.append(rect)
            out.append(ProjectedProjectLabel(project: proj, point: pt, depth: depth, compact: compact, isSelected: selectedProjectIndex == proj.index))
            if out.count >= 12 { break }
        }
        return out
    }

    func projectedPearlLabels(in size: CGSize) -> [ProjectedPearlLabel] {
        guard size.width > 100, size.height > 100 else { return [] }
        // When inspecting a project sphere from outside, keep focus on project labels unless searching.
        if selectedProjectIndex != nil && searchMatchIndices.isEmpty { return [] }

        var candidates: [(PlacedPearl, CGPoint, Float, Int)] = []
        let leftSafe: CGFloat = isListingHits ? 452 : 64
        let rightSafe: CGFloat = hasOpenCard && size.width > 760 ? size.width - 376 : size.width - 70

        var neighborSet = Set<Int>()
        if let sel = selectedIndex {
            neighborSet.insert(sel)
            for item in layout.outgoingRelations(sel) { neighborSet.insert(item.pearl.index) }
            for item in layout.incomingRelations(sel) { neighborSet.insert(item.pearl.index) }
        }

        for p in layout.pearls {
            if !showClosed && p.pearl.status == .closed && !neighborSet.contains(p.index) { continue }
            let isSel = (selectedIndex == p.index)
            let isNeigh = neighborSet.contains(p.index)
            let isMatch = searchMatchIndices.contains(p.index)

            let d = simd_distance(pose.position, p.position)
            let maxRange: Float = isSel ? 260 : (isNeigh || isMatch ? 140 : (p.pearl.status == .inProgress || p.needsYou ? 30 : 16))
            guard d < maxRange else { continue }

            let labelPos = p.position + SIMD3<Float>(0, p.radius + 0.72, 0)
            guard let proj = pose.project(labelPos, viewport: size) else { continue }
            guard proj.point.x > leftSafe, proj.point.x < rightSafe,
                  proj.point.y > 72, proj.point.y < size.height - 64
            else { continue }

            var rank = Int(max(0, 150 - proj.depth))
            if isSel { rank += 1000 }
            else if isNeigh { rank += 300 }
            else if isMatch { rank += 220 }
            else if p.needsYou { rank += 160 }
            else if p.pearl.status == .inProgress { rank += 90 }
            rank += min(50, p.linkDegree * 5)
            candidates.append((p, proj.point, proj.depth, rank))
        }

        candidates.sort { $0.3 > $1.3 }
        var out: [ProjectedPearlLabel] = []
        var occupied: [CGRect] = []
        for (p, pt, depth, _) in candidates {
            let rect = CGRect(x: pt.x - 84, y: pt.y - 16, width: 168, height: 30)
            if occupied.contains(where: { $0.intersects(rect) }) { continue }
            occupied.append(rect)
            out.append(ProjectedPearlLabel(placed: p, point: pt, depth: depth, isSelected: selectedIndex == p.index))
            if out.count >= 7 { break }
        }
        return out
    }

    func visibleProjectsForVoiceOver(in size: CGSize) -> [ProjectSphere] {
        layout.projects.filter { proj in
            guard let p2 = pose.project(proj.center, viewport: size) else { return false }
            return p2.point.x >= 0 && p2.point.x <= size.width && p2.point.y >= 0 && p2.point.y <= size.height
        }
    }

    func visiblePearlsForVoiceOver(in size: CGSize, limit: Int = 20) -> [PlacedPearl] {
        var visible: [(Float, PlacedPearl)] = []
        for p in layout.pearls {
            if !showClosed && p.pearl.status == .closed { continue }
            guard let proj = pose.project(p.position, viewport: size) else { continue }
            guard proj.point.x >= 0, proj.point.x <= size.width,
                  proj.point.y >= 0, proj.point.y <= size.height
            else { continue }
            visible.append((proj.depth, p))
        }
        visible.sort { a, b in
            if a.1.needsYou != b.1.needsYou { return a.1.needsYou }
            if a.1.pearl.status == .inProgress, b.1.pearl.status != .inProgress { return true }
            if b.1.pearl.status == .inProgress, a.1.pearl.status != .inProgress { return false }
            if a.1.pearl.isLive != b.1.pearl.isLive { return a.1.pearl.isLive }
            return a.0 < b.0
        }
        return visible.prefix(limit).map(\.1)
    }
}

// MARK: - Top-level cross-platform SwiftUI view

public struct SpaceView: View {
    @StateObject private var controller: SpaceController
    private let onOpen: (String) -> Void
    private let onOpenProject: ((String) -> Void)?
    private let onClose: (() -> Void)?
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(
        data: SpaceData,
        needsYou: Set<String> = [],
        onOpen: @escaping (String) -> Void,
        onOpenProject: ((String) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        let layout = SpaceLayout.build(from: data, needsYou: needsYou)
        _controller = StateObject(wrappedValue: SpaceController(layout: layout, playEntrance: true))
        self.onOpen = onOpen
        self.onOpenProject = onOpenProject
        self.onClose = onClose
    }

    init(
        layout: SpaceLayout,
        initialPose: CameraPose? = nil,
        playEntrance: Bool = true,
        onOpen: @escaping (String) -> Void,
        onOpenProject: ((String) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        _controller = StateObject(wrappedValue: SpaceController(layout: layout, initialPose: initialPose, playEntrance: playEntrance))
        self.onOpen = onOpen
        self.onOpenProject = onOpenProject
        self.onClose = onClose
    }

    public var body: some View {
        let palette = Look.Palette.forScheme(colorScheme)
        GeometryReader { geo in
            // Names are laid over the picture, so both have to be the whole screen.
            ZStack {
                SpaceMetalHost(controller: controller, isDark: palette.isDark)
                SpaceHUD(
                    controller: controller,
                    palette: palette,
                    onOpen: onOpen,
                    onOpenProject: onOpenProject,
                    onClose: onClose,
                    insets: geo.safeAreaInsets
                )
            }
            .ignoresSafeArea()
        }
        .ignoresSafeArea(.keyboard)
        .background(palette.ground)
        .onAppear {
            controller.onClose = onClose
            controller.beginEntranceIfNeeded(reduceMotion: reduceMotion)
        }
        .onChange(of: reduceMotion) { _, next in
            controller.reduceMotion = next
        }
    }
}

// MARK: - Pure SwiftUI HUD overlay (reused directly by `--shot` offscreen renderer)

struct SpaceHUD: View {
    @ObservedObject var controller: SpaceController
    let palette: Look.Palette
    let onOpen: (String) -> Void
    var onOpenProject: ((String) -> Void)?
    var onClose: (() -> Void)?
    var isSnapshot: Bool = false
    /// What a notch or a home bar takes of the screen.
    var insets = EdgeInsets()
    @FocusState private var searchFocused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GeometryReader { geo in
            let size = geo.size
            let youPoint = controller.projectedYouPoint(in: size)
            let projectLabels = controller.projectedProjects(in: size)
            let pearlLabels = controller.projectedPearlLabels(in: size)

            ZStack(alignment: .topLeading) {
                // 0. Commanding "You" anchor badge at the centre
                if let pt = youPoint {
                    Button {
                        controller.flyHome()
                    } label: {
                        HStack(spacing: Look.Space.xs) {
                            ZStack {
                                Circle()
                                    .strokeBorder(palette.ink.opacity(0.6), lineWidth: 1.2)
                                    .frame(width: 11, height: 11)
                                Circle()
                                    .fill(palette.ink)
                                    .frame(width: 4.5, height: 4.5)
                            }
                            Text("You")
                                .font(Look.TextStyle.cardTitle)
                                .foregroundStyle(palette.ink)
                        }
                        .padding(.horizontal, Look.Space.md)
                        .padding(.vertical, Look.Space.xs)
                        .background(palette.surface, in: Capsule())
                        .overlay(Capsule().strokeBorder(palette.borderStrong, lineWidth: 1.4))
                    }
                    .buttonStyle(.plain)
                    .position(pt)
                    .accessibilityLabel("You, centre of your projects")
                }

                // 1. Projected project sphere labels (tap opens Project Card & frames sphere)
                ForEach(projectLabels) { item in
                    Button {
                        controller.flyToProject(item.project.index, select: true)
                    } label: {
                        HStack(spacing: Look.Space.xs) {
                            Text(ProjectedProjectLabel.short(item.project.name))
                                .font((item.compact ? Look.TextStyle.micro : Look.TextStyle.label).weight(.semibold))
                                .foregroundStyle(palette.ink)
                            if !item.compact && item.project.liveCount > 0 {
                                Text("\(item.project.liveCount) live")
                                    .font(Look.TextStyle.micro)
                                    .monospacedDigit()
                                    .foregroundStyle(palette.muted)
                            }
                            if item.project.needsYouCount > 0 {
                                HStack(spacing: 3) {
                                    PearlStateGlyph(shape: .needsYou, palette: palette, size: 10)
                                    Text("\(item.project.needsYouCount)")
                                        .font(Look.TextStyle.micro.weight(.semibold))
                                        .monospacedDigit()
                                        .foregroundStyle(palette.amber)
                                }
                            }
                        }
                        .padding(.horizontal, item.compact ? Look.Space.sm : Look.Space.sm + 2)
                        .padding(.vertical, item.compact ? 3 : Look.Space.xxs + 1)
                        .background(item.isSelected ? palette.surfaceElevated : palette.panel, in: Capsule())
                        .overlay(Capsule().strokeBorder(item.isSelected ? palette.coral : palette.borderStrong, lineWidth: item.isSelected ? 1.5 : 1))
                    }
                    .buttonStyle(.plain)
                    .position(item.point)
                    .accessibilityLabel("\(item.project.name), \(item.project.liveCount) active pearls")
                }

                // 2. Projected nearby / connected pearl labels
                ForEach(pearlLabels) { item in
                    Button {
                        controller.flyToPearl(item.placed.index, select: true)
                    } label: {
                        HStack(spacing: Look.Space.xs) {
                            PearlStateGlyph(shape: item.placed.shape, palette: palette, size: 10)
                            Text(item.placed.pearl.title)
                                .font(item.isSelected ? Look.TextStyle.label.weight(.semibold) : Look.TextStyle.caption)
                                .foregroundStyle(palette.ink)
                                .lineLimit(1)
                        }
                        .padding(.horizontal, Look.Space.sm)
                        .padding(.vertical, Look.Space.xxs)
                        .background(item.isSelected ? palette.surfaceElevated : palette.panel, in: RoundedRectangle(cornerRadius: Look.Radius.sm, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: Look.Radius.sm, style: .continuous).strokeBorder(item.isSelected ? palette.coral : palette.border, lineWidth: item.isSelected ? 1.5 : 1))
                    }
                    .buttonStyle(.plain)
                    .position(item.point)
                    .accessibilityLabel("\(item.placed.pearl.title), \(item.placed.shape.plainLabel), \(item.placed.pearl.project)")
                }

                // 3. Top toolbar (search, filter, home, in-view VoiceOver list, close)
                VStack(alignment: .leading, spacing: Look.Space.sm) {
                    if isCompact(size) {
                        HStack(spacing: Look.Space.sm) {
                            searchBar
                            if let onClose { toolbarButton(title: "Done", systemImage: "xmark", action: onClose) }
                        }
                        HStack(spacing: Look.Space.sm) {
                            filterToggle
                            Spacer(minLength: 0)
                            wayfinding
                        }
                    } else {
                        HStack(spacing: Look.Space.sm) {
                            searchBar.frame(width: 268)
                            Spacer(minLength: Look.Space.sm)
                            filterToggle
                            wayfinding
                            if let onClose { toolbarButton(title: "Done", systemImage: "xmark", action: onClose) }
                        }
                    }

                    if controller.isListingHits {
                        searchDropdown
                    }
                }
                .padding(Look.Space.lg)
                .padding(insets)

                // 4. Selected pearl OR project detail card. A phone has room for this or the search.
                if isCompact(size), controller.isSearchOpen {
                    EmptyView()
                } else if let placed = controller.selectedPearl {
                    cardContainer(size: size) {
                        pearlCard(placed)
                    }
                } else if let project = controller.selectedProject {
                    cardContainer(size: size) {
                        projectCard(project)
                    }
                }

                // 5. Plain-English "In view" list (great for VoiceOver and jumping to small projects)
                if controller.showInViewList {
                    inViewDrawer(size: size)
                        .padding(.top, chrome(size).top)
                        .padding(.leading, Look.Space.lg + insets.leading)
                }

                // 6. Quiet bottom legend & flight hints
                VStack {
                    Spacer()
                    HStack(alignment: .bottom, spacing: Look.Space.md) {
                        legendPill
                        Spacer()
                        #if os(macOS)
                        if !controller.hasOpenCard && !controller.isSearchOpen {
                            Text("Drag to look · Scroll or WASD to fly · H home")
                                .font(Look.TextStyle.micro)
                                .foregroundStyle(palette.muted)
                                .padding(.horizontal, Look.Space.sm + 2)
                                .padding(.vertical, Look.Space.xs)
                                .background(palette.panel, in: Capsule())
                                .overlay(Capsule().strokeBorder(palette.border, lineWidth: 1))
                        }
                        #endif
                    }
                    .padding(Look.Space.lg)
                    .padding(.bottom, insets.bottom)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                // A card on a phone covers it.
                .opacity(isCompact(size) && controller.hasOpenCard ? 0 : 1)
            }
            .onAppear {
                controller.chrome = chrome(size)
                controller.viewportSize = size
            }
            .onChange(of: size) { _, next in
                controller.chrome = chrome(next)
                controller.viewportSize = next
            }
            .onChange(of: searchFocused) { _, isTyping in if isTyping { controller.isSearchOpen = true } }
        }
    }

    /// As high as what is in it, and scrolls when that is more than `height`.
    private func scrollsAbove<Content: View>(_ height: CGFloat, @ViewBuilder _ content: () -> Content) -> some View {
        ViewThatFits(in: .vertical) {
            content()
            ScrollView(content: content)
        }
        .frame(maxHeight: height)
        .fixedSize(horizontal: false, vertical: true)
    }

    private func isCompact(_ size: CGSize) -> Bool { size.width < 680 }

    /// What the controls cover, at the top and at the bottom.
    private func chrome(_ size: CGSize) -> EdgeInsets {
        EdgeInsets(top: insets.top + (isCompact(size) ? 124 : 68), leading: 0, bottom: insets.bottom + 58, trailing: 0)
    }

    @ViewBuilder
    private var wayfinding: some View {
        toolbarButton(title: "Home", systemImage: "house") { controller.flyHome() }
            .accessibilityHint("Fly back to You at the centre")
        toolbarButton(title: "In view", systemImage: "list.bullet", active: controller.showInViewList) {
            controller.showInViewList.toggle()
        }
    }

    @ViewBuilder
    private func cardContainer<Content: View>(size: CGSize, @ViewBuilder content: () -> Content) -> some View {
        if isCompact(size) {
            VStack {
                Spacer()
                content()
                    .padding(Look.Space.md)
                    .padding(.bottom, insets.bottom)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            HStack {
                Spacer()
                VStack {
                    Spacer(minLength: insets.top + 66)
                    content()
                        .frame(width: 336)
                    Spacer()
                }
                .padding(.trailing, Look.Space.lg)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    // MARK: - Toolbar components

    private var searchBar: some View {
        let shape = RoundedRectangle(cornerRadius: Look.Radius.md, style: .continuous)
        return HStack(spacing: Look.Space.sm) {
            Image(systemName: "magnifyingglass")
                .font(Look.TextStyle.caption)
                .foregroundStyle(palette.muted)
            if isSnapshot {
                Text(controller.searchQuery.isEmpty ? "Find a pearl or project…" : controller.searchQuery)
                    .font(Look.TextStyle.body)
                    .foregroundStyle(controller.searchQuery.isEmpty ? palette.faint : palette.ink)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                TextField("Find a pearl or project…", text: $controller.searchQuery)
                    .textFieldStyle(.plain)
                    .font(Look.TextStyle.body)
                    .foregroundStyle(palette.ink)
                    .focused($searchFocused)
                    .onSubmit { controller.commitTopSearchResult() }
            }
            if !controller.searchQuery.isEmpty {
                Button {
                    controller.searchQuery = ""
                    controller.isSearchOpen = false
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(Look.TextStyle.caption)
                        .foregroundStyle(palette.faint)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear search")
            }
        }
        .padding(.horizontal, Look.Space.md)
        .padding(.vertical, Look.Space.xs + 2)
        .frame(minHeight: Self.touch)
        .background(palette.panel, in: shape)
        .overlay(shape.strokeBorder(searchFocused ? palette.borderStrong : palette.border, lineWidth: 1))
    }

    private var searchDropdown: some View {
        let shape = RoundedRectangle(cornerRadius: Look.Radius.lg, style: .continuous)
        let projHits = controller.searchProjectResults
        let hits = controller.searchResults
        return VStack(alignment: .leading, spacing: 0) {
            if controller.searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                Text("Type a pearl title or project name to fly straight there.")
                    .font(Look.TextStyle.caption)
                    .foregroundStyle(palette.muted)
                    .padding(Look.Space.md)
            } else if hits.isEmpty && projHits.isEmpty {
                Text("Nothing matches “\(controller.searchQuery)”.")
                    .font(Look.TextStyle.callout)
                    .foregroundStyle(palette.muted)
                    .padding(Look.Space.md)
            } else {
                if !projHits.isEmpty {
                    Text("PROJECTS")
                        .font(Look.TextStyle.sectionHeader)
                        .tracking(0.6)
                        .foregroundStyle(palette.faint)
                        .padding(.horizontal, Look.Space.md)
                        .padding(.top, Look.Space.sm)
                        .padding(.bottom, Look.Space.xxs)
                    ForEach(projHits) { proj in
                        Button {
                            controller.isSearchOpen = false
                            controller.flyToProject(proj.index, select: true)
                        } label: {
                            HStack(spacing: Look.Space.sm) {
                                Image(systemName: "circle.circle")
                                    .font(Look.TextStyle.caption)
                                    .foregroundStyle(palette.muted)
                                Text(proj.name)
                                    .font(Look.TextStyle.callout.weight(.medium))
                                    .foregroundStyle(palette.ink)
                                Spacer()
                                Text("\(proj.liveCount) live")
                                    .font(Look.TextStyle.micro)
                                    .foregroundStyle(palette.muted)
                            }
                            .padding(.horizontal, Look.Space.md)
                            .padding(.vertical, Look.Space.xs)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                    if !hits.isEmpty {
                        Rectangle().fill(palette.border).frame(height: 1)
                    }
                }

                if !hits.isEmpty {
                    HStack {
                        Text("\(hits.count)\(hits.count == 24 ? "+" : "") MATCHING \(hits.count == 1 ? "PEARL" : "PEARLS")")
                            .font(Look.TextStyle.sectionHeader)
                            .tracking(0.6)
                            .foregroundStyle(palette.faint)
                        Spacer()
                        #if os(macOS)
                        Text("Return to fly")
                            .font(Look.TextStyle.micro)
                            .foregroundStyle(palette.faint)
                        #endif
                    }
                    .padding(.horizontal, Look.Space.md)
                    .padding(.vertical, Look.Space.sm)

                    Rectangle().fill(palette.border).frame(height: 1)

                    if isSnapshot {
                        VStack(alignment: .leading, spacing: 2) {
                            ForEach(hits.prefix(7)) { placed in
                                searchResultRow(placed)
                            }
                        }
                        .padding(Look.Space.xs)
                    } else {
                        scrollsAbove(260) {
                            VStack(alignment: .leading, spacing: 2) {
                                ForEach(hits) { placed in
                                    searchResultRow(placed)
                                }
                            }
                            .padding(Look.Space.xs)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: 344, alignment: .leading)
        .background(palette.surface, in: shape)
        .overlay(shape.strokeBorder(palette.borderStrong, lineWidth: 1))
    }

    private func searchResultRow(_ placed: PlacedPearl) -> some View {
        Button {
            controller.isSearchOpen = false
            controller.flyToPearl(placed.index, select: true)
        } label: {
            HStack(spacing: Look.Space.sm) {
                PearlStateGlyph(shape: placed.shape, palette: palette, size: 12)
                VStack(alignment: .leading, spacing: 1) {
                    Text(placed.pearl.title)
                        .font(Look.TextStyle.callout.weight(.medium))
                        .foregroundStyle(palette.ink)
                        .lineLimit(1)
                    Text("\(placed.pearl.project) · \(placed.shape.plainLabel) · \(placed.pearl.created)")
                        .font(Look.TextStyle.micro)
                        .foregroundStyle(palette.muted)
                        .lineLimit(1)
                }
                Spacer()
            }
            .padding(.horizontal, Look.Space.sm + 2)
            .padding(.vertical, Look.Space.xs + 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    /// A finger needs 44 points; a pointer takes what the text needs.
    #if os(iOS)
    private static let touch: CGFloat? = 44
    #else
    private static let touch: CGFloat? = nil
    #endif

    private var filterToggle: some View {
        let outer = RoundedRectangle(cornerRadius: Look.Radius.md, style: .continuous)
        return HStack(spacing: 2) {
            filterPill("All", isOn: controller.showClosed) { controller.showClosed = true }
            filterPill("Live", isOn: !controller.showClosed) { controller.showClosed = false }
        }
        .padding(2)
        .background(palette.panel, in: outer)
        .overlay(outer.strokeBorder(palette.border, lineWidth: 1))
    }

    private func filterPill(_ title: String, isOn: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(Look.TextStyle.caption.weight(isOn ? .semibold : .regular))
                .foregroundStyle(isOn ? palette.ink : palette.muted)
                .padding(.horizontal, Look.Space.sm + 2)
                .padding(.vertical, Look.Space.xxs + 1)
                .frame(minHeight: Self.touch.map { $0 - 4 })
                .background(isOn ? palette.surfaceElevated : .clear, in: RoundedRectangle(cornerRadius: Look.Radius.sm, style: .continuous))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private func toolbarButton(title: String, systemImage: String, active: Bool = false, action: @escaping () -> Void) -> some View {
        let shape = RoundedRectangle(cornerRadius: Look.Radius.md, style: .continuous)
        return Button(action: action) {
            HStack(spacing: Look.Space.xs) {
                Image(systemName: systemImage)
                    .font(Look.TextStyle.caption)
                Text(title)
                    .font(Look.TextStyle.caption.weight(.medium))
            }
            .foregroundStyle(palette.ink)
            .padding(.horizontal, Look.Space.sm + 2)
            .padding(.vertical, Look.Space.xs + 1)
            .frame(minHeight: Self.touch)
            .contentShape(Rectangle())
            .background(active ? palette.surfaceElevated : palette.panel, in: shape)
            .overlay(shape.strokeBorder(active ? palette.borderStrong : palette.border, lineWidth: 1))
        }
        .buttonStyle(.plain)
    }

    // MARK: - Project detail card (name, how much is live, what is newest, Open)

    private func projectCard(_ project: ProjectSphere) -> some View {
        let parentProject = project.parentIndex.map { controller.layout.projects[$0] }
        let newest = controller.layout.newestPearls(in: project.index, limit: 4)
        let children = project.childIndices.map { controller.layout.projects[$0] }
        let shape = RoundedRectangle(cornerRadius: Look.Radius.xl, style: .continuous)
        let statBox = RoundedRectangle(cornerRadius: Look.Radius.md, style: .continuous)

        return VStack(alignment: .leading, spacing: Look.Space.md) {
            HStack(alignment: .center, spacing: Look.Space.sm) {
                Image(systemName: "circle.circle")
                    .font(Look.TextStyle.caption.weight(.semibold))
                    .foregroundStyle(palette.muted)
                if let parent = parentProject {
                    Button {
                        controller.flyToProject(parent.index, select: true)
                    } label: {
                        Text("Part of \(parent.name)")
                            .font(Look.TextStyle.caption.weight(.medium))
                            .foregroundStyle(palette.muted)
                    }
                    .buttonStyle(.plain)
                } else {
                    Text("Top-level project")
                        .font(Look.TextStyle.caption)
                        .foregroundStyle(palette.muted)
                }
                Spacer()
                Button { controller.selectProject(nil) } label: {
                    Image(systemName: "xmark")
                        .font(Look.TextStyle.micro.weight(.semibold))
                        .foregroundStyle(palette.muted)
                        .frame(width: 22, height: 22)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close project details")
            }

            VStack(alignment: .leading, spacing: Look.Space.xs) {
                HStack(alignment: .firstTextBaseline, spacing: Look.Space.sm) {
                    Text(project.name)
                        .font(Look.TextStyle.title)
                        .foregroundStyle(palette.ink)
                    if project.needsYouCount > 0 {
                        HStack(spacing: 4) {
                            PearlStateGlyph(shape: .needsYou, palette: palette, size: 10)
                            Text("\(project.needsYouCount) needs you")
                                .font(Look.TextStyle.micro.weight(.semibold))
                                .foregroundStyle(palette.amber)
                        }
                        .padding(.horizontal, Look.Space.xs + 2)
                        .padding(.vertical, 2)
                        .background(palette.amberWash, in: Capsule())
                    }
                }

                // How much is live
                HStack(spacing: Look.Space.md) {
                    projectStat(value: "\(project.liveCount)", label: "Live", highlight: palette.ink)
                    projectStat(value: "\(project.inProgressCount)", label: "In progress", highlight: palette.online)
                    projectStat(value: "\(project.openCount)", label: "Open", highlight: palette.muted)
                    projectStat(value: "\(project.closedCount)", label: "Finished", highlight: palette.faint)
                }
                .padding(.horizontal, Look.Space.sm + 2)
                .padding(.vertical, Look.Space.sm)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(palette.fieldGround, in: statBox)
                .overlay(statBox.strokeBorder(palette.border, lineWidth: 1))
            }

            if !children.isEmpty {
                VStack(alignment: .leading, spacing: Look.Space.xs) {
                    Text("INCLUDES \(children.count) PROJECT\(children.count == 1 ? "" : "S")")
                        .font(Look.TextStyle.sectionHeader)
                        .tracking(0.6)
                        .foregroundStyle(palette.faint)
                    HStack(spacing: Look.Space.xs) {
                        ForEach(children.prefix(4)) { child in
                            Button {
                                controller.flyToProject(child.index, select: true)
                            } label: {
                                Text(child.name)
                                    .font(Look.TextStyle.micro.weight(.medium))
                                    .foregroundStyle(palette.ink)
                                    .padding(.horizontal, Look.Space.sm)
                                    .padding(.vertical, 3)
                                    .background(palette.surfaceElevated, in: Capsule())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            if !newest.isEmpty {
                VStack(alignment: .leading, spacing: Look.Space.xs) {
                    Text("NEWEST")
                        .font(Look.TextStyle.sectionHeader)
                        .tracking(0.6)
                        .foregroundStyle(palette.faint)
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(newest.enumerated()), id: \.element.id) { idx, item in
                            if idx > 0 { Rectangle().fill(palette.border).frame(height: 1) }
                            Button {
                                controller.flyToPearl(item.index, select: true)
                            } label: {
                                HStack(spacing: Look.Space.sm) {
                                    PearlStateGlyph(shape: item.shape, palette: palette, size: 10)
                                    Text(item.pearl.title)
                                        .font(Look.TextStyle.caption)
                                        .foregroundStyle(palette.ink)
                                        .lineLimit(1)
                                    Spacer()
                                    Text(item.pearl.updated.isEmpty ? item.pearl.created : item.pearl.updated)
                                        .font(Look.TextStyle.micro)
                                        .monospacedDigit()
                                        .foregroundStyle(palette.faint)
                                }
                                .padding(.horizontal, Look.Space.sm + 2)
                                .padding(.vertical, Look.Space.xs + 1)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .background(palette.fieldGround, in: statBox)
                    .overlay(statBox.strokeBorder(palette.border, lineWidth: 1))
                }
            }

            if let onOpenProject {
                Button {
                    onOpenProject(project.name)
                } label: {
                    Text("Open")
                        .font(Look.TextStyle.label.weight(.semibold))
                        .foregroundStyle(Color.white)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, Look.Space.sm)
                        .background(palette.coral, in: RoundedRectangle(cornerRadius: Look.Radius.md, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Open \(project.name)")
            }
        }
        .padding(Look.Space.lg)
        .background(palette.surface, in: shape)
        .overlay(shape.strokeBorder(palette.borderStrong, lineWidth: 1))
    }

    private func projectStat(value: String, label: String, highlight: Color) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(value)
                .font(Look.TextStyle.cardTitle)
                .monospacedDigit()
                .foregroundStyle(highlight)
            Text(label)
                .font(Look.TextStyle.micro)
                .foregroundStyle(palette.faint)
        }
    }

    // MARK: - Selected pearl detail card

    private func pearlCard(_ placed: PlacedPearl) -> some View {
        let p = placed.pearl
        let project = controller.layout.projects[placed.projectIndex]
        let parentProjectName = project.parentIndex.map { controller.layout.projects[$0].name }
        let groups = controller.layout.relationGroups(for: placed.index)
        let shape = RoundedRectangle(cornerRadius: Look.Radius.xl, style: .continuous)

        return VStack(alignment: .leading, spacing: Look.Space.md) {
            HStack(alignment: .center, spacing: Look.Space.sm) {
                PearlStateGlyph(shape: placed.shape, palette: palette, size: 13)
                Text(placed.shape.plainLabel)
                    .font(Look.TextStyle.label.weight(.semibold))
                    .foregroundStyle(placed.needsYou ? palette.amber : (p.status == .inProgress ? palette.online : palette.muted))
                Text("· \(p.plainKind)")
                    .font(Look.TextStyle.caption)
                    .foregroundStyle(palette.muted)
                if p.priority <= 1 {
                    // Priority 0 looks dignified & important, NEVER amber.
                    Text("P\(p.priority)")
                        .font(Look.TextStyle.micro.weight(.semibold))
                        .foregroundStyle(p.priority == 0 ? palette.ink : palette.muted)
                        .padding(.horizontal, Look.Space.xs + 1)
                        .padding(.vertical, 1)
                        .background(palette.surfaceElevated, in: Capsule())
                        .overlay(Capsule().strokeBorder(p.priority == 0 ? palette.borderStrong : palette.border, lineWidth: 1))
                }
                Spacer()
                Button { controller.selectPearl(nil) } label: {
                    Image(systemName: "xmark")
                        .font(Look.TextStyle.micro.weight(.semibold))
                        .foregroundStyle(palette.muted)
                        .frame(width: 22, height: 22)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close details")
            }

            VStack(alignment: .leading, spacing: Look.Space.xs) {
                Text(p.title)
                    .font(Look.TextStyle.title)
                    .foregroundStyle(palette.ink)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: Look.Space.xs) {
                    Button {
                        controller.flyToProject(placed.projectIndex, select: true)
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: "circle.circle")
                                .font(Look.TextStyle.micro)
                            Text(parentProjectName.map { "\(p.project) · in \($0)" } ?? p.project)
                                .font(Look.TextStyle.caption.weight(.medium))
                        }
                        .foregroundStyle(palette.ink)
                        .padding(.horizontal, Look.Space.sm)
                        .padding(.vertical, 2)
                        .background(palette.surfaceElevated, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    Text(p.created)
                        .font(Look.TextStyle.micro)
                        .foregroundStyle(palette.faint)
                }
            }

            if !groups.isEmpty {
                if isSnapshot {
                    VStack(alignment: .leading, spacing: Look.Space.sm + 2) {
                        ForEach(groups.prefix(3)) { group in
                            relationSection(
                                title: "\(group.title.uppercased()) · \(group.items.count)",
                                items: Array(group.items.prefix(3)),
                                currentProject: p.project
                            )
                        }
                    }
                } else {
                    scrollsAbove(280) {
                        VStack(alignment: .leading, spacing: Look.Space.sm + 2) {
                            ForEach(groups) { group in
                                relationSection(
                                    title: "\(group.title.uppercased()) · \(group.items.count)",
                                    items: Array(group.items.prefix(5)),
                                    currentProject: p.project
                                )
                            }
                        }
                    }
                }
            }

            Button {
                onOpen(p.id)
            } label: {
                Text("Open")
                    .font(Look.TextStyle.label.weight(.semibold))
                    .foregroundStyle(Color.white)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, Look.Space.sm)
                    .background(palette.coral, in: RoundedRectangle(cornerRadius: Look.Radius.md, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(p.title)")
        }
        .padding(Look.Space.lg)
        .background(palette.surface, in: shape)
        .overlay(shape.strokeBorder(palette.borderStrong, lineWidth: 1))
    }

    private func relationSection(title: String, items: [PlacedPearl], currentProject: String) -> some View {
        let box = RoundedRectangle(cornerRadius: Look.Radius.md, style: .continuous)
        return VStack(alignment: .leading, spacing: Look.Space.xs) {
            Text(title)
                .font(Look.TextStyle.sectionHeader)
                .tracking(0.6)
                .foregroundStyle(palette.faint)
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(items.enumerated()), id: \.element.id) { idx, target in
                    if idx > 0 { Rectangle().fill(palette.border).frame(height: 1) }
                    Button {
                        controller.flyToPearl(target.index, select: true)
                    } label: {
                        HStack(spacing: Look.Space.sm) {
                            PearlStateGlyph(shape: target.shape, palette: palette, size: 10)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(target.pearl.title)
                                    .font(Look.TextStyle.caption)
                                    .foregroundStyle(palette.ink)
                                    .lineLimit(1)
                                if target.pearl.project != currentProject {
                                    Text(target.pearl.project)
                                        .font(Look.TextStyle.micro)
                                        .foregroundStyle(palette.muted)
                                        .lineLimit(1)
                                }
                            }
                            Spacer()
                            Image(systemName: "arrow.right")
                                .font(.system(size: 9))
                                .foregroundStyle(palette.faint)
                        }
                        .padding(.horizontal, Look.Space.sm + 2)
                        .padding(.vertical, Look.Space.xs + 1)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .background(palette.fieldGround, in: box)
            .overlay(box.strokeBorder(palette.border, lineWidth: 1))
        }
    }

    // MARK: - VoiceOver / In-view plain list

    private func inViewDrawer(size: CGSize) -> some View {
        let visibleProjects = controller.visibleProjectsForVoiceOver(in: size)
        let items = controller.visiblePearlsForVoiceOver(in: size)
        let shape = RoundedRectangle(cornerRadius: Look.Radius.lg, style: .continuous)
        return VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("IN VIEW · \(visibleProjects.count) PROJECTS · \(items.count) PEARLS")
                    .font(Look.TextStyle.sectionHeader)
                    .tracking(0.6)
                    .foregroundStyle(palette.faint)
                Spacer()
                Button { controller.showInViewList = false } label: {
                    Image(systemName: "xmark")
                        .font(Look.TextStyle.micro.weight(.semibold))
                        .foregroundStyle(palette.muted)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close in view list")
            }
            .padding(Look.Space.md)

            Rectangle().fill(palette.border).frame(height: 1)

            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    if !visibleProjects.isEmpty {
                        ForEach(visibleProjects.prefix(12)) { proj in
                            Button {
                                controller.flyToProject(proj.index, select: true)
                            } label: {
                                HStack(spacing: Look.Space.sm) {
                                    Image(systemName: "circle.circle")
                                        .font(Look.TextStyle.caption)
                                        .foregroundStyle(palette.muted)
                                    Text(proj.name)
                                        .font(Look.TextStyle.callout.weight(.medium))
                                        .foregroundStyle(palette.ink)
                                    Spacer()
                                    Text("\(proj.liveCount) live / \(proj.totalCount)")
                                        .font(Look.TextStyle.micro)
                                        .foregroundStyle(palette.muted)
                                }
                                .padding(.horizontal, Look.Space.sm + 2)
                                .padding(.vertical, Look.Space.xs)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                        Rectangle().fill(palette.border).frame(height: 1).padding(.vertical, Look.Space.xxs)
                    }
                    ForEach(items) { placed in
                        Button {
                            controller.flyToPearl(placed.index, select: true)
                        } label: {
                            HStack(spacing: Look.Space.sm) {
                                PearlStateGlyph(shape: placed.shape, palette: palette, size: 11)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(placed.pearl.title)
                                        .font(Look.TextStyle.callout)
                                        .foregroundStyle(palette.ink)
                                        .lineLimit(1)
                                    Text("\(placed.pearl.project) · \(placed.shape.plainLabel)")
                                        .font(Look.TextStyle.micro)
                                        .foregroundStyle(palette.muted)
                                }
                                Spacer()
                            }
                            .padding(.horizontal, Look.Space.sm + 2)
                            .padding(.vertical, Look.Space.xs)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(Look.Space.xs)
            }
            .frame(maxHeight: 360)
        }
        .frame(width: 316)
        .background(palette.surface, in: shape)
        .overlay(shape.strokeBorder(palette.borderStrong, lineWidth: 1))
    }

    // MARK: - Shape legend

    private var legendPill: some View {
        HStack(spacing: Look.Space.md) {
            if controller.layout.needsYouCount > 0 {
                legendItem(.needsYou, "Needs you")
            }
            legendItem(.inProgress, "In progress")
            legendItem(.open, "Open")
            if controller.showClosed {
                legendItem(.closed, "Finished")
            }
        }
        .padding(.horizontal, Look.Space.md)
        .padding(.vertical, Look.Space.xs + 1)
        .background(palette.panel, in: Capsule())
        .overlay(Capsule().strokeBorder(palette.border, lineWidth: 1))
    }

    private func legendItem(_ shape: PearlShape, _ label: String) -> some View {
        HStack(spacing: Look.Space.xxs + 1) {
            PearlStateGlyph(shape: shape, palette: palette, size: 10)
            Text(label)
                .font(Look.TextStyle.micro)
                .foregroundStyle(palette.muted)
        }
    }
}

// MARK: - Platform MetalKit host (macOS + iOS)

private extension MTKView {
    /// Frame after frame while something moves, else only when asked.
    func runs(_ isMoving: Bool) {
        enableSetNeedsDisplay = !isMoving
        isPaused = !isMoving
    }
}

#if os(macOS)
private struct SpaceMetalHost: NSViewRepresentable {
    let controller: SpaceController
    let isDark: Bool

    func makeNSView(context: Context) -> SpaceMacMTKView {
        SpaceMacMTKView(controller: controller, isDark: isDark)
    }

    func updateNSView(_ view: SpaceMacMTKView, context: Context) {
        view.sync(isDark: isDark)
    }
}

@MainActor
private final class SpaceMacMTKView: MTKView {
    private let controller: SpaceController
    private var renderer: SpaceRenderer?
    private var dragStart: CGPoint?
    private var dragLast: CGPoint?
    private var didDrag = false

    init(controller: SpaceController, isDark: Bool) {
        self.controller = controller
        let r = SpaceRenderer(layout: controller.layout, initialPose: controller.pose, initialState: controller.renderState(isDark: isDark))
        self.renderer = r
        super.init(frame: .zero, device: r?.device ?? MTLCreateSystemDefaultDevice())
        colorPixelFormat = .bgra8Unorm
        depthStencilPixelFormat = .depth32Float
        preferredFramesPerSecond = 120
        runs(controller.isAnimating)
        delegate = r

        r?.onWillDraw = { [weak self] now in
            guard let self else { return }
            self.controller.tick(now: now)
            self.renderer?.pose = self.controller.pose
        }
        controller.onRequestDraw = { [weak self] in
            guard let self else { return }
            self.renderer?.pose = self.controller.pose
            self.renderer?.state = self.controller.renderState(isDark: self.renderer?.state.isDark ?? true)
            self.setNeedsDisplay(self.bounds)
        }
        controller.onAnimationStateChange = { [weak self] active in
            guard let self else { return }
            self.runs(active)
        }
    }

    @available(*, unavailable)
    required init(coder: NSCoder) { fatalError("init(coder:) unavailable") }

    func sync(isDark: Bool) {
        renderer?.pose = controller.pose
        renderer?.state = controller.renderState(isDark: isDark)
        setNeedsDisplay(bounds)
    }

    override var acceptsFirstResponder: Bool { true }

    override func resignFirstResponder() -> Bool {
        controller.clearKeys()
        return super.resignFirstResponder()
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        let p = convert(event.locationInWindow, from: nil)
        dragStart = p
        dragLast = p
        didDrag = false
    }

    override func mouseDragged(with event: NSEvent) {
        let p = convert(event.locationInWindow, from: nil)
        guard let last = dragLast, let start = dragStart else { return }
        if hypot(p.x - start.x, p.y - start.y) > 4 { didDrag = true }
        let dx = Float(p.x - last.x)
        let dy = Float(p.y - last.y)
        controller.look(deltaX: dx, deltaY: -dy)
        dragLast = p
    }

    override func mouseUp(with event: NSEvent) {
        defer { dragStart = nil; dragLast = nil }
        guard !didDrag else { return }
        let p = convert(event.locationInWindow, from: nil)
        let topLeft = CGPoint(x: p.x, y: bounds.height - p.y)
        controller.tap(at: topLeft, in: bounds.size)
    }

    override func scrollWheel(with event: NSEvent) {
        let dx = Float(event.scrollingDeltaX)
        let dy = Float(event.scrollingDeltaY)
        let scale: Float = event.hasPreciseScrollingDeltas ? 0.14 : 1.8
        if event.modifierFlags.contains(.option) || event.modifierFlags.contains(.shift) {
            controller.move(forward: 0, right: -dx * scale, up: dy * scale)
        } else {
            controller.move(forward: dy * scale, right: -dx * scale * 0.7, up: 0)
        }
    }

    override func magnify(with event: NSEvent) {
        controller.move(forward: Float(event.magnification) * 42.0, right: 0, up: 0)
    }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { // Escape
            controller.escape()
            return
        }
        if let key = mapKey(event) {
            if key == "h" || key == "0" {
                controller.flyHome()
                return
            }
            controller.setKey(key, down: true)
            if event.modifierFlags.contains(.shift) { controller.setKey("shift", down: true) }
        } else {
            super.keyDown(with: event)
        }
    }

    override func keyUp(with event: NSEvent) {
        if let key = mapKey(event) {
            controller.setKey(key, down: false)
        }
    }

    override func flagsChanged(with event: NSEvent) {
        controller.setKey("shift", down: event.modifierFlags.contains(.shift))
    }

    private func mapKey(_ event: NSEvent) -> String? {
        switch event.keyCode {
        case 126: return "up"
        case 125: return "down"
        case 123: return "left"
        case 124: return "right"
        case 49:  return "space"
        default: break
        }
        guard let ch = event.charactersIgnoringModifiers?.lowercased(), ch.count == 1 else { return nil }
        if ["w", "a", "s", "d", "q", "e", "c", "h", "0"].contains(ch) { return ch }
        return nil
    }
}

#elseif os(iOS)
private struct SpaceMetalHost: UIViewRepresentable {
    let controller: SpaceController
    let isDark: Bool

    func makeUIView(context: Context) -> SpaceiOSMTKView {
        SpaceiOSMTKView(controller: controller, isDark: isDark)
    }

    func updateUIView(_ view: SpaceiOSMTKView, context: Context) {
        view.sync(isDark: isDark)
    }
}

@MainActor
private final class SpaceiOSMTKView: MTKView {
    private let controller: SpaceController
    private var renderer: SpaceRenderer?
    private var lastPan: CGPoint = .zero
    private var lastScale: CGFloat = 1.0

    init(controller: SpaceController, isDark: Bool) {
        self.controller = controller
        let r = SpaceRenderer(layout: controller.layout, initialPose: controller.pose, initialState: controller.renderState(isDark: isDark))
        self.renderer = r
        super.init(frame: .zero, device: r?.device ?? MTLCreateSystemDefaultDevice())
        colorPixelFormat = .bgra8Unorm
        depthStencilPixelFormat = .depth32Float
        preferredFramesPerSecond = 120
        runs(controller.isAnimating)
        delegate = r

        r?.onWillDraw = { [weak self] now in
            guard let self else { return }
            self.controller.tick(now: now)
            self.renderer?.pose = self.controller.pose
        }
        controller.onRequestDraw = { [weak self] in
            guard let self else { return }
            self.renderer?.pose = self.controller.pose
            self.renderer?.state = self.controller.renderState(isDark: self.renderer?.state.isDark ?? true)
            self.setNeedsDisplay()
        }
        controller.onAnimationStateChange = { [weak self] active in
            guard let self else { return }
            self.runs(active)
        }

        let pan = UIPanGestureRecognizer(target: self, action: #selector(handlePan(_:)))
        pan.minimumNumberOfTouches = 1
        pan.maximumNumberOfTouches = 2
        addGestureRecognizer(pan)

        let pinch = UIPinchGestureRecognizer(target: self, action: #selector(handlePinch(_:)))
        addGestureRecognizer(pinch)

        let tap = UITapGestureRecognizer(target: self, action: #selector(handleTap(_:)))
        addGestureRecognizer(tap)
    }

    @available(*, unavailable)
    required init(coder: NSCoder) { fatalError("init(coder:) unavailable") }

    func sync(isDark: Bool) {
        renderer?.pose = controller.pose
        renderer?.state = controller.renderState(isDark: isDark)
        setNeedsDisplay()
    }

    @objc private func handlePan(_ g: UIPanGestureRecognizer) {
        let p = g.location(in: self)
        if g.state == .began {
            lastPan = p
            return
        }
        let dx = Float(p.x - lastPan.x)
        let dy = Float(p.y - lastPan.y)
        lastPan = p
        if g.numberOfTouches >= 2 {
            controller.move(forward: 0, right: -dx * 0.14, up: dy * 0.14)
        } else {
            controller.look(deltaX: dx * 1.25, deltaY: dy * 1.25)
        }
    }

    @objc private func handlePinch(_ g: UIPinchGestureRecognizer) {
        if g.state == .began {
            lastScale = g.scale
            return
        }
        let delta = Float(g.scale - lastScale)
        lastScale = g.scale
        controller.move(forward: delta * 46.0, right: 0, up: 0)
    }

    @objc private func handleTap(_ g: UITapGestureRecognizer) {
        let p = g.location(in: self)
        controller.tap(at: p, in: bounds.size)
    }
}
#endif
