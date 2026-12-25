import Foundation
import simd

// MARK: - Data model (pure Swift, no AppKit/UIKit)

enum PearlStatus: String, Codable, Hashable, Sendable {
    case open
    case inProgress = "in_progress"
    case closed

    var plainName: String {
        switch self {
        case .open: "Open"
        case .inProgress: "In progress"
        case .closed: "Finished"
        }
    }
}

/// Visual pearl form encoding state quietly without relying on colour alone.
enum PearlShape: Int, Hashable, Sendable {
    case needsYou = 0   // Luminous amber baroque pearl with tilted collar ring (explicitly in needsYou)
    case inProgress = 1 // Plump, high-lustre full round pearl
    case open = 2       // Smaller satin baroque pearl with delicate equatorial seam
    case closed = 3     // Smooth, calm oblate river-stone pearl

    var plainLabel: String {
        switch self {
        case .needsYou: "Needs you"
        case .inProgress: "In progress"
        case .open: "Open"
        case .closed: "Finished"
        }
    }
}

/// All supported pearl-to-pearl link kinds (`blocks`, `part-of`, `related`, `follows`, `duplicate`).
enum LinkKind: Equatable, Hashable, Sendable, Codable {
    case blocks
    case partOf
    case related
    case follows
    case duplicate
    case other(String)

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        switch raw {
        case "blocks": self = .blocks
        case "part-of", "part_of", "partOf": self = .partOf
        case "related": self = .related
        case "follows": self = .follows
        case "duplicate": self = .duplicate
        default: self = .other(raw)
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .blocks: try c.encode("blocks")
        case .partOf: try c.encode("part-of")
        case .related: try c.encode("related")
        case .follows: try c.encode("follows")
        case .duplicate: try c.encode("duplicate")
        case let .other(s): try c.encode(s)
        }
    }

    /// Shader style code (0 = project tether is reserved in renderer).
    var gpuCode: UInt32 {
        switch self {
        case .blocks: 1
        case .partOf: 2
        case .related: 3
        case .follows: 4
        case .duplicate: 5
        case .other: 3
        }
    }

    /// Display priority in the Pearl Detail Card (most actionable first).
    var cardOrder: Int {
        switch self {
        case .blocks: 0
        case .partOf: 1
        case .follows: 2
        case .related: 3
        case .duplicate: 4
        case .other: 5
        }
    }

    var outgoingLabel: String {
        switch self {
        case .blocks: "Waits for"
        case .partOf: "Part of"
        case .related: "Related to"
        case .follows: "Follows"
        case .duplicate: "Duplicate of"
        case let .other(s): s.replacingOccurrences(of: "-", with: " ").capitalized
        }
    }

    var incomingLabel: String {
        switch self {
        case .blocks: "Waiting on this"
        case .partOf: "Contains"
        case .related: "Related to"
        case .follows: "Followed by"
        case .duplicate: "Has duplicate"
        case let .other(s): s.replacingOccurrences(of: "-", with: " ").capitalized
        }
    }
}

struct ProjectSpec: Codable, Hashable, Sendable {
    let name: String
    let partOf: String?
    /// Its folder.
    var path: String?
}

struct Pearl: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let project: String
    let title: String
    let status: PearlStatus
    let priority: Int
    let kind: String
    let parent: String?
    let created: String
    let updated: String

    var isLive: Bool { status != .closed }

    var plainKind: String {
        kind.prefix(1).uppercased() + kind.dropFirst()
    }
}

struct PearlLink: Codable, Hashable, Sendable {
    let from: String
    let to: String
    let kind: LinkKind

    private enum CodingKeys: String, CodingKey { case from, to, kind }

    init(from: String, to: String, kind: LinkKind = .blocks) {
        self.from = from
        self.to = to
        self.kind = kind
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        from = try c.decode(String.self, forKey: .from)
        to = try c.decode(String.self, forKey: .to)
        kind = (try? c.decode(LinkKind.self, forKey: .kind)) ?? .blocks
    }
}

struct SpaceData: Codable, Sendable {
    let pearls: [Pearl]
    let links: [PearlLink]
    let projects: [ProjectSpec]?
    /// IDs of pearls whose agent is genuinely asking for you right now (amber).
    /// Priority 0 alone never turns a pearl amber.
    let needsYou: [String]?

    init(pearls: [Pearl], links: [PearlLink], projects: [ProjectSpec]? = nil, needsYou: [String]? = nil) {
        self.pearls = pearls
        self.links = links
        self.projects = projects
        self.needsYou = needsYou
    }
}

// MARK: - Laid-out world structures

struct PlacedPearl: Identifiable, Sendable {
    let index: Int
    let pearl: Pearl
    let projectIndex: Int
    let position: SIMD3<Float>
    let radius: Float
    let timeFraction: Float
    let linkDegree: Int
    let hasCrossSphereLink: Bool
    let needsYou: Bool
    let shape: PearlShape
    let seed: UInt32

    var id: String { pearl.id }
    /// Priority 0 live pearls look dignified & important, without amber.
    var isHighPriority: Bool { pearl.isLive && pearl.priority == 0 }
}

struct PlacedLink: Sendable {
    let fromIndex: Int
    let toIndex: Int
    let kind: LinkKind
    let isLive: Bool
    let touchesNeedsYou: Bool
    let isCrossSphere: Bool
}

/// Structural tether connecting You to a top-level project, or a parent project to a child project.
struct ProjectTether: Sendable {
    let fromPos: SIMD3<Float>
    let toPos: SIMD3<Float>
    let parentProjectIndex: Int? // nil means anchored directly to You at (0, 0, 0)
    let childProjectIndex: Int
    let depth: Int
}

struct ProjectSphere: Identifiable, Sendable {
    let index: Int
    let name: String
    let parentIndex: Int?
    let childIndices: [Int]
    let depth: Int // 1 = top-level (linked directly to You), 2+ = hangs on parent project
    let center: SIMD3<Float>
    let radius: Float
    let coreRadius: Float
    let totalCount: Int
    let liveCount: Int
    let openCount: Int
    let inProgressCount: Int
    let closedCount: Int
    let needsYouCount: Int
    let newestDate: String

    var id: String { name }
}

struct PearlRelationGroup: Identifiable, Sendable {
    let id: String
    let title: String
    let items: [PlacedPearl]
}

