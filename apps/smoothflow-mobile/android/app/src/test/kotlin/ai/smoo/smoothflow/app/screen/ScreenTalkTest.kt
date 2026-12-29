package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.obj
import ai.smoo.smoothflow.app.guard.GuardProblem
import ai.smoo.smoothflow.app.guard.GuardVectors
import ai.smoo.smoothflow.app.guard.bytes
import ai.smoo.smoothflow.app.guard.text
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

private const val ID = "0D3C4C3C-4F0B-4C8E-9A43-0C6C6E3D1B11"

class ScreenTalkTest {
    private val heard = checkNotNull(GuardVectors.talk.obj("heard"))
    private val said = checkNotNull(GuardVectors.talk.obj("said"))

    /** 300 and 300.0 are one number. */
    private fun same(e: JsonElement): Any = when (e) {
        is JsonObject -> e.mapValues { same(it.value) }
        is JsonArray -> e.map(::same)
        is JsonPrimitive -> if (e.isString) e.content else e.content.toDoubleOrNull() ?: e.content
    }

    @Test
    fun `what the phone says reads as the Mac's own words`() {
        val all = mapOf(
            "look" to ScreenTalk.FromPhone.See(ScreenTalk.Look(7, Area(1.5, 2.0, 300.0, 400.25), 640, 852)),
            "drew" to ScreenTalk.FromPhone.Drew(4_000_000_000),
            "whole" to ScreenTalk.FromPhone.Whole,
            "point" to ScreenTalk.FromPhone.Point(0, Spot(10.5, 20.0)),
            "button" to ScreenTalk.FromPhone.Press(ScreenTalk.Button.RIGHT, true),
            "scroll" to ScreenTalk.FromPhone.Scroll(Extent(-3.0, 12.0)),
            "type" to ScreenTalk.FromPhone.Type("a\"/ü\n"),
            "key" to ScreenTalk.FromPhone.Key("cmd+shift+s"),
            "agents" to ScreenTalk.FromPhone.Agents,
            "answer" to ScreenTalk.FromPhone.Answer(ID, ScreenTalk.Answer.ONCE),
            "always" to ScreenTalk.FromPhone.Answer(ID, ScreenTalk.Answer.ALWAYS),
            "no" to ScreenTalk.FromPhone.Answer(ID, ScreenTalk.Answer.NO),
            "stopAgents" to ScreenTalk.FromPhone.StopAgents,
            "takeOver" to ScreenTalk.FromPhone.TakeOver,
            "handBack" to ScreenTalk.FromPhone.HandBack,
        )
        assertEquals(said.keys, all.keys)
        for ((k, m) in all) assertEquals(same(Json.parseToJsonElement(said.text(k))), same(Json.parseToJsonElement(String(ScreenTalk.bytes(m)))))
    }

    @Test
    fun `what the Mac says is understood`() {
        assertEquals(ScreenTalk.Asking, ScreenTalk.message(heard.bytes("asking")))
        assertEquals(ScreenTalk.Pointer(5, Spot(1.25, 9.0)), ScreenTalk.message(heard.bytes("pointer")))
        assertEquals(ScreenTalk.Ended("Your Mac said no."), ScreenTalk.message(heard.bytes("ended")))
        assertEquals(listOf(ScreenTalk.Display(1, "Old", Extent(10.0, 20.0), 1.0)), (ScreenTalk.message(heard.bytes("old")) as ScreenTalk.Displays).all)
        val d = (ScreenTalk.message(heard.bytes("displays")) as ScreenTalk.Displays).all
        assertEquals(listOf(0L, 5L, 6L), d.map { it.id })
        assertEquals(ScreenTalk.Display(6, "Two", Extent(1920.0, 1080.0), 1.0, Spot(2560.0, 0.0), true), d[2])
    }

    @Test
    fun `what the Mac says about agents is understood`() {
        assertEquals(listOf(true), (ScreenTalk.message(heard.bytes("telling")) as ScreenTalk.Displays).all.map { it.tellsAgents })
        assertEquals(ScreenTalk.Agents(), ScreenTalk.message(heard.bytes("quiet")))
        val window = ScreenTalk.Display(ScreenTalk.AGENT_WINDOW, "Notes", Extent(800.0, 600.0), 2.0, Spot(10.0, 20.0), false)
        assertEquals(ScreenTalk.Agents(ScreenTalk.Agents.Work("ivy", "Notes"), ScreenTalk.Agents.Question(ID, "bob", "Mail", true), true, window), ScreenTalk.message(heard.bytes("agents")))
    }

    @Test
    fun `a picture is taken apart`() {
        val p = ScreenTalk.message(GuardVectors.talk.bytes("picture")) as ScreenTalk.Picture
        assertEquals(9L to 5L, p.number to p.display)
        assertEquals(Area(1.5, 2.25, 30.0, 40.0), p.rect)
        assertEquals(listOf(listOf<Byte>(1, 2), listOf<Byte>(3)), p.parameters.map { it.toList() })
        assertArrayEquals(byteArrayOf(9, 8, 7), p.data)
        assert(p.isWhole)
    }

    private fun refused(b: ByteArray) = assertThrows(GuardProblem::class.java) { ScreenTalk.message(b) }.text

    @Test
    fun `what is damaged or from another version says so`() {
        val damaged = "The picture is damaged."
        val update = "Update SmoothFlow here and on the Mac."
        val picture = GuardVectors.talk.bytes("picture")
        assertEquals(damaged, refused(ByteArray(0)))
        // Everything but the picture itself has to be there.
        for (n in 1 until picture.size - 3) assertEquals("$n bytes", damaged, refused(picture.copyOf(n)))
        assertEquals("a length beyond the end", damaged, refused(picture.copyOf().also { it[26] = 0x7F }))
        assertEquals("a negative length", damaged, refused(picture.copyOf().also { it[26] = 0xFF.toByte() }))
        assertEquals("a place that is no number", damaged, refused(picture.copyOf().also { it[9] = 0x7F; it[10] = 0xC0.toByte() }))
        assertEquals(update, refused(byteArrayOf(2, 0, 0)))
        for (s in listOf("", "{", "[]", "{}", "{\"new\":{}}", "{\"pointer\":{\"display\":1}}", "{\"pointer\":{\"display\":1,\"at\":[1]}}", "{\"pointer\":{\"display\":\"x\",\"at\":[1,2]}}", "{\"displays\":{\"_0\":[{\"id\":1}]}}", "{\"displays\":{\"_0\":7}}", "{\"ended\":{}}", "{\"agents\":{}}", "{\"agents\":{\"_0\":{}}}", "{\"agents\":{\"_0\":{\"isHeld\":\"x\"}}}", "{\"agents\":{\"_0\":{\"isHeld\":false,\"question\":{\"agent\":\"a\",\"app\":\"b\"}}}}")) {
            assertEquals(s, update, refused(byteArrayOf(0) + s.toByteArray()))
        }
    }

    @Test
    fun `the pointer stays on a display`() {
        val d = (ScreenTalk.message(heard.bytes("displays")) as ScreenTalk.Displays).all
        fun spot(e: JsonElement?) = e!!.jsonArray.let { Spot(it[0].jsonPrimitive.double, it[1].jsonPrimitive.double) }
        for (k in GuardVectors.talk["kept"]!!.jsonArray.map { it.jsonObject }) assertEquals(k.toString(), spot(k["to"]), ScreenTalk.kept(spot(k["from"]), k["display"]!!.jsonPrimitive.double.toLong(), d))
    }
}
