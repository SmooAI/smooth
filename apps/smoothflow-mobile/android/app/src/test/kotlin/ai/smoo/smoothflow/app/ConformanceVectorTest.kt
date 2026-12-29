package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.DiffBase
import ai.smoo.smoothflow.app.flow.DiffLineKind
import ai.smoo.smoothflow.app.flow.DiffRules
import ai.smoo.smoothflow.app.flow.DiffWire
import ai.smoo.smoothflow.app.flow.FlowActivityDepth
import ai.smoo.smoothflow.app.flow.FlowCenterTab
import ai.smoo.smoothflow.app.flow.FlowClientRules
import ai.smoo.smoothflow.app.flow.FlowFrames
import ai.smoo.smoothflow.app.flow.FlowHandoff
import ai.smoo.smoothflow.app.flow.FlowHarness
import ai.smoo.smoothflow.app.flow.FlowInbound
import ai.smoo.smoothflow.app.flow.FlowSession
import ai.smoo.smoothflow.app.flow.FlowState
import ai.smoo.smoothflow.app.flow.FlowTabGate
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * Replays the SmoothFlow Client Spec conformance vectors against this app's [FlowClientRules].
 * `crates/smooth-flow-client` writes the vectors and the Mac and iPhone apps replay the same
 * files. A failure means the phone disagrees with the spec: fix the app. pane.json and close.json
 * are desktop-only. Twin of iOS ConformanceVectorTests.
 */
class ConformanceVectorTest {

    private fun cases(file: String): List<JsonObject> {
        val root = Json.parseToJsonElement(RepoFile.text("spec/vectors/$file")).jsonObject
        val cases = root.getValue("cases").jsonArray.map { it.jsonObject }
        assertTrue("$file has no cases", cases.isNotEmpty())
        return cases
    }

    /** A vector session through the app's own wire codec, as a `flow.session` frame would arrive. */
    private fun session(el: JsonElement): FlowSession {
        val frame = buildJsonObject {
            put("channel", "flow")
            put("type", "flow.session")
            put("session", el)
        }
        return (FlowFrames.decode(frame) as? FlowInbound.Session)?.session ?: error("the app's codec rejected a vector session: $el")
    }

    private fun JsonObject.str(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it !is JsonNull && it.isString }?.content

    private fun JsonElement?.isNull(): Boolean = this == null || this is JsonNull

    @Test
    fun `title vectors`() {
        val all = cases("title.json")
        for (c in all) {
            val name = c.str("name")
            val input = c.getValue("input").jsonObject
            val s = session(input.getValue("session"))
            val want = c.getValue("expected").jsonObject.str("title")
            assertEquals(name, want, FlowClientRules.tabTitle(s, input.str("home").orEmpty()))
        }
    }

    @Test
    fun `gate vectors`() {
        val all = cases("gate.json")
        assertEquals(6, all.size)
        for (c in all) {
            val name = c.str("name")
            val input = c.getValue("input").jsonObject
            val packet = input["packet"].takeUnless { it.isNull() }?.jsonObject?.let { FlowTabGate.Packet(it.str("head"), it.str("branch")) }
            val g = FlowTabGate.of(input.str("kind").orEmpty(), input.str("branch"), input.str("state_source"), packet)
            val expected = c.getValue("expected").jsonObject
            val want = expected.getValue("gate").jsonObject
            assertEquals(name, want.getValue("diff").jsonPrimitive.booleanOrNull, g.diff)
            assertEquals(name, want.getValue("pr").jsonPrimitive.booleanOrNull, g.pr)
            assertEquals(name, want.str("activity"), g.activity.wire)
            val tabs = expected.getValue("tabs").jsonArray.map { it.jsonObject }
            assertEquals(name, FlowCenterTab.entries.size, tabs.size)
            for (t in tabs) {
                val tab = FlowCenterTab.parse(t.str("tab")) ?: error("$name: unknown tab $t")
                assertEquals("$name / $tab", t.getValue("allowed").jsonPrimitive.booleanOrNull, g.allows(tab))
                assertEquals("$name / $tab", t.str("why_not"), g.whyNot(tab))
            }
        }
    }

