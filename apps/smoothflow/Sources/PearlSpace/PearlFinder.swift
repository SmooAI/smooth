import Foundation

/// Finds pearls by their words, among thousands, as fast as someone types.
struct PearlFinder: Sendable {
    let roots: [String: String]
    private let known: [(pearl: Pearl, title: String, text: String)]

    init(_ data: SpaceData) {
        roots = data.roots
        // Unfinished ones first, then the last to change, so a search only has to filter.
        known = data.pearls
            .sorted { ($0.isLive ? 1 : 0, $0.updated, $0.id) > ($1.isLive ? 1 : 0, $1.updated, $1.id) }
            .map { p in
                let title = Self.folded(p.title)
                return (p, title, "\(title) \(Self.folded(p.id)) \(Self.folded(p.project))")
            }
    }

    static func words(_ query: String) -> [String] { folded(query).split(whereSeparator: \.isWhitespace).map(String.init) }

    /// Every word is somewhere in `text`, in any order.
    static func matches(_ words: [String], in text: String) -> Bool {
        let text = folded(text)
        return words.allSatisfy(text.contains)
    }

    /// The best ones: a word of the title that starts like the query beats one in the middle.
    func find(_ query: String, limit: Int = 40) -> [Pearl] {
        let words = Self.words(query)
        guard let first = words.first else { return [] }
        var starts: [Pearl] = [], rest: [Pearl] = []
        for k in known where words.allSatisfy(k.text.contains) {
            if k.title.hasPrefix(first) || k.title.contains(" " + first) || k.pearl.id == first {
                starts.append(k.pearl)
                if starts.count == limit { break }
            } else if rest.count < limit {
                rest.append(k.pearl)
            }
        }
        return Array((starts + rest).prefix(limit))
    }

    private static func folded(_ s: String) -> String { s.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil) }
}
