package ai.smoo.smoothflow.app.flow

import java.util.UUID
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put

/*
 * SmoothFlow Diff (th-26f5b9) on the phone: the `flow.diff` payload and the pure rules
 * the viewer follows. The engine computes everything — hunks, word spans, syntax spans;
 * this file only decodes it and decides layout. The rules mirror smooth's
 * `crates/smooth-flow-client/src/diff.rs` (Client Spec §14) and are pinned by
 * `spec/vectors/diff.json` (ConformanceVectorTest). Twin of iOS `Flow/DiffModel.swift`.
 *
 * Offsets inside a line (`syntax`, `words`) are Unicode scalars — code points here,
 * never UTF-16 chars.
 */

enum class DiffBase(val wire: String) {
    TURN("turn"), UNCOMMITTED("uncommitted"), BRANCH("branch");

    companion object {
        fun parse(wire: String?): DiffBase? = entries.firstOrNull { it.wire == wire }
    }
}

enum class DiffLineKind(val wire: String) {
    ADD("add"), DEL("del"), CTX("ctx");

    companion object {
        fun parse(wire: String?): DiffLineKind? = entries.firstOrNull { it.wire == wire }
    }
}

data class DiffSide(val ref: String = "", val label: String = "")

data class DiffTurn(val seq: Int = 0, val live: Boolean = false, val startedAt: String? = null, val endedAt: String? = null)

data class DiffLine(
    val kind: DiffLineKind,
    val old: Int? = null,
    val new: Int? = null,
    val text: String = "",
    val noEol: Boolean = false,
    val truncated: Boolean = false,
    /** `[start, end, kind]` in Unicode scalars; `kind` indexes the diff's `legend`. */
    val syntax: List<List<Int>> = emptyList(),
    /** `[start, end]` in Unicode scalars. */
    val words: List<List<Int>> = emptyList(),
) {
    /** The number a comment on this line uses, and on which side: a deleted line only has an old number. */
    val anchor: Pair<String, Int>?
        get() = if (kind == DiffLineKind.DEL) old?.let { "old" to it } else new?.let { "new" to it }
}

data class DiffHunk(
    val id: String,
    val oldStart: Int = 1,
    val oldLines: Int = 0,
    val newStart: Int = 1,
    val newLines: Int = 0,
    val section: String = "",
    val lines: List<DiffLine> = emptyList(),
    val truncated: Boolean = false,
    val staged: Boolean = false,
) {
    /** `@@ -a,b +c,d @@ section` */
    val header: String get() = "@@ -$oldStart,$oldLines +$newStart,$newLines @@" + if (section.isEmpty()) "" else " $section"
}

data class DiffFile(
    val path: String,
    val oldPath: String? = null,
    /** added | deleted | modified | renamed | copied | mode_changed */
    val status: String = "modified",
    val binary: Boolean = false,
    val language: String? = null,
    val added: Int = 0,
    val deleted: Int = 0,
    /** lockfile | generated | vendored | minified | large */
    val noise: String? = null,
    val collapsedByDefault: Boolean = false,
    /** collapsed | budget — the hunks are not in this payload; fetch with `path`. */
    val hunksOmitted: String? = null,
    val truncated: Boolean = false,
    val hunks: List<DiffHunk> = emptyList(),
) {
    /** The one-letter badge the file list shows. */
    val badge: String
        get() = when (status) {
            "added" -> "A"
            "deleted" -> "D"
            "renamed" -> "R"
            "copied" -> "C"
            "mode_changed" -> "X"
            else -> "M"
        }

    val name: String get() = path.substringAfterLast('/')
}

data class DiffPayload(
    val base: DiffBase,
    val from: DiffSide = DiffSide(),
    val to: DiffSide = DiffSide(),
    val turn: DiffTurn? = null,
    val note: String? = null,
    val files: List<DiffFile> = emptyList(),
    val added: Int = files.sumOf { it.added },
    val deleted: Int = files.sumOf { it.deleted },
    val truncated: Boolean = false,
    val filesOmitted: Int = 0,
    val legend: List<String> = emptyList(),
) {
    /** A one-file page (`flow.diff{path}`) folded into this listing: the file with the same path is replaced; the counts stay the listing's. */
    fun merging(page: DiffPayload): DiffPayload {
        val byPath = page.files.associateBy { it.path }
        return copy(files = files.map { byPath[it.path] ?: it })
    }
}

/** `flow.diff.result`. */
data class DiffResult(
    val id: String,
    /** `revert` | `stage` | `unstage` | `review` */
    val action: String,
    val hunkId: String? = null,
    val file: String? = null,
    /** `review`: the steer message that was sent. */
    val message: String? = null,
)

