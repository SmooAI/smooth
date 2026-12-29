// Writes app/src/test/resources/space-vectors.json: where the Mac's own code
// (apps/smoothflow/Sources/PearlSpace) puts some made up pearls, for the Kotlin twin to be held against.
//
//   cd apps/smoothflow-mobile/android
//   swiftc -parse-as-library -o /tmp/space-vectors ../../smoothflow/Sources/PearlSpace/Space.swift scripts/SpaceVectors.swift
//   /tmp/space-vectors > app/src/test/resources/space-vectors.json
import CoreGraphics
import Foundation
import simd

@main
enum SpaceVectors {
    static func at(_ v: SIMD3<Float>) -> [Double] { [v.x, v.y, v.z].map { (Double($0) * 1e4).rounded() / 1e4 } }
    static func round(_ f: Float) -> Double { (Double(f) * 1e5).rounded() / 1e5 }
    static func pose(_ p: CameraPose) -> [Double] { at(p.position) + [round(p.yaw), round(p.pitch)] }

    static func main() throws {
        let specs = [ProjectSpec(name: "house", partOf: nil), ProjectSpec(name: "kitchen", partOf: "house"), ProjectSpec(name: "oven", partOf: "kitchen"), ProjectSpec(name: "garden", partOf: "house"),
                     ProjectSpec(name: "chicken", partOf: "egg"), ProjectSpec(name: "egg", partOf: "chicken"), ProjectSpec(name: "band", partOf: nil), ProjectSpec(name: "empty", partOf: nil)]
        let names = ["house", "kitchen", "kitchen", "oven", "garden", "chicken", "egg", "band", "band", "band", "band", "nobody listed this"]
        let states: [PearlStatus] = [.open, .closed, .inProgress, .closed, .open]
        let words = ["Bread", "songs", "Roses"]
        let pearls: [Pearl] = (0 ..< 160).map { (i: Int) -> Pearl in
            let id = "th-" + String((i * 7919) % 100_003, radix: 16)
            let created = String(format: "2026-%02d-%02d", 1 + i % 12, 1 + (i * 11) % 28), updated = String(format: "2026-12-%02d", 1 + (i * 13) % 28)
            return Pearl(id: id, project: names[(i * 5) % names.count], title: "Pearl \(i) about \(words[i % 3])", status: states[(i * 3 + i / 7) % 5], priority: i % 5, kind: "task",
                         parent: nil, created: created, updated: updated)
        }
        let kinds: [LinkKind] = [.blocks, .partOf, .related, .follows, .duplicate, .other("tested-by")]
        let links = (0 ..< 90).map { i in PearlLink(from: pearls[i * 17 % 160].id, to: pearls[(i * 29 + 3) % 160].id, kind: kinds[i % 6]) } + [PearlLink(from: pearls[0].id, to: "th-gone")]
        let asking = [pearls[4].id, pearls[20].id, pearls[33].id]
        let data = SpaceData(pearls: pearls, links: links, projects: specs, needsYou: asking)
        let s = SpaceLayout.build(from: data)
        let window = CGSize(width: 400, height: 800), home = s.homePose(aspect: 0.5)
        let input = try JSONSerialization.jsonObject(with: JSONEncoder().encode(data))
        var out: [String: Any] = ["input": input, "asking": asking, "worldRadius": round(s.worldRadius)]
        out["pearls"] = s.pearls.map { ["id": $0.pearl.id, "at": at($0.position), "radius": round($0.radius), "project": $0.projectIndex, "degree": $0.linkDegree, "shape": $0.shape.rawValue, "seed": $0.seed] as [String: Any] }
        out["projects"] = s.projects.map { ["name": $0.name, "parent": $0.parentIndex ?? -1, "children": $0.childIndices, "depth": $0.depth, "at": at($0.center), "radius": round($0.radius), "core": round($0.coreRadius),
                                          "counts": [$0.totalCount, $0.openCount, $0.inProgressCount, $0.closedCount, $0.needsYouCount]] as [String: Any] }
        out["links"] = s.links.map { [$0.fromIndex, $0.toIndex, Int($0.kind.gpuCode), $0.isLive ? 1 : 0, $0.touchesNeedsYou ? 1 : 0, $0.isCrossSphere ? 1 : 0] }
        out["homes"] = [0.45, 1, 2.2].map { (a: Double) in ["aspect": a, "pose": pose(s.homePose(aspect: Float(a)))] as [String: Any] }
        out["entrance"] = pose(s.entrancePose(aspect: 0.5))
        out["projectPoses"] = s.projects.map { [pose(s.projectPose(index: $0.index, offsetRight: false)), pose(s.projectPose(index: $0.index, offsetRight: true))] }
        out["pearlPoses"] = s.pearls.map { [pose(s.pearlPose(index: $0.index, offsetRight: false)), pose(s.pearlPose(index: $0.index, offsetRight: true))] }
        out["newest"] = s.projects.map { s.newestPearls(in: $0.index).map(\.index) }
        out["relations"] = s.pearls.map { s.relationGroups(for: $0.index).map { ["title": $0.title, "items": $0.items.map(\.index)] as [String: Any] } }
        out["searches"] = ["bread", "PEARL 1", "kit", "songs band", "th-1", "zebra", "  "].map { ["query": $0, "pearls": s.search($0).map(\.index), "projects": s.searchProjects($0).map(\.index)] as [String: Any] }
        out["spots"] = s.projects.map { p in home.project(p.center, viewport: window).map { [Double($0.point.x), Double($0.point.y), Double($0.depth)] } ?? [] }
        out["picks"] = stride(from: 5, to: 400, by: 9).flatMap { x in stride(from: 105, to: 700, by: 9).map { y -> [Int] in
                switch home.pickTarget(at: CGPoint(x: x, y: y), viewport: window, layout: s) {
                case .you: [x, y, 0, 0]
                case let .project(i): [x, y, 1, i]
                case let .pearl(i): [x, y, 2, i]
                case nil: [x, y, -1, 0]
                }
            } }
        FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: out, options: [.sortedKeys, .withoutEscapingSlashes]) + Data("\n".utf8))
    }
}