    @Test
    fun `fleet vectors`() {
        val all = cases("fleet.json")
        assertEquals(2, all.size)
        for (c in all) {
            val name = c.str("name")
            val sessions = (c.getValue("input").jsonObject.getValue("sessions") as JsonArray).map { session(it) }
            val expected = c.getValue("expected").jsonObject
            val groups = FlowClientRules.grouped(sessions).map { listOf(it.project) + it.sessions.map(FlowSession::id) }
            val want = expected.getValue("groups").jsonArray.map { g ->
                val o = g.jsonObject
                listOf(o.str("project").orEmpty()) + o.getValue("sessions").jsonArray.map { it.jsonPrimitive.content }
            }
            assertEquals(name, want, groups)
            val n = FlowClientRules.counts(sessions)
            val wc = expected.getValue("counts").jsonObject
            assertEquals(
                name,
                listOf("working", "needs_you", "done", "idle").map { wc.getValue(it).jsonPrimitive.int },
                listOf(n.working, n.needsYou, n.done, n.idle),
            )
        }
    }

    @Test
    fun `directory vectors`() {
        val all = cases("directory.json")
        assertEquals(15, all.size)
        all.forEachIndexed { i, c ->
            val input = c.getValue("input").jsonObject
            val home = input.str("home").orEmpty()
            val expected = c["expected"]
            val label = "directory.json case $i"
            when (input.str("fn")) {
                "abbreviate" -> assertEquals(label, expected?.jsonPrimitive?.content, FlowClientRules.abbreviate(input.str("path").orEmpty(), home))
                "expanded_path" -> assertEquals(
                    label,
                    expected.takeUnless { it.isNull() }?.jsonPrimitive?.content,
                    FlowClientRules.expandedPath(input.str("typed").orEmpty(), home),
                )
                "moved" -> assertEquals(
                    label,
                    expected?.jsonPrimitive?.int,
                    FlowClientRules.moved(input.getValue("index").jsonPrimitive.int, input.getValue("delta").jsonPrimitive.int, input.getValue("count").jsonPrimitive.int),
                )
                else -> fail("unknown fn in $label: ${input["fn"]}")
            }
        }
    }

    @Test
    fun `the reference is shown beside the name once`() {
        fun tag(title: String, pearl: String? = null, pinned: Boolean = false) =
            FlowClientRules.reference(FlowSession(id = "a", title = title, titlePinned = pinned, pearlId = pearl, state = FlowState.IDLE), "")
        assertEquals("th-1", tag("fix the parser", "th-1"))
        assertEquals("SMOODEV-12", tag("SMOODEV-12: Fix the login"))
        assertEquals("it is still in the name", null, tag("SMOODEV-12: Fix the login", pinned = true))
        assertEquals("the pearl is the name", null, tag("", "th-1"))
        assertEquals(null, tag("fix the parser", " "))
    }

    /** The session-shaped gate the UI calls: the harness's state source from the engine's list, the packet once fetched. */
    @Test
    fun `gate for a session row`() {
        val s = FlowSession(id = "a", kind = "aider", title = "t", branch = "main", state = FlowState.WORKING)
        val scrape = listOf(FlowHarness(name = "aider", stateSource = "scrape"))
        assertEquals(FlowTabGate(diff = true, pr = true, activity = FlowActivityDepth.THIN), FlowTabGate.of(s, scrape, null))
        val noHead = FlowHandoff(handoff = FlowHandoff.Handoff(null, null, null, emptyList(), null, null))
        assertEquals(FlowTabGate(diff = false, pr = false, activity = FlowActivityDepth.FULL), FlowTabGate.of(s, emptyList(), noHead))
        assertEquals(FlowCenterTab.TERMINAL, FlowTabGate.NOTHING.resolve(FlowCenterTab.DIFF))
    }

