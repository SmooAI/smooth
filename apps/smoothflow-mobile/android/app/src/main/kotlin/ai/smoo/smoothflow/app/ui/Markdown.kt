package ai.smoo.smoothflow.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp

/** What agents write: headings, lists, tables, quotes, fenced code, and bold, italics, code and links in a line. */
internal object Markdown {
    sealed interface Block {
        data class Heading(val level: Int, val text: String) : Block
        data class Paragraph(val text: String) : Block
        data class Bullet(val text: String, /** How many lists it is inside of. */ val depth: Int = 0) : Block
        data class Numbered(val number: String, val text: String, val depth: Int = 0) : Block
        data class Code(val code: String) : Block
        data class Quote(val text: String) : Block

        /** The first row is its heading. Every row has as many cells. */
        data class Table(val rows: List<List<String>>) : Block
        data object Rule : Block
    }

    data class Run(val text: String, val bold: Boolean = false, val italic: Boolean = false, val code: Boolean = false, val link: String? = null)

    private val heading = Regex("^(#{1,6}) +(.*)$")
    private val numbered = Regex("^(\\d+)[.)] (.*)$")
    private val rule = Regex("^([-*_])( *\\1){2,}$")
    private val underHeading = Regex("^\\|?( *:?-+:? *\\|)* *:?-+:? *\\|?$")
    private val bar = Regex("(?<!\\\\)\\|")

    private fun cells(row: String) = row.trim().removePrefix("|").let { if (it.endsWith("|") && !it.endsWith("\\|")) it.dropLast(1) else it }
        .split(bar).map { it.trim().replace("\\|", "|") }

    fun parse(source: String): List<Block> {
        val blocks = mutableListOf<Block>()
        val paragraph = mutableListOf<String>()
        var code: MutableList<String>? = null
        // Where each list begins that the line is inside of.
        val lists = ArrayDeque<Int>()
        // The line goes on with the item above it.
        var inItem = false
        fun flush() {
            paragraph.joinToString("\n").trim().takeIf { it.isNotEmpty() }?.let { blocks += Block.Paragraph(it) }
            paragraph.clear()
            inItem = false
        }
        fun depth(line: String): Int {
            val at = line.length - line.trimStart().length
            while (lists.isNotEmpty() && lists.last() > at) lists.removeLast()
            if (lists.isEmpty() || lists.last() < at) lists += at
            return lists.size - 1
        }
        val lines = source.replace("\r\n", "\n").split("\n")
        var next = 0
        while (next < lines.size) {
            val line = lines[next++]
            val trimmed = line.trim()
            val inside = code
            if (trimmed.startsWith("```")) {
                if (inside != null) {
                    blocks += Block.Code(inside.joinToString("\n"))
                    code = null
                } else {
                    flush()
                    code = mutableListOf()
                }
                continue
            }
            if (inside != null) {
                inside += line
                continue
            }
            val head = heading.find(trimmed)
            val number = numbered.find(trimmed)
            val isItem = number != null || trimmed.startsWith("- ") || trimmed.startsWith("* ") || trimmed.startsWith("+ ")
            if (trimmed.isNotEmpty() && !isItem && !inItem && !line.startsWith(" ")) lists.clear()
            when {
                trimmed.isEmpty() -> flush()
                rule.matches(trimmed) -> { flush(); blocks += Block.Rule }
                '|' in trimmed && next < lines.size && '|' in lines[next] && underHeading.matches(lines[next].trim()) -> {
                    flush()
                    val rows = mutableListOf(cells(trimmed))
                    next++
                    while (next < lines.size && '|' in lines[next]) rows += cells(lines[next++])
                    val width = rows.first().size
                    blocks += Block.Table(rows.map { row -> List(width) { row.getOrElse(it) { "" } } })
                }
                trimmed.startsWith(">") -> {
                    flush()
                    val said = mutableListOf(trimmed)
                    while (next < lines.size && lines[next].trimStart().startsWith(">")) said += lines[next++].trim()
                    blocks += Block.Quote(said.joinToString("\n") { it.removePrefix(">").trim() }.trim())
                }
                head != null -> { flush(); blocks += Block.Heading(head.groupValues[1].length, head.groupValues[2].trim()) }
                number != null -> { flush(); blocks += Block.Numbered(number.groupValues[1], number.groupValues[2], depth(line)); inItem = true }
                isItem -> { flush(); blocks += Block.Bullet(trimmed.drop(2), depth(line)); inItem = true }
                inItem -> blocks += when (val item = blocks.removeAt(blocks.lastIndex)) {
                    is Block.Bullet -> item.copy(text = "${item.text}\n$trimmed")
                    is Block.Numbered -> item.copy(text = "${item.text}\n$trimmed")
                    else -> item
                }
                else -> paragraph += line
            }
        }
        code?.takeIf { it.isNotEmpty() }?.let { blocks += Block.Code(it.joinToString("\n")) }
        flush()
        return blocks
    }

    // An underscore inside a word (`snake_case`) is only an underscore.
    private val inline = Regex(
        """`([^`]+)`|\[([^\]]+)]\(([^)\s]+)\)|\*\*(\S(?:.*?\S)?)\*\*|(?<!\w)__(\S(?:.*?\S)?)__(?!\w)|\*(\S(?:[^*]*?\S)?)\*|(?<!\w)_(\S(?:[^_]*?\S)?)_(?!\w)""",
    )

