package ai.smoo.smoothflow.app.board

/**
 * A title starts with what the work is. The pearl id or issue key some start with
 * ("SMOODEV-12: Fix the login") is a detail, shown beside the name. The rule is
 * `split_reference` in smooth-flow-client; `spec/vectors/title.json` holds this copy to it.
 */
object WorkName {
    private const val KEY = """(?:th-[0-9a-fA-F]{6,}|[A-Z][A-Z0-9]*-\d+)"""
    private val inTitle = Regex("""^(?:(?:$KEY,\s*)*(?:$KEY:|th-[0-9a-fA-F]{6,}(?:-|(?=\s)))[\s·]*)+(?=[^\s·])""")
    private val inBranch = Regex("""^(?:(?:$KEY,)*$KEY[:-]·*)+(?=[^·])""")

    data class Parts(val key: String, val name: String)

    fun split(title: String): Parts {
        val rule = if (title.any(Char::isWhitespace)) inTitle else inBranch
        val end = rule.find(title)?.range?.last ?: return Parts("", title)
        return Parts(title.substring(0, end + 1), title.substring(end + 1))
    }

    fun of(title: String): String = split(title).name
}