enum PickTarget: Equatable, Sendable {
    case you
    case project(Int)
    case pearl(Int)
}

/// Complete deterministic 3D arrangement:
/// You sit prominently at the origin `(0, 0, 0)` where the eye starts.
/// Top-level projects orbit You and link directly back to You.
/// Child projects hang on the project they are part of, to any depth.
/// Every project is a sphere of its own pearls, with the project core in the middle.
struct SpaceLayout: Sendable {
    let youPosition: SIMD3<Float>
    let youRadius: Float
    let pearls: [PlacedPearl]
    let links: [PlacedLink]
    let projects: [ProjectSphere]
    let projectTethers: [ProjectTether]
    let indexById: [String: Int]
    let projectIndexByName: [String: Int]
    let projectMemberIndices: [[Int]]
    let outgoing: [[Int]]
    let incoming: [[Int]]
    let needsYouCount: Int
    let worldCenter: SIMD3<Float>
    let worldRadius: Float
    let dateRangeLabel: String

    // MARK: - Pure deterministic layout

    static func build(from data: SpaceData, needsYou extraNeedsYou: Set<String> = []) -> SpaceLayout {
        let count = data.pearls.count
        let youPos = SIMD3<Float>.zero
        // Commanding personal centre so the eye lands on You first in the far view.
        let youRad: Float = 8.8

        guard count > 0 else {
            return SpaceLayout(
                youPosition: youPos, youRadius: youRad,
                pearls: [], links: [], projects: [], projectTethers: [],
                indexById: [:], projectIndexByName: [:], projectMemberIndices: [],
                outgoing: [], incoming: [], needsYouCount: 0,
                worldCenter: .zero, worldRadius: 40, dateRangeLabel: ""
            )
        }

        // Combine explicit `needsYou` IDs from JSON and Swift input. Priority 0 never forces amber.
        var needsYouSet = extraNeedsYou
        if let jsonNeeds = data.needsYou {
            needsYouSet.formUnion(jsonNeeds)
        }

        // 1. Canonical sort by pearl id so input order never perturbs positions.
        let sortedPearls = data.pearls.sorted { $0.id < $1.id }
        var indexById: [String: Int] = Dictionary(minimumCapacity: count)
        var pearlNeedsYou = [Bool](repeating: false, count: count)
        var pearlShapes = [PearlShape](repeating: .open, count: count)
        var pearlSeeds = [UInt32](repeating: 0, count: count)
        var totalNeedsYou = 0

        for (i, p) in sortedPearls.enumerated() {
            indexById[p.id] = i
            let asking = needsYouSet.contains(p.id)
            pearlNeedsYou[i] = asking
            if asking {
                pearlShapes[i] = .needsYou
                totalNeedsYou += 1
            } else {
                switch p.status {
                case .inProgress: pearlShapes[i] = .inProgress
                case .open: pearlShapes[i] = .open
                case .closed: pearlShapes[i] = .closed
                }
            }
            pearlSeeds[i] = deterministicSeed(p.id)
        }

        // 2. Parse creation dates into a linear timeline [0, 1].
        let days = sortedPearls.map { parseDay($0.created) }
        let minDay = days.min() ?? 0
        let maxDay = max(minDay + 1, days.max() ?? (minDay + 1))
        let daySpan = Float(maxDay - minDay)
        let firstDate = sortedPearls.min(by: { $0.created < $1.created })?.created ?? ""
        let lastDate = sortedPearls.max(by: { $0.created < $1.created })?.created ?? ""
        let dateRange = firstDate.isEmpty ? "" : "\(shortDate(firstDate)) – \(shortDate(lastDate))"

        // 3. Group pearls by project and collect full project hierarchy.
        var grouped: [String: [Int]] = [:]
        for (i, p) in sortedPearls.enumerated() {
            grouped[p.project, default: []].append(i)
        }

        var parentNameByProject: [String: String?] = [:]
        for spec in (data.projects ?? []) {
            parentNameByProject[spec.name] = spec.partOf
        }
        for name in grouped.keys where parentNameByProject[name] == nil {
            // `= nil` would leave it out, and its pearls with it.
            parentNameByProject.updateValue(nil, forKey: name)
        }

        let projectNames = parentNameByProject.keys.sorted { a, b in
            let ca = grouped[a]?.count ?? 0
            let cb = grouped[b]?.count ?? 0
            return ca != cb ? ca > cb : a < b
        }
        let projCount = projectNames.count
        var projectIndexByName: [String: Int] = Dictionary(minimumCapacity: projCount)
        for (idx, name) in projectNames.enumerated() { projectIndexByName[name] = idx }

        var parentIdx = [Int?](repeating: nil, count: projCount)
        for (idx, name) in projectNames.enumerated() {
            if let pName = parentNameByProject[name] ?? nil, let pi = projectIndexByName[pName], pi != idx {
                parentIdx[idx] = pi
            }
        }
        for idx in 0 ..< projCount {
            var seen = Set<Int>([idx])
            var cur = parentIdx[idx]
            while let p = cur {
                if seen.contains(p) {
                    parentIdx[idx] = nil
                    break
                }
                seen.insert(p)
                cur = parentIdx[p]
            }
        }

        var childrenOf = [[Int]](repeating: [], count: projCount)
        var roots: [Int] = []
        for idx in 0 ..< projCount {
            if let p = parentIdx[idx] {
                childrenOf[p].append(idx)
            } else {
                roots.append(idx)
            }
        }

        var depths = [Int](repeating: 1, count: projCount)
        var subtreeWeight = [Int](repeating: 0, count: projCount)
        func computeTreeMeta(_ idx: Int, depth: Int) -> Int {
            depths[idx] = depth
            var w = (grouped[projectNames[idx]]?.count ?? 0) + 12
            for child in childrenOf[idx] {
                w += computeTreeMeta(child, depth: depth + 1)
            }
            subtreeWeight[idx] = w
            return w
        }
        for r in roots { _ = computeTreeMeta(r, depth: 1) }

        func sortNodes(_ list: inout [Int]) {
            list.sort { a, b in
                if subtreeWeight[a] != subtreeWeight[b] { return subtreeWeight[a] > subtreeWeight[b] }
                let ca = grouped[projectNames[a]]?.count ?? 0
                let cb = grouped[projectNames[b]]?.count ?? 0
                if ca != cb { return ca > cb }
                return projectNames[a] < projectNames[b]
            }
        }
        sortNodes(&roots)
        for i in 0 ..< projCount { sortNodes(&childrenOf[i]) }

        // 4. Compute sphere radius & core radius for each project.
        var sphereRadius = [Float](repeating: 6.5, count: projCount)
        var coreRadius = [Float](repeating: 2.1, count: projCount)
        for idx in 0 ..< projCount {
            let n = Float(max(1, grouped[projectNames[idx]]?.count ?? 0))
            sphereRadius[idx] = 4.6 + pow(n, 0.36) * 1.92
            coreRadius[idx] = 1.65 + pow(n, 0.22) * 0.48
        }

        // 5. Recursively place project spheres around You with a calm sanctuary halo around You.
        var sphereCenter = [SIMD3<Float>](repeating: .zero, count: projCount)
        var placedIndices: [Int] = []
        placedIndices.reserveCapacity(projCount)

        func hasCollision(center: SIMD3<Float>, radius: Float, ignoreParent: Int?) -> Bool {
            // Keep a generous breathing halo around You so the personal centre commands the composition.
            if simd_length(center - youPos) < radius + youRad + 22.0 { return true }
            for other in placedIndices {
                let isParent = (other == ignoreParent)
                let gap: Float = isParent ? 9.5 : ((radius > 18 || sphereRadius[other] > 18) ? 10.5 : 6.2)
                if simd_distance(center, sphereCenter[other]) < radius + sphereRadius[other] + gap {
                    return true
                }
            }
            return false
        }

        for (ri, idx) in roots.enumerated() {
            let r = sphereRadius[idx]
            let az: Float
            let elev: Float
            if roots.count == 1 {
                az = 0.0
                elev = 0.06
            } else if roots.count == 2 {
                az = (ri == 0) ? -0.24 : 2.74
                elev = (ri == 0) ? 0.06 : -0.04
            } else {
                // The biggest come first: the golden angle keeps them apart
                // however many there are.
                az = Float(ri) * 2.39996323 - 0.30
                elev = (ri % 2 == 0 ? 1.0 : -1.0) * 0.12
            }
            let dir = SIMD3<Float>(cos(az) * cos(elev), sin(elev), sin(az) * cos(elev))
            var dist = youRad + r + 26.0
            for _ in 0 ..< 40 {
                let cand = youPos + dir * dist
                if !hasCollision(center: cand, radius: r, ignoreParent: nil) {
                    sphereCenter[idx] = cand
                    break
                }
                dist += 4.0
            }
            placedIndices.append(idx)
        }

        let goldenAngle: Float = 2.39996323

        func placeChildren(of pIdx: Int) {
            let kids = childrenOf[pIdx]
            guard !kids.isEmpty else { return }

            let pCenter = sphereCenter[pIdx]
            let pRad = sphereRadius[pIdx]
            let grandParentPos = parentIdx[pIdx].map { sphereCenter[$0] } ?? youPos
            var outDir = pCenter - grandParentPos
            if simd_length_squared(outDir) < 1e-4 { outDir = SIMD3<Float>(1, 0, 0) }
            outDir = simd_normalize(outDir)

            let worldUp = abs(outDir.y) > 0.9 ? SIMD3<Float>(1, 0, 0) : SIMD3<Float>(0, 1, 0)
            let sideU = simd_normalize(simd_cross(worldUp, outDir))
            let sideV = simd_normalize(simd_cross(outDir, sideU))

            for (ci, childIdx) in kids.enumerated() {
                let cRad = sphereRadius[childIdx]
                let isMajorChild = cRad > 18.0

                let coneAngle: Float
                let spin: Float
                if ci == 0 && isMajorChild {
                    coneAngle = 0.42
                    spin = 0.65
                } else {
                    let frac = Float(ci + 1) / Float(kids.count + 1)
                    coneAngle = 0.48 + frac * 0.98
                    spin = Float(ci) * goldenAngle + Float(pIdx) * 1.1 + 1.35
                }

                let baseGap: Float = isMajorChild ? 15.5 : 10.5
                var chosen = pCenter + outDir * (pRad + cRad + baseGap)
                var found = false

                outerSearch: for ring in 0 ..< 28 {
                    let extraDist = Float(ring) * 3.8
                    let spinStep: Float = ring == 0 ? 0 : (Float(ring % 2 == 0 ? 1 : -1) * Float((ring + 1) / 2) * 0.24)
                    let a = spin + spinStep
                    let ca = min(1.48, coneAngle + Float(ring / 6) * 0.14)
                    let dir = simd_normalize(
                        outDir * cos(ca)
                        + (sideU * cos(a) + sideV * sin(a)) * sin(ca)
                    )
                    let dist = pRad + cRad + baseGap + extraDist
                    let cand = pCenter + dir * dist
                    if !hasCollision(center: cand, radius: cRad, ignoreParent: pIdx) {
                        chosen = cand
                        found = true
                        break outerSearch
                    }
                }
                if !found {
                    let dir = simd_normalize(outDir * cos(coneAngle) + (sideU * cos(spin) + sideV * sin(spin)) * sin(coneAngle))
                    chosen = pCenter + dir * (pRad + cRad + baseGap + 48.0)
                }

                sphereCenter[childIdx] = chosen
                placedIndices.append(childIdx)
            }

            for childIdx in kids {
                placeChildren(of: childIdx)
            }
        }

        for r in roots { placeChildren(of: r) }

        var tethers: [ProjectTether] = []
        tethers.reserveCapacity(projCount)
        for idx in 0 ..< projCount {
            let fromPos = parentIdx[idx].map { sphereCenter[$0] } ?? youPos
            tethers.append(ProjectTether(
                fromPos: fromPos,
                toPos: sphereCenter[idx],
                parentProjectIndex: parentIdx[idx],
                childProjectIndex: idx,
                depth: depths[idx]
            ))
        }

        // 6. Resolve pearl-to-pearl links & degrees.
        var pearlProjectIndex = [Int](repeating: 0, count: count)
        for (i, p) in sortedPearls.enumerated() {
            pearlProjectIndex[i] = projectIndexByName[p.project] ?? 0
        }

        var resolvedLinks: [PlacedLink] = []
        resolvedLinks.reserveCapacity(data.links.count)
        var outgoing = [[Int]](repeating: [], count: count)
        var incoming = [[Int]](repeating: [], count: count)
        var degree = [Int](repeating: 0, count: count)
        var crossFlag = [Bool](repeating: false, count: count)

        for l in data.links {
            guard let fi = indexById[l.from], let ti = indexById[l.to], fi != ti else { continue }
            let pf = sortedPearls[fi]
            let pt = sortedPearls[ti]
            let isCross = pearlProjectIndex[fi] != pearlProjectIndex[ti]
            let idx = resolvedLinks.count
            resolvedLinks.append(PlacedLink(
                fromIndex: fi,
                toIndex: ti,
                kind: l.kind,
                isLive: pf.isLive || pt.isLive,
                touchesNeedsYou: pearlNeedsYou[fi] || pearlNeedsYou[ti],
                isCrossSphere: isCross
            ))
            outgoing[fi].append(idx)
            incoming[ti].append(idx)
            degree[fi] += 1
            degree[ti] += 1
            if isCross {
                crossFlag[fi] = true
                crossFlag[ti] = true
            }
        }

        // 7. Place every pearl inside its project's 3D sphere on concentric liveness shells.
        var positions = [SIMD3<Float>](repeating: .zero, count: count)
        var targetShellRadius = [Float](repeating: 1.0, count: count)
        var pearlTime = [Float](repeating: 0, count: count)
        var projects: [ProjectSphere] = []
        projects.reserveCapacity(projCount)
        var projectMemberIndices: [[Int]] = []
        projectMemberIndices.reserveCapacity(projCount)

        for pIdx in 0 ..< projCount {
            let name = projectNames[pIdx]
            let center = sphereCenter[pIdx]
            let R = sphereRadius[pIdx]
            let cR = coreRadius[pIdx]
            let members = (grouped[name] ?? []).sorted { a, b in
                if days[a] != days[b] { return days[a] < days[b] }
                return sortedPearls[a].id < sortedPearls[b].id
            }
            projectMemberIndices.append(members)

            var closedGroup: [Int] = []
            var openGroup: [Int] = []
            var inProgGroup: [Int] = []
            var needsGroup: [Int] = []
            var newest = ""
            for i in members {
                let p = sortedPearls[i]
                let d = p.updated.isEmpty ? p.created : p.updated
                if d > newest { newest = d }
                switch pearlShapes[i] {
                case .closed: closedGroup.append(i)
                case .open: openGroup.append(i)
                case .inProgress: inProgGroup.append(i)
                case .needsYou: needsGroup.append(i)
                }
            }

            let isSmallSphere = members.count <= 16
            let minInner = cR * 1.72 + 2.0

            func placeShell(_ list: [Int], rMin: Float, rMax: Float, phaseOffset: Float) {
                let m = list.count
                guard m > 0 else { return }
                let lo = max(minInner, rMin)
                let hi = max(lo + 0.8, rMax)
                for (rank, i) in list.enumerated() {
                    let p = sortedPearls[i]
                    let t = (Float(days[i] - minDay) / daySpan).clamped(to: 0 ... 1)
                    pearlTime[i] = t

                    let frac = (Float(rank) + 0.5) / Float(m)
                    let yUnit = 1.0 - 2.0 * frac
                    let ringR = sqrt(max(0, 1.0 - yUnit * yUnit))
                    let theta = Float(rank) * goldenAngle + phaseOffset + Float(pIdx) * 0.91
                    let jitter = deterministicOffset(p.id)
                    let dir = simd_normalize(SIMD3<Float>(
                        cos(theta) * ringR + jitter.x * 0.08,
                        yUnit + jitter.y * 0.08,
                        sin(theta) * ringR + jitter.z * 0.08
                    ))

                    let prioLift = Float(max(0, 2 - p.priority)) * 0.08
                    let shellFrac = (t * 0.72 + frac * 0.28 + prioLift).clamped(to: 0 ... 1)
                    let shellR = lo + (hi - lo) * shellFrac
                    targetShellRadius[i] = shellR
                    positions[i] = center + dir * shellR
                }
            }

            if isSmallSphere {
                placeShell(closedGroup, rMin: R * 0.60, rMax: R * 0.74, phaseOffset: 0.2)
                placeShell(openGroup, rMin: R * 0.76, rMax: R * 0.92, phaseOffset: 1.4)
                placeShell(inProgGroup, rMin: R * 0.88, rMax: R * 1.02, phaseOffset: 2.7)
                placeShell(needsGroup, rMin: R * 1.05, rMax: R * 1.13, phaseOffset: 4.0)
            } else {
                placeShell(closedGroup, rMin: max(minInner, R * 0.28), rMax: R * 0.56, phaseOffset: 0.2)
                placeShell(openGroup, rMin: R * 0.65, rMax: R * 0.85, phaseOffset: 1.4)
                placeShell(inProgGroup, rMin: R * 0.90, rMax: R * 1.02, phaseOffset: 2.7)
                placeShell(needsGroup, rMin: R * 1.06, rMax: R * 1.14, phaseOffset: 4.0)
            }

            let actualInProg = members.filter { sortedPearls[$0].status == .inProgress }.count
            let actualOpen = members.filter { sortedPearls[$0].status == .open }.count
            let actualClosed = members.filter { sortedPearls[$0].status == .closed }.count

            projects.append(ProjectSphere(
                index: pIdx,
                name: name,
                parentIndex: parentIdx[pIdx],
                childIndices: childrenOf[pIdx],
                depth: depths[pIdx],
                center: center,
                radius: R,
                coreRadius: cR,
                totalCount: members.count,
                liveCount: actualOpen + actualInProg,
                openCount: actualOpen,
                inProgressCount: actualInProg,
                closedCount: actualClosed,
                needsYouCount: needsGroup.count,
                newestDate: newest
            ))
        }

        // 8. 3 fast deterministic tangential passes along links, re-projected onto each pearl's spherical shell.
        if !resolvedLinks.isEmpty {
            var accum = [SIMD3<Float>](repeating: .zero, count: count)
            var weights = [Float](repeating: 0, count: count)

            for _ in 0 ..< 3 {
                for i in 0 ..< count {
                    accum[i] = .zero
                    weights[i] = 0
                }
                for l in resolvedLinks {
                    let a = positions[l.fromIndex]
                    let b = positions[l.toIndex]
                    if l.isCrossSphere {
                        let projA = projects[pearlProjectIndex[l.fromIndex]]
                        let projB = projects[pearlProjectIndex[l.toIndex]]
                        let dirAB = simd_normalize(projB.center - projA.center + SIMD3<Float>(1e-4, 0, 0))
                        let goalA = projA.center + dirAB * targetShellRadius[l.fromIndex]
                        let goalB = projB.center - dirAB * targetShellRadius[l.toIndex]
                        accum[l.fromIndex] += (goalA - a) * 0.24
                        weights[l.fromIndex] += 0.6
                        accum[l.toIndex] += (goalB - b) * 0.24
                        weights[l.toIndex] += 0.6
                    } else {
                        let delta = b - a
                        let dist = simd_length(delta)
                        guard dist > 3.2 else { continue }
                        let strength: Float
                        switch l.kind {
                        case .blocks: strength = 0.34
                        case .partOf: strength = 0.26
                        case .follows: strength = 0.22
                        case .duplicate: strength = 0.30
                        case .related, .other: strength = 0.14
                        }
                        let pull = delta * ((dist - 3.2) / dist) * strength
                        accum[l.fromIndex] += pull
                        weights[l.fromIndex] += 1.0
                        accum[l.toIndex] -= pull
                        weights[l.toIndex] += 1.0
                    }
                }
                for i in 0 ..< count where weights[i] > 0 {
                    let proj = projects[pearlProjectIndex[i]]
                    let next = positions[i] + accum[i] / weights[i]
                    let rel = next - proj.center
                    let len = simd_length(rel)
                    if len > 1e-3 {
                        positions[i] = proj.center + (rel / len) * targetShellRadius[i]
                    }
                }
            }
        }

        // 9. Compute pearl radii with deliberate hierarchy:
        //    - In-progress pearls (409) lead unmistakably as plump lustrous pearls.
        //    - Open pearls (2,225) stay quiet and smaller so they never drown out in-progress work.
        //    - Finished pearls (4,980) are calm, small river stones inside the core.
        //    - Priority 0 live pearls gain dignified scale (without turning amber).
        var placed: [PlacedPearl] = []
        placed.reserveCapacity(count)
        var maxExtent: Float = 40
        var boundsMin = SIMD3<Float>(repeating: .greatestFiniteMagnitude)
        var boundsMax = SIMD3<Float>(repeating: -.greatestFiniteMagnitude)

        for pr in projects {
            maxExtent = max(maxExtent, simd_length(pr.center) + pr.radius)
            boundsMin = simd_min(boundsMin, pr.center - SIMD3<Float>(repeating: pr.radius))
            boundsMax = simd_max(boundsMax, pr.center + SIMD3<Float>(repeating: pr.radius))
        }

        for i in 0 ..< count {
            let p = sortedPearls[i]
            let shape = pearlShapes[i]
            let seed = pearlSeeds[i]
            // Subtle ±9% per-pearl organic size variation so pearls feel natural, never factory-stamped.
            let sizeJitter: Float = 0.91 + Float(seed & 0xFF) / 255.0 * 0.18
            let degBoost = min(0.32, Float(degree[i]) * 0.024)
            let p0Lift: Float = (p.isLive && p.priority == 0) ? 0.24 : 0.0

            let baseRadius: Float
            switch shape {
            case .needsYou:
                baseRadius = (1.56 + degBoost) * sizeJitter
            case .inProgress:
                baseRadius = (1.20 + p0Lift + Float(max(0, 2 - p.priority)) * 0.08 + degBoost) * sizeJitter
            case .open:
                // Quietly smaller than in-progress so 2,225 open pearls never out-shout 409 active ones.
                baseRadius = (0.62 + p0Lift * 0.85 + Float(max(0, 2 - p.priority)) * 0.05 + degBoost * 0.55) * sizeJitter
            case .closed:
                baseRadius = (0.46 + min(0.10, degBoost * 0.25)) * sizeJitter
            }
            let pos = positions[i]
            maxExtent = max(maxExtent, simd_length(pos) + baseRadius)
            placed.append(PlacedPearl(
                index: i,
                pearl: p,
                projectIndex: pearlProjectIndex[i],
                position: pos,
                radius: baseRadius,
                timeFraction: pearlTime[i],
                linkDegree: degree[i],
                hasCrossSphereLink: crossFlag[i],
                needsYou: pearlNeedsYou[i],
                shape: shape,
                seed: seed
            ))
        }

        let center = (boundsMin + boundsMax) * 0.5
        return SpaceLayout(
            youPosition: youPos,
            youRadius: youRad,
            pearls: placed,
            links: resolvedLinks,
            projects: projects,
            projectTethers: tethers,
            indexById: indexById,
            projectIndexByName: projectIndexByName,
            projectMemberIndices: projectMemberIndices,
            outgoing: outgoing,
            incoming: incoming,
            needsYouCount: totalNeedsYou,
            worldCenter: center,
            worldRadius: maxExtent,
            dateRangeLabel: dateRange
        )
    }