    /** spec §14 (th-26f5b9): the Diff viewer's pure rules — the cases the Mac app and iOS replay. A `next_*` step that finds nothing stays put. */
    @Test
    fun `diff vectors`() {
        val all = cases("diff.json")
        assertEquals(26, all.size)
        for (c in all) {
            val name = c.str("name")
            val input = c.getValue("input").jsonObject
            val expected = c["expected"]
            fun ints(key: String) = input.getValue(key).jsonArray.map { it.jsonPrimitive.int }
            when (input.str("fn")) {
                "side_by_side" -> {
                    val kinds = input.getValue("kinds").jsonArray.map { DiffLineKind.parse(it.jsonPrimitive.content)!! }
                    val rows = DiffRules.sideBySide(kinds).map { listOf(it.left ?: -1, it.right ?: -1) }
                    val want = expected!!.jsonObject.getValue("rows").jsonArray.map { r ->
                        val o = r.jsonObject
                        listOf(o["left"].takeUnless { it.isNull() }?.jsonPrimitive?.int ?: -1, o["right"].takeUnless { it.isNull() }?.jsonPrimitive?.int ?: -1)
                    }
                    assertEquals(name, want, rows)
                }
                "tree" -> {
                    val paths = input.getValue("paths").jsonArray.map { it.jsonPrimitive.content }
                    val exp = expected!!.jsonObject
                    val rows = DiffRules.tree(paths).map { "${it.kind}|${it.name}|${it.path}|${it.depth}|${it.file ?: -1}" }
                    val want = exp.getValue("rows").jsonArray.map { r ->
                        val o = r.jsonObject
                        "${o.str("kind")}|${o.str("name")}|${o.str("path")}|${o.getValue("depth").jsonPrimitive.int}|${o["file"].takeUnless { it.isNull() }?.jsonPrimitive?.int ?: -1}"
                    }
                    assertEquals(name, want, rows)
                    assertEquals(name, exp.getValue("file_order").jsonArray.map { it.jsonPrimitive.int }, DiffRules.fileOrder(paths))
                }
                "display" -> {
                    // Through the app's own wire decoder, as a `flow.diff` file would arrive.
                    val file = DiffWire.file(input.getValue("file").jsonObject) ?: error("$name: the codec rejected the file")
                    val exp = expected!!.jsonObject
                    val d = DiffRules.display(file, input["viewed"]?.jsonPrimitive?.booleanOrNull ?: false)
                    val want = exp.getValue("display").jsonObject
                    assertEquals(name, want.getValue("collapsed").jsonPrimitive.booleanOrNull, d.collapsed)
                    assertEquals(name, want.str("reason"), d.reason)
                    assertEquals(name, want.getValue("fetch").jsonPrimitive.booleanOrNull, d.fetch)
                    assertEquals(name, exp.str("viewed_key"), DiffRules.viewedKey(file))
                }
                "next_hunk" -> {
                    val counts = ints("hunks")
                    val collapsed = input.getValue("collapsed").jsonArray.map { it.jsonPrimitive.booleanOrNull ?: false }
                    val order = ints("order")
                    var at: Pair<Int, Int>? = null
                    for (step in expected!!.jsonObject.getValue("steps").jsonArray.map { it.jsonObject }) {
                        val forward = step["forward"]?.jsonPrimitive?.booleanOrNull ?: true
                        at = DiffRules.nextHunk(counts, order, collapsed, at, forward) ?: at
                        val want = step["at"].takeUnless { it.isNull() }?.jsonArray?.map { it.jsonPrimitive.int }
                        assertEquals(name, want, at?.let { listOf(it.first, it.second) })
                    }
                }
                "next_file" -> {
                    val order = ints("order")
                    var at: Int? = null
                    for (step in expected!!.jsonObject.getValue("steps").jsonArray.map { it.jsonObject }) {
                        at = DiffRules.nextFile(order, at, step["forward"]?.jsonPrimitive?.booleanOrNull ?: true) ?: at
                        assertEquals(name, step["at"].takeUnless { it.isNull() }?.jsonPrimitive?.int, at)
                    }
                }
                "default_base" -> assertEquals(name, expected?.jsonPrimitive?.content, DiffRules.defaultBase(input.str("kind").orEmpty()).wire)
                "base_label" -> {
                    val base = DiffBase.parse(input.str("base")) ?: error("$name: unknown base")
                    val ref = input.str("from_label")?.let(DiffRules::branchRef)
                    assertEquals(name, expected?.jsonPrimitive?.content, DiffRules.baseLabel(base, ref))
                }
                // A phone has no shortcut layer; the table is still the spec's, and every action is a visible control.
                "keys" -> assertEquals(
                    name,
                    expected!!.jsonArray.map { "${it.jsonObject.str("key")}=${it.jsonObject.str("action")}" },
                    DiffRules.ACTIONS.map { (k, a) -> "$k=$a" },
                )
                else -> fail("unknown fn in $name")
            }
        }
    }
}