/** One review comment, kept on the phone until "Send review". [first]..[last] are inclusive line numbers on [side]. */
data class DiffComment(
    val file: String,
    val hunkId: String? = null,
    val first: Int? = null,
    val last: Int? = null,
    /** `new` or `old`. */
    val side: String = "new",
    val text: String,
    val id: String = UUID.randomUUID().toString(),
) {
    val hasRange: Boolean get() = first != null && last != null

    /** `{file, hunk_id?, line_range?, side, text}` — the engine's `ReviewComment`. */
    fun toJson(): JsonObject = buildJsonObject {
        put("file", file)
        hunkId?.let { put("hunk_id", it) }
        if (first != null && last != null) put("line_range", buildJsonArray { add(JsonPrimitive(first)); add(JsonPrimitive(last)) })
        put("side", side)
        put("text", text)
    }

    /** Where it points, for the pending-review list: `src/a.rs:12-14`. */
    val location: String
        get() = when {
            first == null || last == null -> file
            first == last -> "$file:$first"
            else -> "$file:$first-$last"
        }
}

/** A one-line outcome the Diff screen shows: an action that worked, or the engine's `stale` / `blocked` / `failed` message, verbatim. */
data class DiffNotice(val text: String, val isError: Boolean, val code: String? = null)

/** Decoding the engine's `diff::model` — the wire's own snake_case keys; empty arrays and false flags may be absent. */
object DiffWire {
    private fun ints(el: Any?): List<Int>? = (el as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.intOrNull }

    private fun spans(o: JsonObject, key: String): List<List<Int>> = (o[key] as? JsonArray).orEmpty().mapNotNull { ints(it) }

    private fun int(o: JsonObject, key: String, default: Int = 0): Int = o.num(key)?.toInt() ?: default

    fun line(o: JsonObject): DiffLine = DiffLine(
        kind = DiffLineKind.parse(o.str("kind")) ?: DiffLineKind.CTX,
        old = o.num("old")?.toInt(),
        new = o.num("new")?.toInt(),
        text = o.str("text") ?: "",
        noEol = o.bool("no_eol"),
        truncated = o.bool("truncated"),
        syntax = spans(o, "syntax"),
        words = spans(o, "words"),
    )

    fun hunk(o: JsonObject): DiffHunk? {
        val id = o.str("id") ?: return null
        return DiffHunk(
            id = id,
            oldStart = int(o, "old_start"),
            oldLines = int(o, "old_lines"),
            newStart = int(o, "new_start"),
            newLines = int(o, "new_lines"),
            section = o.str("section") ?: "",
            lines = (o["lines"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonObject)?.let(::line) },
            truncated = o.bool("truncated"),
            staged = o.bool("staged"),
        )
    }

    fun file(o: JsonObject): DiffFile? {
        val path = o.str("path") ?: return null
        return DiffFile(
            path = path,
            oldPath = o.str("old_path"),
            status = o.str("status") ?: "modified",
            binary = o.bool("binary"),
            language = o.str("language"),
            added = int(o, "added"),
            deleted = int(o, "deleted"),
            noise = o.str("noise"),
            collapsedByDefault = o.bool("collapsed_by_default"),
            hunksOmitted = o.str("hunks_omitted"),
            truncated = o.bool("truncated"),
            hunks = (o["hunks"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonObject)?.let(::hunk) },
        )
    }

    fun payload(o: JsonObject): DiffPayload? {
        val base = DiffBase.parse(o.str("base")) ?: return null
        val files = (o["files"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonObject)?.let(::file) }
        val side = { k: String -> o.obj(k)?.let { DiffSide(it.str("ref") ?: "", it.str("label") ?: "") } ?: DiffSide() }
        return DiffPayload(
            base = base,
            from = side("from"),
            to = side("to"),
            turn = o.obj("turn")?.let { DiffTurn(int(it, "seq"), it.bool("live"), it.str("started_at"), it.str("ended_at")) },
            note = o.str("note"),
            files = files,
            added = int(o, "added"),
            deleted = int(o, "deleted"),
            truncated = o.bool("truncated"),
            filesOmitted = int(o, "files_omitted"),
            legend = (o["legend"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.content },
        )
    }
}

// ── rules (Client Spec §14) ──────────────────────────────────────────────────

object DiffRules {
    data class Row(val left: Int?, val right: Int?)