    // MARK: - Relationships, project highlights & search

    func outgoingRelations(_ index: Int) -> [(link: PlacedLink, pearl: PlacedPearl)] {
        guard outgoing.indices.contains(index) else { return [] }
        return outgoing[index].map { li in
            let l = links[li]
            return (l, pearls[l.toIndex])
        }
    }

    func incomingRelations(_ index: Int) -> [(link: PlacedLink, pearl: PlacedPearl)] {
        guard incoming.indices.contains(index) else { return [] }
        return incoming[index].map { li in
            let l = links[li]
            return (l, pearls[l.fromIndex])
        }
    }

    /// Most recently updated/created pearls inside a project, for the Project Detail Card.
    func newestPearls(in projectIndex: Int, limit: Int = 4) -> [PlacedPearl] {
        guard projectMemberIndices.indices.contains(projectIndex) else { return [] }
        let members = projectMemberIndices[projectIndex].map { pearls[$0] }
        let sorted = members.sorted { a, b in
            let da = a.pearl.updated.isEmpty ? a.pearl.created : a.pearl.updated
            let db = b.pearl.updated.isEmpty ? b.pearl.created : b.pearl.updated
            if da != db { return da > db }
            if a.pearl.isLive != b.pearl.isLive { return a.pearl.isLive }
            if a.pearl.status == .inProgress, b.pearl.status != .inProgress { return true }
            if b.pearl.status == .inProgress, a.pearl.status != .inProgress { return false }
            return a.pearl.id > b.pearl.id
        }
        return Array(sorted.prefix(limit))
    }

