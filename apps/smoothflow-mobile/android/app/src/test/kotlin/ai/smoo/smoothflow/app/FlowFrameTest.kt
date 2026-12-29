package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowDecision
import ai.smoo.smoothflow.app.flow.FlowDeepLink
import ai.smoo.smoothflow.app.flow.FlowFrames
import ai.smoo.smoothflow.app.flow.FlowHarness
import ai.smoo.smoothflow.app.flow.FlowInbound
import ai.smoo.smoothflow.app.flow.FlowOutbound
import ai.smoo.smoothflow.app.flow.FlowState
import java.util.Base64
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The `flow.*` codec against the v0 contract. Twin of iOS FlowFramesTests. */
class FlowFrameTest {

    @Test
    fun `decodes hello with sessions and attention`() {
        val raw = """{"channel":"flow","type":"flow.hello","daemon":{"version":"0.41.0","machine_label":"studio"},
          "sessions":[{"id":"fs-1","kind":"claude","title":"pearls → sqlite","worktree":"/r/smooth-th-d3e842","branch":"b","pearl_id":"th-d3e842",
          "state":"needs_you","attention":{"reason":"permission","detail":"git push","request_id":"rq-1"},"created_at":"2026-09-07T20:00:00Z","updated_at":"2026-09-07T20:05:00.250Z","unread":true}]}"""
        val hello = FlowFrames.decode(raw) as FlowInbound.Hello
        assertEquals("studio", hello.daemon.machineLabel)
        val s = hello.sessions.single()
        assertEquals(FlowState.NEEDS_YOU, s.state)
        assertTrue(s.attention!!.isPermission)
        assertEquals("rq-1", s.attention!!.requestId)
        assertTrue(s.unread)
        assertEquals("smooth-th-d3e842", s.worktreeName)
        assertNotNull("fractional-second RFC3339 must parse", s.updatedAt)
    }

    @Test
    fun `decodes hello harnesses and the harnesses frame`() {
        val raw = """{"channel":"flow","type":"flow.hello","daemon":{"version":"0.44.0"},"sessions":[],
          "harnesses":[{"name":"claude","display_name":"Claude Code","kind":"claude","installed":true,"binary_path":"/opt/homebrew/bin/claude","state_source":"hooks","order_index":0,"origin":"builtin"},
                       {"name":"opencode","display_name":"OpenCode","kind":"opencode","installed":false,"binary_path":null,"state_source":"hooks","order_index":1,"reason":"`opencode` not found on PATH","origin":"builtin"},
                       {"name":"th-code","display_name":"th code","kind":"th-code","installed":true,"state_source":"native","hidden":true,"order_index":2,"origin":"builtin"}]}"""
        val hello = FlowFrames.decode(raw) as FlowInbound.Hello
        assertEquals(listOf("claude", "opencode", "th-code"), hello.harnesses.map { it.name })
        assertFalse("omitted hidden reads as false", hello.harnesses[0].hidden)
        assertNull(hello.harnesses[0].reason)
        assertEquals("/opt/homebrew/bin/claude", hello.harnesses[0].binaryPath)
        assertFalse(hello.harnesses[1].installed)
        assertNull("an explicit null binary_path", hello.harnesses[1].binaryPath)
        assertEquals("OpenCode — `opencode` not found on PATH", hello.harnesses[1].pickerLabel)
        assertTrue(hello.harnesses[2].hidden)
        assertEquals("native", hello.harnesses[2].stateSource)
        // An older engine sends no list at all.
        val bare = FlowFrames.decode("""{"channel":"flow","type":"flow.hello","daemon":{"version":"0.41.0"},"sessions":[]}""") as FlowInbound.Hello
        assertTrue(bare.harnesses.isEmpty())
        val list = FlowFrames.decode("""{"channel":"flow","type":"flow.harnesses","harnesses":[{"name":"codex","display_name":"Codex","kind":"codex","installed":true,"state_source":"hooks","order_index":0}]}""") as FlowInbound.Harnesses
        assertEquals(listOf("codex"), list.harnesses.map { it.name })
        assertEquals("omitted origin decodes empty", "", list.harnesses[0].origin)
    }

    /** th-51bf88 / SMOODEV-3242: the doctor's verdict rides each row; degraded stays launchable. */
    @Test
    fun `decodes harness health`() {
        val raw = """{"channel":"flow","type":"flow.harnesses","harnesses":[
          {"name":"codex","display_name":"Codex","installed":true,"health":{"verdict":"degraded","reason":"2 of 5 SmoothFlow hooks are not trusted","fix":"codex"}},
          {"name":"claude","display_name":"Claude Code","installed":true,"health":{"verdict":"works"}},
          {"name":"aider","installed":false,"reason":"`aider` not found on PATH","health":{"verdict":"not_installed","fix":"uv tool install aider-chat"}},
          {"name":"pi","installed":true,"health":{"reason":"no verdict"}}]}"""
        val h = (FlowFrames.decode(raw) as FlowInbound.Harnesses).harnesses
        assertTrue(h[0].isDegraded)
        assertEquals("Codex — needs setup", h[0].pickerLabel)
        assertEquals("codex", h[0].health?.fix)
        assertFalse(h[1].isDegraded)
        assertEquals("Claude Code", h[1].pickerLabel)
        assertFalse("not installed is its own state", h[2].isDegraded)
        assertEquals("aider — `aider` not found on PATH", h[2].pickerLabel)
        assertNull("a health object without a verdict is ignored", h[3].health)
        assertEquals("degraded is still launchable", "codex", FlowHarness.defaultKind(FlowHarness.visible(h)))
    }

