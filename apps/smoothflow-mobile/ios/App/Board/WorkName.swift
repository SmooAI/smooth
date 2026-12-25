import Foundation

/// A title starts with what the work is. The pearl id or issue key some start
/// with ("SMOODEV-12: Fix the login") is a detail, shown beside the name. The
/// rule is `split_reference` in smooth-flow-client; `spec/vectors/title.json`
/// holds this copy to it.
enum WorkName {
    private static let key = #"(?:th-[0-9a-fA-F]{6,}|[A-Z][A-Z0-9]*-\d+)"#
    private static let inTitle = #"^(?:(?:\#(key),\s*)*(?:\#(key):|th-[0-9a-fA-F]{6,}(?:-|(?=\s)))[\s·]*)+(?=[^\s·])"#
    private static let inBranch = #"^(?:(?:\#(key),)*\#(key)[:-]·*)+(?=[^·])"#

    static func split(_ title: String) -> (key: String, name: String) {
        let rule = title.contains(where: \.isWhitespace) ? inTitle : inBranch
        guard let r = title.range(of: rule, options: .regularExpression) else { return ("", title) }
        return (String(title[r]), String(title[r.upperBound...]))
    }

    static func of(_ title: String) -> String { split(title).name }
}