    func relationGroups(for index: Int) -> [PearlRelationGroup] {
        var buckets: [(order: Int, title: String, items: [PlacedPearl])] = []

        func appendBucket(order: Int, title: String, pearl: PlacedPearl) {
            if let bi = buckets.firstIndex(where: { $0.title == title }) {
                if !buckets[bi].items.contains(where: { $0.index == pearl.index }) {
                    buckets[bi].items.append(pearl)
                }
            } else {
                buckets.append((order: order, title: title, items: [pearl]))
            }
        }

        for rel in outgoingRelations(index) {
            let k = rel.link.kind
            appendBucket(order: k.cardOrder * 2, title: k.outgoingLabel, pearl: rel.pearl)
        }
        for rel in incomingRelations(index) {
            let k = rel.link.kind
            let title = (k == .related) ? k.outgoingLabel : k.incomingLabel
            appendBucket(order: k.cardOrder * 2 + 1, title: title, pearl: rel.pearl)
        }

        buckets.sort { $0.order < $1.order }
        return buckets.map { b in
            let sortedItems = b.items.sorted { a, b in
                if a.pearl.isLive != b.pearl.isLive { return a.pearl.isLive }
                return a.pearl.title < b.pearl.title
            }
            return PearlRelationGroup(id: b.title, title: b.title, items: sortedItems)
        }
    }