    @Test
    fun `harness visible order and default kind`() {
        val all = listOf(
            FlowHarness("opencode", installed = false, orderIndex = 2, reason = "not on PATH"),
            FlowHarness("th-code", hidden = true, orderIndex = 0),
            FlowHarness("codex", orderIndex = 1),
            FlowHarness("claude", orderIndex = 0),
        )
        val visible = FlowHarness.visible(all)
        assertEquals("engine order, hidden dropped", listOf("claude", "codex", "opencode"), visible.map { it.name })
        assertEquals("claude", FlowHarness.defaultKind(visible))
        assertEquals("first INSTALLED wins", "codex", FlowHarness.defaultKind(listOf(FlowHarness("opencode", installed = false), FlowHarness("codex"))))
        assertEquals("nothing installed: the first listed, so the engine can say why", "opencode", FlowHarness.defaultKind(listOf(FlowHarness("opencode", installed = false))))
        assertEquals("no list (older engine): the historical default", "claude", FlowHarness.defaultKind(emptyList()))
        assertEquals("equal order_index keeps wire position", listOf("b", "a"), FlowHarness.visible(listOf(FlowHarness("b"), FlowHarness("a"))).map { it.name })
    }

    @Test
    fun `decodes session, attention (incl null), removed`() {
        val s = FlowFrames.decode("""{"channel":"flow","type":"flow.session","session":{"id":"fs-2","kind":"shell","title":"t","state":"idle","unread":false}}""") as FlowInbound.Session
        assertEquals(FlowState.IDLE, s.session.state)
        val a = FlowFrames.decode("""{"channel":"flow","type":"flow.attention","id":"fs-2","attention":{"reason":"usage_limit","resume_at":"2026-09-07T16:00:00Z"}}""") as FlowInbound.Attention
        assertEquals("usage_limit", a.attention!!.reason)
        assertNotNull(a.attention!!.resumeAt)
        val cleared = FlowFrames.decode("""{"channel":"flow","type":"flow.attention","id":"fs-2","attention":null}""") as FlowInbound.Attention
        assertNull(cleared.attention)
        val r = FlowFrames.decode("""{"channel":"flow","type":"flow.session.removed","id":"fs-2"}""") as FlowInbound.SessionRemoved
        assertEquals("fs-2", r.id)
    }

    @Test
    fun `decodes screen, output, event, handoff, error`() {
        val screen = FlowFrames.decode("""{"channel":"flow","type":"flow.screen","id":"fs-1","cols":80,"rows":24,"text":"$ cargo test\nok"}""") as FlowInbound.Screen
        assertEquals(80, screen.screen.cols)
        val b64 = Base64.getEncoder().encodeToString("hello\r\n".toByteArray())
        val out = FlowFrames.decode("""{"channel":"flow","type":"flow.output","id":"fs-1","seq":7,"data_b64":"$b64"}""") as FlowInbound.Output
        assertEquals(7L, out.seq)
        assertEquals("hello\r\n", String(out.data))
        val ev = FlowFrames.decode("""{"channel":"flow","type":"flow.event","id":"fs-1","kind":"tool","text":"● Edit(store.rs)"}""") as FlowInbound.Event
        assertEquals("tool", ev.event.kind)
        val h = FlowFrames.decode(
            """{"channel":"flow","type":"flow.handoff","id":"fs-1","pearl":{"id":"th-d3e842","title":"t"},"handoff":{"branch":"b","head":"a91c0e2abc","dirty":["a.rs","b.rs"],"next":"push"},
               "checkpoints":[{"at":"2026-09-07T20:00:00Z","note":"tests green","auto":true}],"blocks":["th-1"],"pr":{"number":2901,"url":"https://github.com/x/y/pull/2901","ci":"green"}}""",
        ) as FlowInbound.Handoff
        assertEquals(listOf("a.rs", "b.rs"), h.packet.dirtyPaths)
        assertEquals(2901, h.packet.pr!!.number)
        assertEquals(1, h.packet.checkpoints.size)
        val err = FlowFrames.decode("""{"channel":"flow","type":"flow.error","ref":3,"code":"no_session","message":"gone"}""") as FlowInbound.Error
        assertEquals("no_session", err.error.code)
    }

