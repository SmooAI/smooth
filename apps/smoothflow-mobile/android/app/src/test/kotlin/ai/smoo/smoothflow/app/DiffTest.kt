package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.DiffBase
import ai.smoo.smoothflow.app.flow.DiffComment
import ai.smoo.smoothflow.app.flow.DiffFile
import ai.smoo.smoothflow.app.flow.DiffHunk
import ai.smoo.smoothflow.app.flow.DiffLine
import ai.smoo.smoothflow.app.flow.DiffLineKind
import ai.smoo.smoothflow.app.flow.DiffPayload
import ai.smoo.smoothflow.app.flow.DiffResult
import ai.smoo.smoothflow.app.flow.DiffRules
import ai.smoo.smoothflow.app.flow.DiffStyle
import ai.smoo.smoothflow.app.flow.FlowDaemonInfo
import ai.smoo.smoothflow.app.flow.FlowFrames
import ai.smoo.smoothflow.app.flow.FlowInbound
import ai.smoo.smoothflow.app.flow.FlowOutbound
import ai.smoo.smoothflow.app.flow.FlowSession
import ai.smoo.smoothflow.app.flow.FlowState
import ai.smoo.smoothflow.app.flow.FlowStore
import ai.smoo.smoothflow.app.flow.FlowStoreState
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** th-26f5b9: the Diff tab's wire codec, its slice of the store, and the scalar-offset styling. Twin of iOS DiffTests. */
class DiffTest {
    /** The engine's shape (and the mock's): empty arrays / false flags omitted, offsets in Unicode scalars, noise stubbed, a budget stub. */
    private val wire = """
        {"channel":"flow","type":"flow.diff","id":"fs-1","base":"uncommitted","diff":{
          "base":"uncommitted","from":{"ref":"aaa","label":"HEAD"},"to":{"ref":"bbb","label":"worktree"},
          "files":[
            {"path":"src/lib.rs","status":"modified","language":"Rust","added":1,"deleted":1,"hunks":[
              {"id":"h1","old_start":1,"old_lines":2,"new_start":1,"new_lines":2,"section":"fn main() {","lines":[
                {"kind":"ctx","old":1,"new":1,"text":"let a = 1;","syntax":[[0,3,0],[8,9,3]]},
                {"kind":"del","old":2,"text":"let café = 2;","words":[[11,12]]},
                {"kind":"add","new":2,"text":"let café = 3;","words":[[11,12]],"no_eol":true}
              ],"staged":true}]},
            {"path":"Cargo.lock","status":"modified","added":40,"deleted":2,"noise":"lockfile","collapsed_by_default":true,"hunks_omitted":"collapsed"},
            {"path":"docs/big.md","status":"modified","added":900,"deleted":3,"hunks_omitted":"budget"},
            {"path":"logo.png","status":"added","binary":true,"added":0,"deleted":0}
          ],
          "added":941,"deleted":6,"truncated":true,"files_omitted":2,"legend":["keyword","string","comment","number"]}}
    """.trimIndent()

    private fun decoded(): FlowInbound.Diff = FlowFrames.decode(wire) as? FlowInbound.Diff ?: error("not decoded as flow.diff")

    @Test
    fun `decodes the engine wire`() {
        val f = decoded()
        assertEquals("fs-1", f.id)
        assertEquals(DiffBase.UNCOMMITTED, f.base)
        assertNull(f.path)
        val d = f.diff
        assertEquals(4, d.files.size)
        assertEquals(listOf(941, 6, 2), listOf(d.added, d.deleted, d.filesOmitted))
        assertTrue(d.truncated)
        val h = d.files[0].hunks[0]
        assertTrue(h.staged)
        assertEquals("@@ -1,2 +1,2 @@ fn main() {", h.header)
        assertEquals(DiffLineKind.DEL, h.lines[1].kind)
        assertEquals(listOf(listOf(11, 12)), h.lines[1].words)
        assertTrue(h.lines[2].noEol)
        assertEquals("collapsed", d.files[1].hunksOmitted)
        assertTrue(d.files[1].collapsedByDefault)
        assertEquals("budget", d.files[2].hunksOmitted)
        assertTrue(d.files[3].binary)
        assertEquals("A", d.files[3].badge)

        assertEquals(FlowInbound.DiffChanged("fs-1"), FlowFrames.decode("""{"type":"flow.diff.changed","id":"fs-1"}"""))
        assertEquals(
            FlowInbound.DiffResultFrame(DiffResult("fs-1", "revert", "h1", "a.rs")),
            FlowFrames.decode("""{"channel":"flow","type":"flow.diff.result","id":"fs-1","action":"revert","hunk_id":"h1","file":"a.rs"}"""),
        )
        assertNull("an unknown base is not a frame we know", FlowFrames.decode("""{"type":"flow.diff","id":"x","base":"main","diff":{}}"""))
    }