    func searchProjects(_ query: String, limit: Int = 5) -> [ProjectSphere] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return [] }
        let hits = projects.filter { $0.name.lowercased().contains(q) }
        return Array(hits.sorted { a, b in
            let ap = a.name.lowercased().hasPrefix(q)
            let bp = b.name.lowercased().hasPrefix(q)
            if ap != bp { return ap }
            return a.totalCount > b.totalCount
        }.prefix(limit))
    }

    func search(_ query: String, limit: Int = 24) -> [PlacedPearl] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return [] }
        let tokens = q.split(whereSeparator: \.isWhitespace).map(String.init)
        var scored: [(Int, Int)] = []
        scored.reserveCapacity(128)
        for p in pearls {
            let title = p.pearl.title.lowercased()
            let project = p.pearl.project.lowercased()
            let id = p.pearl.id.lowercased()
            var score = 0
            var matched = true
            for tok in tokens {
                if title.hasPrefix(tok) {
                    score += 36
                } else if title.contains(tok) {
                    score += 22
                } else if project.hasPrefix(tok) {
                    score += 14
                } else if project.contains(tok) {
                    score += 8
                } else if id.contains(tok) {
                    score += 18
                } else {
                    matched = false
                    break
                }
            }
            guard matched else { continue }
            if p.needsYou { score += 18 }
            else if p.pearl.status == .inProgress { score += 12 }
            else if p.pearl.status == .open { score += 8 }
            score += min(10, p.linkDegree)
            scored.append((score, p.index))
        }
        scored.sort { a, b in a.0 != b.0 ? a.0 > b.0 : a.1 < b.1 }
        return scored.prefix(limit).map { pearls[$0.1] }
    }

    // MARK: - Named viewpoints (also used by `--shot` and entrance flight)

    /// Intimate starting pose right beside You, pulling back smoothly to `homePose()` on open.
    func entrancePose(aspect: Float = 1.6) -> CameraPose {
        let home = homePose(aspect: aspect)
        let dir = simd_normalize(home.position - youPosition)
        let eye = youPosition + dir * (youRadius * 4.6) + SIMD3<Float>(0, 4.0, 0)
        return CameraPose.looking(from: eye, at: youPosition)
    }

    /// Far enough back that You and every project fit in a window of this shape,
    /// with room for the names and the controls at the edges.
    func homePose(aspect: Float = 1.6) -> CameraPose {
        let back = simd_normalize(SIMD3<Float>(0.12, 0.34, 0.96))
        let looking = CameraPose.looking(from: back, at: .zero)
        let spheres = [(youPosition, youRadius * 2)] + projects.map { ($0.center, $0.radius) }

        /// How far back one direction needs the camera, and where its middle is.
        func fit(_ axis: SIMD3<Float>, _ slope: Float) -> (distance: Float, middle: Float) {
            let high = spheres.map { simd_dot($0.0, axis) + $0.1 * (1 + slope) + simd_dot($0.0, back) * slope }.max() ?? 0
            let low = spheres.map { simd_dot($0.0, axis) - $0.1 * (1 + slope) - simd_dot($0.0, back) * slope }.min() ?? 0
            return ((high - low) / (2 * slope), (high + low) / 2)
        }
        let slope = tan(Float(0.88) / 2)
        let across = fit(looking.right, slope * max(0.3, aspect) * 0.88)
        let upward = fit(looking.up, slope * 0.78)
        // Outside every sphere, or the nearest one hides the rest.
        let nearest = spheres.map { simd_dot($0.0, back) + $0.1 + 40 }.max() ?? 0
        let distance = min(1100, max(148, across.distance, upward.distance, nearest))
        let eye = looking.right * across.middle + looking.up * upward.middle + back * distance
        return CameraPose(position: eye, yaw: looking.yaw, pitch: looking.pitch)
    }

    func projectPose(index: Int, offsetRight: Bool = false) -> CameraPose {
        guard projects.indices.contains(index) else { return homePose() }
        let proj = projects[index]
        let parentPos = proj.parentIndex.map { projects[$0].center } ?? youPosition
        var toParent = parentPos - proj.center
        if simd_length_squared(toParent) < 1e-4 { toParent = SIMD3<Float>(-1, 0, 0) }
        toParent = simd_normalize(toParent)
        let side = simd_normalize(simd_cross(SIMD3<Float>(0, 1, 0), toParent))
        let viewDir = simd_normalize(side * 0.88 - toParent * 0.22 + SIMD3<Float>(0, 0.30, 0))
        let dist = max(30, proj.radius * 2.95)
        let camRight = simd_normalize(simd_cross(-viewDir, SIMD3<Float>(0, 1, 0)))
        let shift = offsetRight ? (camRight * (dist * 0.14)) : .zero
        let eye = proj.center + viewDir * dist + shift
        return CameraPose.looking(from: eye, at: proj.center + shift)
    }

    func pearlPose(index: Int, offsetRight: Bool = false) -> CameraPose {
        guard pearls.indices.contains(index) else { return homePose() }
        let p = pearls[index]
        let proj = projects[p.projectIndex]
        var outward = p.position - proj.center
        if simd_length_squared(outward) < 1e-4 { outward = SIMD3<Float>(0.3, 0.3, 1.0) }
        outward = simd_normalize(outward)
        let upHint = abs(outward.y) > 0.9 ? SIMD3<Float>(0, 0, 1) : SIMD3<Float>(0, 1, 0)
        let baseRight = simd_normalize(simd_cross(upHint, outward))
        let baseUp = simd_normalize(simd_cross(outward, baseRight))
        let dist: Float = max(9.6, p.radius * 7.2)

        let candidateAngles: [(Float, Float)] = [(0, 0.18), (0.32, 0.22), (-0.32, 0.22), (0.58, 0.28), (-0.58, 0.28), (0, 0.50)]
        var bestEye = p.position + outward * dist + baseUp * (dist * 0.18)
        var bestScore: Float = -.greatestFiniteMagnitude

        for (ax, ay) in candidateAngles {
            let dir = simd_normalize(outward + baseRight * ax + baseUp * ay)
            let candEye = p.position + dir * dist
            let ray = p.position - candEye
            let rayLen = simd_length(ray)
            let rayDir = ray / max(0.001, rayLen)
            var minClearance: Float = 999
            for other in pearls where other.index != index {
                let oc = other.position - candEye
                let projT = simd_dot(oc, rayDir)
                guard projT > 0.3, projT < rayLen - p.radius * 0.5 else { continue }
                let perpDist = simd_length(oc - rayDir * projT) - other.radius
                minClearance = min(minClearance, perpDist)
            }
            let score = min(minClearance, 4.0) * 10.0 - abs(ax) * 1.2 - abs(ay - 0.18)
            if score > bestScore {
                bestScore = score
                bestEye = candEye
            }
        }

        let finalDir = simd_normalize(bestEye - p.position)
        let finalRight = simd_normalize(simd_cross(upHint, finalDir))
        let eye = bestEye + (offsetRight ? finalRight * 2.4 : .zero)
        let target = p.position + (offsetRight ? finalRight * 2.1 : .zero)
        return CameraPose.looking(from: eye, at: target)
    }

    /// Pick an outer-shell live pearl with varied link kinds for `near` / `selected`.
    func showcasePearlIndex() -> Int {
        var bestIdx: Int?
        var bestScore = -1
        for p in pearls where p.pearl.isLive && p.linkDegree >= 3 {
            var kindSet = Set<LinkKind>()
            for li in outgoing[p.index] { kindSet.insert(links[li].kind) }
            for li in incoming[p.index] { kindSet.insert(links[li].kind) }
            let proj = projects[p.projectIndex]
            let radialRatio = simd_distance(p.position, proj.center) / max(1, proj.radius)

            var score = kindSet.count * 26 + min(12, p.linkDegree) * 2
            if p.hasCrossSphereLink { score += 28 }
            if kindSet.contains(.blocks) { score += 22 }
            if p.needsYou { score += 60 }
            if p.pearl.status == .inProgress { score += 48 }
            if p.isHighPriority { score += 16 }
            if radialRatio >= 0.88 { score += 30 }
            if score > bestScore {
                bestScore = score
                bestIdx = p.index
            }
        }
        return bestIdx ?? pearls.first(where: { $0.pearl.isLive })?.index ?? 0
    }

    /// Pick Lantern (child of Meadow with 3 hanging moons: Fjord, Comet, Grove) for `project`.
    func showcaseProjectIndex() -> Int {
        if let lantern = projects.first(where: { $0.parentIndex != nil && !$0.childIndices.isEmpty && $0.totalCount > 100 }) {
            return lantern.index
        }
        if projects.count > 1 { return 1 }
        return 0
    }

    // MARK: - Helpers

    private static func parseDay(_ iso: String) -> Int {
        let bytes = Array(iso.utf8)
        guard bytes.count >= 10 else { return 0 }
        let y = int4(bytes, 0)
        let m = int2(bytes, 5)
        let d = int2(bytes, 8)
        return y * 365 + m * 31 + d
    }

    private static func int2(_ b: [UInt8], _ o: Int) -> Int {
        Int(b[o] &- 48) * 10 + Int(b[o + 1] &- 48)
    }

    private static func int4(_ b: [UInt8], _ o: Int) -> Int {
        int2(b, o) * 100 + int2(b, o + 2)
    }

    private static func shortDate(_ iso: String) -> String {
        let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        let bytes = Array(iso.utf8)
        guard bytes.count >= 10 else { return iso }
        let m = int2(bytes, 5)
        let y = int4(bytes, 0)
        guard m >= 1, m <= 12 else { return iso }
        return "\(months[m - 1]) \(y)"
    }

    private static func deterministicSeed(_ key: String) -> UInt32 {
        var h: UInt64 = 14_695_981_039_346_656_037
        for byte in key.utf8 {
            h ^= UInt64(byte)
            h = h &* 1_099_511_628_211
        }
        return UInt32(truncatingIfNeeded: h ^ (h >> 32))
    }

    private static func deterministicOffset(_ key: String) -> SIMD3<Float> {
        var h: UInt64 = 14_695_981_039_346_656_037
        for byte in key.utf8 {
            h ^= UInt64(byte)
            h = h &* 1_099_511_628_211
        }
        let fx = Float(h & 0xFFFF) / 32767.5 - 1.0
        let fy = Float((h >> 16) & 0xFFFF) / 32767.5 - 1.0
        let fz = Float((h >> 32) & 0xFFFF) / 32767.5 - 1.0
        return SIMD3<Float>(fx, fy, fz)
    }
}