    @Test
    fun `output over 16 KiB is dropped`() {
        val big = Base64.getEncoder().encodeToString(ByteArray(FlowFrames.MAX_OUTPUT_BYTES + 1) { 0x41 })
        assertNull(FlowFrames.decode("""{"channel":"flow","type":"flow.output","id":"fs-1","seq":1,"data_b64":"$big"}"""))
        val max = Base64.getEncoder().encodeToString(ByteArray(FlowFrames.MAX_OUTPUT_BYTES) { 0x41 })
        assertNotNull(FlowFrames.decode("""{"channel":"flow","type":"flow.output","id":"fs-1","seq":1,"data_b64":"$max"}"""))
    }

    @Test
    fun `unknown types, other channels, malformed are ignored`() {
        assertNull(FlowFrames.decode("""{"channel":"flow","type":"flow.fanout","fan_out":{}}"""))
        assertNull(FlowFrames.decode("""{"channel":"flow","type":"flow.something_new","id":"x"}"""))
        assertNull(FlowFrames.decode("""{"type":"stream_token","data":{}}"""))
        assertNull(FlowFrames.decode("""{"channel":"chat","type":"flow.session","session":{}}"""))
        assertNull(FlowFrames.decode("not json"))
        assertNull(FlowFrames.decode("""{"channel":"flow","type":"flow.session","session":{"id":"x"}}"""))
        assertNotNull("bare frame without channel is accepted (the mock)", FlowFrames.decode("""{"type":"flow.hello","sessions":[]}"""))
    }

    @Test
    fun `outbound frames carry channel and fields`() {
        val approve = FlowOutbound.Approve("fs-1", "rq-1", FlowDecision.ALLOW).toJson()
        assertEquals("flow", approve["channel"]!!.jsonPrimitive.content)
        assertEquals("flow.approve", approve["type"]!!.jsonPrimitive.content)
        assertEquals("rq-1", approve["request_id"]!!.jsonPrimitive.content)
        assertEquals("allow", approve["decision"]!!.jsonPrimitive.content)
        assertEquals("allow_session", FlowOutbound.Approve("x", "r", FlowDecision.ALLOW_SESSION).toJson()["decision"]!!.jsonPrimitive.content)

        val new = FlowOutbound.New(kind = "claude", prompt = "fix it", pearlId = "th-1").toJson()
        assertEquals("flow.new", new["type"]!!.jsonPrimitive.content)
        assertEquals("fix it", new["prompt"]!!.jsonPrimitive.content)
        assertEquals("th-1", new["pearl_id"]!!.jsonPrimitive.content)
        assertEquals(JsonNull, new["worktree"])

        val input = FlowOutbound.Input("fs-1", "ls\r".toByteArray()).toJson()
        assertEquals(Base64.getEncoder().encodeToString("ls\r".toByteArray()), input["data_b64"]!!.jsonPrimitive.content)
        assertEquals("flow.send", FlowOutbound.Send("fs-1", "x").toJson()["type"]!!.jsonPrimitive.content)
        assertEquals("flow.mark_read", FlowOutbound.MarkRead("a").toJson()["type"]!!.jsonPrimitive.content)
        assertEquals("true", FlowOutbound.Kill("a", true).toJson()["resume"]!!.jsonPrimitive.content)
        assertEquals("80", FlowOutbound.Attach("a", 80, 24).toJson()["cols"]!!.jsonPrimitive.content)
        assertEquals("flow.hello", FlowOutbound.Hello.toJson()["type"]!!.jsonPrimitive.content)
    }

    @Test
    fun `the board is asked and answers`() {
        val ask = FlowOutbound.Board("card", kotlinx.serialization.json.buildJsonObject { put("id", kotlinx.serialization.json.JsonPrimitive("th-1")) }, 7).toJson()
        assertEquals("flow.board", ask["type"]!!.jsonPrimitive.content)
        assertEquals("card", ask["ask"]!!.jsonPrimitive.content)
        assertEquals("7", ask["seq"]!!.jsonPrimitive.content)
        assertEquals("th-1", ask["with"]!!.jsonObject["id"]!!.jsonPrimitive.content)
        val answer = FlowFrames.decode("""{"channel":"flow","type":"flow.board","ref":7,"status":404,"data":{"error":"no such pearl"}}""") as FlowInbound.Board
        assertEquals(7, answer.ref)
        assertEquals(404, answer.status)
        assertEquals("no such pearl", answer.data.jsonObject["error"]!!.jsonPrimitive.content)
    }

    @Test
    fun `a pinned title is known`() {
        val s = FlowFrames.decode("""{"channel":"flow","type":"flow.session","session":{"id":"a","title":"t","title_pinned":true,"state":"idle"}}""") as FlowInbound.Session
        assertTrue(s.session.titlePinned)
    }

    @Test
    fun `deep link`() {
        assertEquals("fs-a1b2c3d4", FlowDeepLink.sessionId("smoothflow://session/fs-a1b2c3d4"))
        assertNull(FlowDeepLink.sessionId("smoothflow://session/"))
        assertNull(FlowDeepLink.sessionId("smoothflow://auth/callback?code=x"))
        assertNull(FlowDeepLink.sessionId("bigsmooth://session/fs-1"))
        assertNull(FlowDeepLink.sessionId(null))
    }
}