    @Test
    fun `outbound frames carry base and seq`() {
        val diff = FlowOutbound.Diff("fs-1", DiffBase.BRANCH, null, 3).toJson()
        assertEquals("flow.diff", diff["type"]!!.jsonPrimitive.content)
        assertEquals("flow", diff["channel"]!!.jsonPrimitive.content)
        assertEquals("branch", diff["base"]!!.jsonPrimitive.content)
        assertEquals(JsonNull, diff["path"])
        assertEquals(3, diff["seq"]!!.jsonPrimitive.int)
        assertEquals("Cargo.lock", FlowOutbound.Diff("fs-1", DiffBase.TURN, "Cargo.lock", 4).toJson()["path"]!!.jsonPrimitive.content)
        val revert = FlowOutbound.DiffRevert("fs-1", DiffBase.TURN, "h1", 5).toJson()
        assertEquals(listOf("flow.diff.revert", "turn", "h1"), listOf("type", "base", "hunk_id").map { revert[it]!!.jsonPrimitive.content })
        assertEquals("stage is an index operation", "uncommitted", FlowOutbound.DiffStage("fs-1", "h1", 6).toJson()["base"]!!.jsonPrimitive.content)
        assertEquals("flow.diff.unstage", FlowOutbound.DiffUnstage("fs-1", "h1", 7).toJson()["type"]!!.jsonPrimitive.content)
        val comments = listOf(
            DiffComment("a.rs", "h1", 3, 5, text = "why?"),
            DiffComment("b.rs", "h2", 9, 9, side = "old", text = "keep this"),
            DiffComment("c.rs", text = "general"),
        )
        val review = FlowOutbound.DiffReview("fs-1", DiffBase.TURN, comments, 8).toJson()
        assertEquals("flow.diff.review", review["type"]!!.jsonPrimitive.content)
        val sent = review["comments"]!!.jsonArray.map { it.jsonObject }
        assertEquals(listOf(3, 5), sent[0]["line_range"]!!.jsonArray.map { it.jsonPrimitive.int })
        assertEquals("h1", sent[0]["hunk_id"]!!.jsonPrimitive.content)
        assertEquals("old", sent[1]["side"]!!.jsonPrimitive.content)
        assertNull("a file comment has no range", sent[2]["line_range"])
        assertEquals(listOf("a.rs:3-5", "b.rs:9", "c.rs"), comments.map { it.location })
    }