// MARK: - Camera, projection & raycast picking

struct CameraPose: Equatable, Sendable {
    var position: SIMD3<Float>
    var yaw: Float
    var pitch: Float

    var forward: SIMD3<Float> {
        let cp = cos(pitch)
        return simd_normalize(SIMD3<Float>(sin(yaw) * cp, sin(pitch), -cos(yaw) * cp))
    }

    var right: SIMD3<Float> {
        let f = forward
        let r = simd_cross(f, SIMD3<Float>(0, 1, 0))
        return simd_length(r) > 1e-4 ? simd_normalize(r) : SIMD3<Float>(1, 0, 0)
    }

    var up: SIMD3<Float> {
        simd_normalize(simd_cross(right, forward))
    }

    static func looking(from eye: SIMD3<Float>, at target: SIMD3<Float>) -> CameraPose {
        let dir = simd_normalize(target - eye)
        let yaw = atan2(dir.x, -dir.z)
        let pitch = asin(dir.y.clamped(to: -0.98 ... 0.98))
        return CameraPose(position: eye, yaw: yaw, pitch: pitch)
    }

    func viewMatrix() -> simd_float4x4 {
        let f = forward
        let s = right
        let u = up
        let t = SIMD3<Float>(-simd_dot(s, position), -simd_dot(u, position), simd_dot(f, position))
        return simd_float4x4(columns: (
            SIMD4<Float>(s.x, u.x, -f.x, 0),
            SIMD4<Float>(s.y, u.y, -f.y, 0),
            SIMD4<Float>(s.z, u.z, -f.z, 0),
            SIMD4<Float>(t.x, t.y, t.z, 1)
        ))
    }