    /**
     * Side-by-side rows of one hunk: context fills both columns; in a change block the i-th
     * del sits beside the i-th add, the rest get blanks. The phone draws unified, but the rule
     * is the spec's and is pinned here too.
     */
    fun sideBySide(kinds: List<DiffLineKind>): List<Row> {
        val rows = mutableListOf<Row>()
        var i = 0
        while (i < kinds.size) {
            if (kinds[i] == DiffLineKind.CTX) {
                rows += Row(i, i)
                i++
                continue
            }
            val delStart = i
            while (i < kinds.size && kinds[i] == DiffLineKind.DEL) i++
            val addStart = i
            while (i < kinds.size && kinds[i] == DiffLineKind.ADD) i++
            val dels = addStart - delStart
            val adds = i - addStart
            for (k in 0 until maxOf(dels, adds)) rows += Row(if (k < dels) delStart + k else null, if (k < adds) addStart + k else null)
        }
        return rows
    }

    data class TreeRow(val kind: String, val name: String, val path: String, val depth: Int, val file: Int? = null)

    private class Dir(val name: String) {
        val dirs = mutableListOf<Dir>()
        val files = mutableListOf<Pair<String, Int>>()

        fun insert(parts: List<String>, idx: Int) {
            when (parts.size) {
                0 -> Unit
                1 -> files += parts[0] to idx
                else -> (dirs.firstOrNull { it.name == parts[0] } ?: Dir(parts[0]).also { dirs += it }).insert(parts.drop(1), idx)
            }
        }

        fun flatten(prefix: String, depth: Int, out: MutableList<TreeRow>) {
            for (d in dirs.sortedWith { a, b -> order(a.name, b.name) }) {
                var name = d.name
                var node = d
                while (node.files.isEmpty() && node.dirs.size == 1) {
                    node = node.dirs[0]
                    name += "/" + node.name
                }
                val path = if (prefix.isEmpty()) name else "$prefix/$name"
                out += TreeRow("dir", name, path, depth)
                node.flatten(path, depth + 1, out)
            }
            for ((n, idx) in files.sortedWith { a, b -> order(a.first, b.first) }) {
                out += TreeRow("file", n, if (prefix.isEmpty()) n else "$prefix/$n", depth, idx)
            }
        }

        companion object {
            /** Case-insensitive, ties by exact name — byte order, like Rust's String Ord (not a locale compare). */
            fun order(a: String, b: String): Int {
                val c = bytes(a.lowercase()).compareTo(bytes(b.lowercase()))
                return if (c != 0) c else bytes(a).compareTo(bytes(b))
            }

            private fun bytes(s: String) = Utf8Key(s.toByteArray(Charsets.UTF_8))
        }
    }

    private class Utf8Key(val b: ByteArray) : Comparable<Utf8Key> {
        override fun compareTo(other: Utf8Key): Int {
            for (i in 0 until minOf(b.size, other.b.size)) {
                val c = (b[i].toInt() and 0xFF) - (other.b[i].toInt() and 0xFF)
                if (c != 0) return c
            }
            return b.size - other.b.size
        }
    }

    /** The file tree: directories first, case-insensitive, single-child directory chains compressed. */
    fun tree(paths: List<String>): List<TreeRow> {
        val root = Dir("")
        paths.forEachIndexed { i, p -> root.insert(p.split('/').filter { it.isNotEmpty() }, i) }
        return mutableListOf<TreeRow>().also { root.flatten("", 0, it) }
    }

    /** File indexes in tree order — the order the file list shows and Next/Previous walk. */
    fun fileOrder(paths: List<String>): List<Int> = tree(paths).mapNotNull { it.file }

    data class Display(val collapsed: Boolean, val reason: String?, val fetch: Boolean)

    /** Whether a file starts collapsed, and why: viewed, then noise, then nothing inline (binary, mode-only, pure rename). */
    fun display(f: DiffFile, viewed: Boolean): Display {
        val reason = when {
            viewed -> "viewed"
            f.collapsedByDefault || f.noise != null -> "noise"
            f.binary -> "binary"
            f.hunks.isEmpty() && f.hunksOmitted == null -> "no_content"
            else -> null
        }
        return Display(reason != null, reason, f.hunksOmitted != null)
    }

    /** The key a viewed mark is stored under; it changes when the file's change does. */
    fun viewedKey(f: DiffFile): String =
        if (f.hunks.isEmpty()) "${f.path}|${f.status}|+${f.added}-${f.deleted}" else "${f.path}|" + f.hunks.joinToString(",") { it.id }

    fun nextHunk(hunkCounts: List<Int>, order: List<Int>, collapsed: List<Boolean>, at: Pair<Int, Int>?, forward: Boolean): Pair<Int, Int>? {
        val all = order.filter { !(collapsed.getOrNull(it) ?: false) }.flatMap { f -> (0 until (hunkCounts.getOrNull(f) ?: 0)).map { f to it } }
        val here = at?.let { all.indexOf(it) }?.takeIf { it >= 0 }
        return when {
            here == null -> if (forward) all.firstOrNull() else all.lastOrNull()
            forward -> all.getOrNull(here + 1)
            else -> all.getOrNull(here - 1)
        }
    }