    @Test
    fun `store folds pages and results and forgets with the session`() {
        val store = FlowStore()
        store.apply(FlowInbound.Hello(FlowDaemonInfo(), listOf(FlowSession("fs-1", title = "t", state = FlowState.WORKING), FlowSession("sh", kind = "shell", title = "s", state = FlowState.WORKING))))
        assertEquals("an agent opens on its last turn", DiffBase.TURN, store.value.diffBase("fs-1"))
        assertEquals("a shell on its uncommitted work", DiffBase.UNCOMMITTED, store.value.diffBase("sh"))
        store.setDiffBase("fs-1", DiffBase.UNCOMMITTED)
        assertEquals("the pick is remembered per session", DiffBase.UNCOMMITTED, store.value.diffBase("fs-1"))

        val listing = decoded().diff
        store.apply(FlowInbound.Diff("fs-1", DiffBase.UNCOMMITTED, null, listing))
        assertTrue(store.beginPage("fs-1", DiffBase.UNCOMMITTED, "docs/big.md"))
        assertFalse("one request per page, not one per recomposition", store.beginPage("fs-1", DiffBase.UNCOMMITTED, "docs/big.md"))
        val page = DiffPayload(DiffBase.UNCOMMITTED, files = listOf(DiffFile("docs/big.md", added = 900, deleted = 3, hunks = listOf(DiffHunk("hb", lines = listOf(DiffLine(DiffLineKind.ADD, new = 1, text = "x")))))))
        store.apply(FlowInbound.Diff("fs-1", DiffBase.UNCOMMITTED, "docs/big.md", page))
        val merged = store.value.diff("fs-1", DiffBase.UNCOMMITTED)!!
        assertEquals("a page replaces its file, nothing else", 4, merged.files.size)
        assertEquals(listOf("hb"), merged.files[2].hunks.map { it.id })
        assertNull(merged.files[2].hunksOmitted)
        assertEquals("the listing's totals stand", 941, merged.added)
        assertFalse(store.value.isPageLoading("fs-1", DiffBase.UNCOMMITTED, "docs/big.md"))

        // Viewed keys follow the change: a new hunk id brings the file back unviewed.
        val f = merged.files[0]
        store.toggleViewed("fs-1", f)
        assertTrue(store.value.isViewed("fs-1", f))
        assertFalse(store.value.isViewed("fs-1", f.copy(hunks = listOf(f.hunks[0].copy(id = "h1-again")))))

        store.addComment("fs-1", DiffComment("src/lib.rs", "h1", 2, 2, text = "x"))
        store.apply(FlowInbound.DiffResultFrame(DiffResult("fs-1", "revert", "h1", "src/lib.rs")))
        assertEquals("Reverted a hunk in src/lib.rs.", store.value.diffNotices["fs-1"]?.text)
        assertEquals("a hunk action keeps the pending review", 1, store.value.comments("fs-1").size)
        store.apply(FlowInbound.DiffResultFrame(DiffResult("fs-1", "review", message = "Code review…")))
        assertTrue("a sent review clears the pending comments", store.value.comments("fs-1").isEmpty())
        assertEquals(false, store.value.diffNotices["fs-1"]?.isError)

        store.dropDiffs("fs-1", null)
        assertNull(store.value.diff("fs-1", DiffBase.UNCOMMITTED))
        store.apply(FlowInbound.Diff("fs-1", DiffBase.TURN, null, listing))
        assertNull("a reply for a base the user moved off is dropped", store.value.diff("fs-1", DiffBase.TURN))
        store.apply(FlowInbound.Diff("fs-1", DiffBase.UNCOMMITTED, null, listing))
        store.addComment("fs-1", DiffComment("a", text = "kept"))
        store.reset()
        assertNull("the engine's diffs go with the connection", store.value.diff("fs-1", DiffBase.UNCOMMITTED))
        assertEquals("the user's review survives a reconnect", 1, store.value.comments("fs-1").size)
        store.apply(FlowInbound.SessionRemoved("fs-1"))
        assertTrue("comments die with the session", store.value.comments("fs-1").isEmpty())
        assertEquals("pageKey", "a|turn|p", FlowStoreState.pageKey("a", DiffBase.TURN, "p"))
    }

    @Test
    fun `a comment anchors the last line of its range on its side`() {
        val f = decoded().diff.files[0]
        val onAdd = DiffComment(f.path, "h1", 1, 2, text = "x")
        assertTrue("new line 2 is the add", DiffRules.anchors(onAdd, f, 0, 2))
        assertFalse("the del has no new number", DiffRules.anchors(onAdd, f, 0, 1))
        assertTrue(DiffRules.anchors(DiffComment(f.path, "h1", 2, 2, side = "old", text = "x"), f, 0, 1))
        assertFalse(DiffRules.anchors(DiffComment(f.path, "other", 2, 2, text = "x"), f, 0, 2))
        assertEquals("old" to 2, f.hunks[0].lines[1].anchor)
        assertEquals("new" to 2, f.hunks[0].lines[2].anchor)
    }

    @Test
    fun `style runs use scalar offsets`() {
        val d = decoded().diff
        val lines = d.files[0].hunks[0].lines
        assertEquals(
            listOf(DiffStyle.Run("let", "keyword", false), DiffStyle.Run(" a = ", null, false), DiffStyle.Run("1", "number", false), DiffStyle.Run(";", null, false)),
            DiffStyle.runs(lines[0], d.legend),
        )
        // `é` is two UTF-8 bytes but one scalar: the word span [11,12) is the `3`.
        assertEquals(
            listOf(DiffStyle.Run("let café = ", null, false), DiffStyle.Run("3", null, true), DiffStyle.Run(";", null, false)),
            DiffStyle.runs(lines[2], d.legend),
        )
        // An astral char is one scalar but two UTF-16 chars; out-of-range spans clamp; an unknown legend index and a ctx word span are ignored.
        val odd = DiffLine(DiffLineKind.CTX, text = "a😀b", syntax = listOf(listOf(1, 99, 1), listOf(0, 1, 42)), words = listOf(listOf(0, 3)))
        assertEquals(listOf(DiffStyle.Run("a", null, false), DiffStyle.Run("😀b", "string", false)), DiffStyle.runs(odd, d.legend))
        assertEquals(emptyList<DiffStyle.Run>(), DiffStyle.runs(DiffLine(DiffLineKind.ADD, text = ""), d.legend))
    }
}