    static func perspectiveMatrix(fovY: Float, aspect: Float, near: Float, far: Float) -> simd_float4x4 {
        let ys = 1.0 / tan(fovY * 0.5)
        let xs = ys / max(0.1, aspect)
        let zs = far / (near - far)
        return simd_float4x4(columns: (
            SIMD4<Float>(xs, 0, 0, 0),
            SIMD4<Float>(0, ys, 0, 0),
            SIMD4<Float>(0, 0, zs, -1),
            SIMD4<Float>(0, 0, zs * near, 0)
        ))
    }

    func project(_ worldPoint: SIMD3<Float>, viewport: CGSize, fovY: Float = 0.88) -> (point: CGPoint, depth: Float)? {
        guard viewport.width > 1, viewport.height > 1 else { return nil }
        let aspect = Float(viewport.width / viewport.height)
        let vp = Self.perspectiveMatrix(fovY: fovY, aspect: aspect, near: 0.4, far: 1400) * viewMatrix()
        let clip = vp * SIMD4<Float>(worldPoint, 1)
        guard clip.w > 0.4 else { return nil }
        let ndc = SIMD3<Float>(clip.x, clip.y, clip.z) / clip.w
        guard ndc.z >= 0, ndc.z <= 1 else { return nil }
        let sx = (Double(ndc.x) * 0.5 + 0.5) * viewport.width
        let sy = (0.5 - Double(ndc.y) * 0.5) * viewport.height
        return (CGPoint(x: sx, y: sy), clip.w)
    }