    fun nextFile(order: List<Int>, at: Int?, forward: Boolean): Int? {
        val here = at?.let { order.indexOf(it) }?.takeIf { it >= 0 }
        return when {
            here == null -> if (forward) order.firstOrNull() else order.lastOrNull()
            forward -> order.getOrNull(here + 1)
            else -> order.getOrNull(here - 1)
        }
    }

    /** The base a session's Diff tab opens on: the last turn for an agent, the uncommitted work for a shell. */
    fun defaultBase(kind: String): DiffBase = if (kind == "shell") DiffBase.UNCOMMITTED else DiffBase.TURN

    /** The ref inside the engine's branch label (`merge base with origin/main`). */
    fun branchRef(fromLabel: String): String? = fromLabel.takeIf { it.startsWith("merge base with ") }?.removePrefix("merge base with ")?.trim()

    fun baseLabel(base: DiffBase, branchRef: String?): String = when (base) {
        DiffBase.TURN -> "Last turn"
        DiffBase.UNCOMMITTED -> "Uncommitted"
        DiffBase.BRANCH -> branchRef?.substringAfterLast('/')?.takeIf { it.isNotEmpty() && it != "HEAD" }?.let { "vs $it" } ?: "vs default branch"
    }

    /**
     * The Diff viewer's actions (spec §14 keys). A phone has no shortcut layer, so each one is a
     * visible control instead — this table is what the vectors pin.
     */
    val ACTIONS: List<Pair<String, String>> = listOf(
        "j" to "next_line", "k" to "previous_line", "n" to "next_hunk", "p" to "previous_hunk",
        "]" to "next_file", "[" to "previous_file", "v" to "toggle_viewed", "c" to "comment",
        "r" to "revert_hunk", "s" to "stage_hunk", "u" to "toggle_split",
    )

    /** Why a collapsed or content-less file shows no lines. */
    fun noticeText(f: DiffFile, d: Display): String = when (d.reason) {
        "viewed" -> "Viewed"
        "noise" -> {
            val what = when (f.noise) {
                "lockfile" -> "Lockfile"
                "vendored" -> "Vendored code"
                "minified" -> "Minified file"
                "large" -> "Large change"
                else -> "Generated file"
            }
            "$what · +${f.added} −${f.deleted} · collapsed"
        }
        "binary" -> "Binary file"
        "no_content" -> when (f.status) {
            "renamed" -> "Renamed from ${f.oldPath ?: "?"} with no content change"
            "mode_changed" -> "File mode changed"
            else -> "No content change"
        }
        else -> if (f.hunksOmitted == "budget") "Large diff · +${f.added} −${f.deleted} · not loaded yet" else ""
    }

    /** Whether [c] sits under line [line] of hunk [hunk]: the last line of its range, on its side. */
    fun anchors(c: DiffComment, f: DiffFile, hunk: Int, line: Int): Boolean {
        if (c.file != f.path || c.last == null) return false
        val h = f.hunks.getOrNull(hunk) ?: return false
        if (c.hunkId != null && h.id != c.hunkId) return false
        val l = h.lines.getOrNull(line) ?: return false
        val n = if (c.side == "old") l.old.takeIf { l.kind != DiffLineKind.ADD } else l.new.takeIf { l.kind != DiffLineKind.DEL }
        return n == c.last
    }
}

/** One line's text as runs: the engine's syntax and word spans (Unicode scalars) folded into contiguous segments. */
object DiffStyle {
    data class Run(val text: String, val token: String?, val word: Boolean)

    fun runs(l: DiffLine, legend: List<String>): List<Run> {
        val points = l.text.codePoints().toArray()
        if (points.isEmpty()) return emptyList()
        val n = points.size
        val token = arrayOfNulls<String>(n)
        val word = BooleanArray(n)
        for (span in l.syntax) {
            if (span.size != 3) continue
            val name = legend.getOrNull(span[2]) ?: continue
            for (i in span[0].coerceIn(0, n) until span[1].coerceIn(0, n)) token[i] = name
        }
        if (l.kind != DiffLineKind.CTX) {
            for (span in l.words) {
                if (span.size != 2) continue
                for (i in span[0].coerceIn(0, n) until span[1].coerceIn(0, n)) word[i] = true
            }
        }
        val out = mutableListOf<Run>()
        var start = 0
        for (i in 1..n) {
            if (i == n || token[i] != token[start] || word[i] != word[start]) {
                out += Run(String(points, start, i - start), token[start], word[start])
                start = i
            }
        }
        return out
    }
}