    fun runs(text: String, style: Run = Run("")): List<Run> {
        val out = mutableListOf<Run>()
        var at = 0
        for (m in inline.findAll(text)) {
            if (m.range.first > at) out += style.copy(text = text.substring(at, m.range.first))
            at = m.range.last + 1
            val g = m.groupValues
            out += when {
                g[1].isNotEmpty() -> listOf(style.copy(text = g[1], code = true))
                g[2].isNotEmpty() -> runs(g[2], style.copy(link = g[3].takeIf(::isWeb)))
                g[4].isNotEmpty() -> runs(g[4], style.copy(bold = true))
                g[5].isNotEmpty() -> runs(g[5], style.copy(bold = true))
                g[6].isNotEmpty() -> runs(g[6], style.copy(italic = true))
                else -> runs(g[7], style.copy(italic = true))
            }
        }
        if (at < text.length) out += style.copy(text = text.substring(at))
        return out
    }

    /** What an agent writes can't open another app on the phone. */
    private fun isWeb(url: String) = url.startsWith("https://", ignoreCase = true) || url.startsWith("http://", ignoreCase = true)
}

@Composable
fun MarkdownText(source: String, modifier: Modifier = Modifier, style: TextStyle = Type.callout, fill: Boolean = true) {
    val blocks = remember(source) { Markdown.parse(source) }
    SelectionContainer(if (fill) modifier.fillMaxWidth() else modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (block in blocks) {
                when (block) {
                    is Markdown.Block.Heading -> Text(
                        styled(block.text),
                        style = if (block.level == 1) Type.body.copy(fontWeight = FontWeight.Bold) else Type.callout.copy(fontWeight = if (block.level == 2) FontWeight.Bold else FontWeight.SemiBold),
                        color = Flow.ink,
                    )
                    is Markdown.Block.Paragraph -> Text(styled(block.text), style = style, color = Flow.ink)
                    is Markdown.Block.Bullet -> Item("•", block.text, block.depth, style, Modifier.clearAndSetSemantics {})
                    is Markdown.Block.Numbered -> Item("${block.number}.", block.text, block.depth, style, Modifier.widthIn(min = 18.dp))
                    is Markdown.Block.Quote -> {
                        val line = Flow.borderStrong
                        Text(styled(block.text), Modifier.drawBehind { drawRect(line, size = size.copy(width = 2.dp.toPx())) }.padding(start = 12.dp), style = style, color = Flow.muted)
                    }
                    is Markdown.Block.Table -> Table(block.rows, style)
                    Markdown.Block.Rule -> Hairline(Modifier.padding(vertical = 4.dp))
                    is Markdown.Block.Code -> {
                        val shape = RoundedCornerShape(8.dp)
                        Box(Modifier.fillMaxWidth().clip(shape).background(Flow.fieldGround).border(1.dp, Flow.border, shape).horizontalScroll(rememberScrollState())) {
                            Text(block.code, Modifier.padding(10.dp), style = Type.mono, color = Flow.ink, softWrap = false)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Item(mark: String, text: String, depth: Int, style: TextStyle, markModifier: Modifier) = Row(Modifier.padding(start = 20.dp * minOf(depth, 4)), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
    Text(mark, markModifier.alignByBaseline(), style = style, color = Flow.muted, textAlign = TextAlign.End)
    Text(styled(text), Modifier.weight(1f).alignByBaseline(), style = style, color = Flow.ink)
}

/** As wide as what is in it, and scrolled sideways when that is more than the page. */
@Composable
private fun Table(rows: List<List<String>>, style: TextStyle) {
    val shape = RoundedCornerShape(8.dp)
    val columns = rows.first().size
    Layout(
        {
            rows.forEachIndexed { y, row ->
                row.forEach { Text(styled(it), Modifier.padding(horizontal = 10.dp, vertical = 7.dp), style = if (y == 0) style.copy(fontWeight = FontWeight.SemiBold) else style, color = Flow.ink) }
            }
            repeat(rows.size - 1) { Hairline() }
        },
        Modifier.clip(shape).border(1.dp, Flow.border, shape).horizontalScroll(rememberScrollState()),
    ) { parts, _ ->
        val cells = parts.take(rows.size * columns).map { it.measure(Constraints(maxWidth = 260.dp.roundToPx())) }
        val widths = List(columns) { x -> rows.indices.maxOf { y -> cells[y * columns + x].width } }
        val heights = List(rows.size) { y -> (0 until columns).maxOf { x -> cells[y * columns + x].height } }
        val lines = parts.drop(cells.size).map { it.measure(Constraints.fixedWidth(widths.sum())) }
        layout(widths.sum(), heights.sum()) {
            var top = 0
            rows.indices.forEach { y ->
                var left = 0
                repeat(columns) { x -> cells[y * columns + x].placeRelative(left, top); left += widths[x] }
                top += heights[y]
                lines.getOrNull(y)?.placeRelative(0, top)
            }
        }
    }
}

@Composable
private fun styled(text: String): AnnotatedString {
    val runs = remember(text) { Markdown.runs(text) }
    val ground = Flow.surfaceElevated
    return buildAnnotatedString {
        for (run in runs) {
            val span = SpanStyle(
                fontWeight = if (run.bold) FontWeight.SemiBold else null,
                fontStyle = if (run.italic) FontStyle.Italic else null,
                fontFamily = if (run.code) FontFamily.Monospace else null,
                background = if (run.code) ground else Color.Unspecified,
            )
            withStyle(span) {
                if (run.link == null) append(run.text)
                else withLink(LinkAnnotation.Url(run.link, TextLinkStyles(SpanStyle(textDecoration = TextDecoration.Underline)))) { append(run.text) }
            }
        }
    }
}