    func pickTarget(at screenPoint: CGPoint, viewport: CGSize, layout: SpaceLayout, fovY: Float = 0.88) -> PickTarget? {
        guard viewport.width > 1, viewport.height > 1 else { return nil }
        let aspect = Float(viewport.width / viewport.height)
        let ndcX = Float((screenPoint.x / viewport.width) * 2.0 - 1.0)
        let ndcY = Float(1.0 - (screenPoint.y / viewport.height) * 2.0)
        let tanHalf = tan(fovY * 0.5)
        let rayDir = simd_normalize(forward + right * (ndcX * aspect * tanHalf) + up * (ndcY * tanHalf))

        var bestTarget: PickTarget?
        var bestT: Float = .greatestFiniteMagnitude

        func consider(_ pos: SIMD3<Float>, radius: Float, target: PickTarget) {
            let oc = pos - position
            let proj = simd_dot(oc, rayDir)
            guard proj > 0.5, proj < bestT else { return }
            let closest = position + rayDir * proj
            let distSq = simd_length_squared(pos - closest)
            let hitR = max(radius * 1.45, proj * 0.015)
            if distSq <= hitR * hitR {
                bestT = proj
                bestTarget = target
            }
        }

        consider(layout.youPosition, radius: layout.youRadius * 1.15, target: .you)
        for proj in layout.projects {
            consider(proj.center, radius: proj.coreRadius * 1.25, target: .project(proj.index))
        }
        for p in layout.pearls {
            consider(p.position, radius: p.radius, target: .pearl(p.index))
        }
        return bestTarget
    }
}

/// Smooth flight interpolation between two camera poses.
struct CameraFlight: Sendable {
    let from: CameraPose
    let to: CameraPose
    let startTime: CFTimeInterval
    let duration: CFTimeInterval
    let easeOutOnly: Bool

    init(from: CameraPose, to: CameraPose, startTime: CFTimeInterval, duration: CFTimeInterval, easeOutOnly: Bool = false) {
        self.from = from
        self.to = to
        self.startTime = startTime
        self.duration = duration
        self.easeOutOnly = easeOutOnly
    }

    func pose(at now: CFTimeInterval) -> (pose: CameraPose, done: Bool) {
        guard duration > 0.001 else { return (to, true) }
        let raw = Float(((now - startTime) / duration).clamped(to: 0 ... 1))
        let t: Float
        if easeOutOnly {
            // Smooth cubic ease-out for the entrance pullback so motion begins immediately and lands softly.
            let inv = 1.0 - raw
            t = 1.0 - inv * inv * inv
        } else {
            t = raw * raw * raw * (raw * (raw * 6 - 15) + 10)
        }
        let pos = simd_mix(from.position, to.position, SIMD3<Float>(repeating: t))
        var dy = to.yaw - from.yaw
        while dy > .pi { dy -= 2 * .pi }
        while dy < -.pi { dy += 2 * .pi }
        let yaw = from.yaw + dy * t
        let pitch = from.pitch + (to.pitch - from.pitch) * t
        return (CameraPose(position: pos, yaw: yaw, pitch: pitch), raw >= 1.0)
    }
}

extension Comparable {
    func clamped(to range: ClosedRange<Self>) -> Self {
        min(max(self, range.lowerBound), range.upperBound)
    }
}

extension SpaceData {
    /// Where each project's folder is.
    var roots: [String: String] {
        Dictionary((projects ?? []).compactMap { p in p.path.map { (p.name, $0) } }, uniquingKeysWith: { a, _ in a })
    }
}
