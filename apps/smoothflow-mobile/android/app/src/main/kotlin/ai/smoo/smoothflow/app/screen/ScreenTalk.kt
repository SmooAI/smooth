package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.obj
import ai.smoo.smoothflow.app.flow.str
import ai.smoo.smoothflow.app.guard.GuardProblem
import java.nio.BufferUnderflowException
import java.nio.ByteBuffer
import kotlin.math.hypot
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long

// The Mac's points: exact, and without Android's own classes, so that the tests need no phone.

data class Spot(val x: Double, val y: Double)

data class Extent(val width: Double, val height: Double) {
    companion object { val Zero = Extent(0.0, 0.0) }
}

data class Area(val x: Double, val y: Double, val width: Double, val height: Double) {
    val right get() = x + width
    val bottom get() = y + height
    val middle get() = Spot(x + width / 2, y + height / 2)

    operator fun contains(p: Spot) = p.x >= x && p.x < right && p.y >= y && p.y < bottom
}

/**
 * What the two say over a [ScreenLink.Channel], written the way the Mac's Swift writes and reads it
 * (`apps/smoothflow/Guard/Shared/ScreenTalk.swift`).
 */
object ScreenTalk {
    /** What the phone looks at, in the display's points from its top left. */
    data class Look(val display: Long, val rect: Area, /** The picture it wants for that, in pixels. */ val width: Int, val height: Int)

    enum class Button { LEFT, MIDDLE, RIGHT }

    enum class Answer {
        /** For an hour. */
        ONCE,

        /** Until SmoothFlow quits. */
        ALWAYS,
        NO,
    }

    sealed interface FromPhone {
        data class See(val look: Look) : FromPhone

        /** The last picture it drew. The Mac waits when it is too far behind. */
        data class Drew(val number: Long) : FromPhone

        /** It can't go on without a whole picture. */
        data object Whole : FromPhone

        /** The pointer goes there, dragging what a held button holds. */
        data class Point(val display: Long, val at: Spot) : FromPhone
        data class Press(val button: Button, val isDown: Boolean) : FromPhone

        /** In points, the way the fingers went. */
        data class Scroll(val by: Extent) : FromPhone
        data class Type(val text: String) : FromPhone

        /** Written like "cmd+shift+s", "return" or "down". */
        data class Key(val name: String) : FromPhone

        /**
         * Tell me about agents. Said now and then: it shows that this phone is still there. Only to a
         * Mac with [Display.tellsAgents], as the ones below.
         */
        data object Agents : FromPhone

        /** Counts only while that very question shows. */
        data class Answer(val question: String, val with: ScreenTalk.Answer) : FromPhone
        data object StopAgents : FromPhone
        data object TakeOver : FromPhone
        data object HandBack : FromPhone
    }

    data class Display(
        val id: Long,
        val name: String,
        val size: Extent,
        /** Pixels in a point. */
        val scale: Double,
        /** Its top left among all displays, whose own top left is zero. */
        val origin: Spot? = null,
        /** Whether the Mac may be used, not only seen. null from a Mac that can't yet. */
        val takesInput: Boolean? = null,
        /** Whether the Mac knows about agents here. Both sides give up on a word they don't know. */
        val tellsAgents: Boolean? = null,
    ) {
        val place get() = Area(origin?.x ?: 0.0, origin?.y ?: 0.0, size.width, size.height)
    }

    /** Stands for all displays together, arranged as they are on the Mac. */
    const val EVERYTHING = 0L

    /** Stands for the window an agent uses. It is only to look at. */
    const val AGENT_WINDOW = 0xFFFFFFFFL

    /** The nearest place the pointer can be: displays of different sizes leave corners without one. */
    fun kept(p: Spot, on: Long, all: List<Display>): Spot {
        val places = if (on == EVERYTHING) all.filter { it.id != EVERYTHING }.map { it.place } else all.filter { it.id == on }.map { Area(0.0, 0.0, it.size.width, it.size.height) }
        return places.map { r -> Spot(minOf(maxOf(p.x, r.x), r.right - 1), minOf(maxOf(p.y, r.y), r.bottom - 1)) }.minByOrNull { hypot(it.x - p.x, it.y - p.y) } ?: p
    }

    sealed interface FromMac

    /** The person at the Mac is being asked, with these digits. */
    data object Asking : FromMac
    data class Displays(val all: List<Display>) : FromMac
    data class Pointer(val display: Long, val at: Spot) : FromMac
    data class Ended(val why: String) : FromMac

    /** Agents that use the Mac: all of it, each time something changes. */
    data class Agents(
        val work: Work? = null,
        val question: Question? = null,
        /** Somebody took over, and agents wait. */
        val isHeld: Boolean = false,
        /** The agent's window, to be looked at like a display. */
        val window: Display? = null,
    ) : FromMac {
        data class Work(val agent: String, val app: String)

        /** [isSensitive]: this app may not be allowed for good. */
        data class Question(val id: String, val agent: String, val app: String, val isSensitive: Boolean)
    }

    class Picture(
        val number: Long,
        val display: Long,
        /** What it shows. The phone may have moved on meanwhile and draws it where it belongs. */
        val rect: Area,
        /** VPS, SPS and PPS, with a whole picture only. */
        val parameters: List<ByteArray>,
        /** HEVC, each unit with four bytes of length. */
        val data: ByteArray,
    ) : FromMac {
        val isWhole get() = parameters.isNotEmpty()
    }

    fun bytes(m: FromPhone): ByteArray {
        val said = when (m) {
            is FromPhone.See -> "look" to first(
                JsonObject(
                    mapOf(
                        "display" to JsonPrimitive(m.look.display),
                        "rect" to JsonArray(listOf(pair(m.look.rect.x, m.look.rect.y), pair(m.look.rect.width, m.look.rect.height))),
                        "width" to JsonPrimitive(m.look.width),
                        "height" to JsonPrimitive(m.look.height),
                    ),
                ),
            )
            is FromPhone.Drew -> "drew" to first(JsonPrimitive(m.number))
            FromPhone.Whole -> "whole" to JsonObject(emptyMap())
            is FromPhone.Point -> "point" to JsonObject(mapOf("display" to JsonPrimitive(m.display), "at" to pair(m.at.x, m.at.y)))
            is FromPhone.Press -> "button" to JsonObject(mapOf("_0" to JsonPrimitive(m.button.name.lowercase()), "isDown" to JsonPrimitive(m.isDown)))
            is FromPhone.Scroll -> "scroll" to first(pair(m.by.width, m.by.height))
            is FromPhone.Type -> "type" to first(JsonPrimitive(m.text))
            is FromPhone.Key -> "key" to first(JsonPrimitive(m.name))
            FromPhone.Agents -> "agents" to JsonObject(emptyMap())
            is FromPhone.Answer -> "answer" to JsonObject(mapOf("question" to JsonPrimitive(m.question), "with" to JsonPrimitive(m.with.name.lowercase())))
            FromPhone.StopAgents -> "stopAgents" to JsonObject(emptyMap())
            FromPhone.TakeOver -> "takeOver" to JsonObject(emptyMap())
            FromPhone.HandBack -> "handBack" to JsonObject(emptyMap())
        }
        return JsonObject(mapOf(said)).toString().toByteArray()
    }

    private fun first(v: JsonElement) = JsonObject(mapOf("_0" to v))
    private fun pair(a: Double, b: Double) = JsonArray(listOf(JsonPrimitive(a), JsonPrimitive(b)))

    /** The first byte says which kind it is. */
    fun message(data: ByteArray): FromMac = when (data.firstOrNull()?.toInt()) {
        0 -> try {
            said(Json.parseToJsonElement(String(data, 1, data.size - 1)).jsonObject)
        } catch (e: IllegalArgumentException) {
            throw GuardProblem(UPDATE)
        }
        1 -> try {
            picture(ByteBuffer.wrap(data, 1, data.size - 1))
        } catch (_: BufferUnderflowException) {
            throw GuardProblem(DAMAGED)
        }
        null -> throw GuardProblem(DAMAGED)
        else -> throw GuardProblem(UPDATE)
    }

    private fun said(m: JsonObject): FromMac {
        m.obj("displays")?.let { d -> return Displays(d.getValue("_0").jsonArray.map { display(it.jsonObject) }) }
        m.obj("pointer")?.let { return Pointer(it.need("display").long, spot(it.getValue("at"))) }
        m.obj("ended")?.let { return Ended(it.str("_0") ?: throw GuardProblem(UPDATE)) }
        if (m.obj("asking") != null) return Asking
        m.obj("agents")?.let { return agents(it.obj("_0") ?: throw GuardProblem(UPDATE)) }
        throw GuardProblem(UPDATE)
    }

    private fun agents(a: JsonObject) = Agents(
        a.obj("work")?.let { Agents.Work(it.need("agent").content, it.need("app").content) },
        a.obj("question")?.let { Agents.Question(it.need("id").content, it.need("agent").content, it.need("app").content, it.flag("isSensitive")) },
        a.flag("isHeld"),
        a.obj("window")?.let(::display),
    )

    private fun display(d: JsonObject) = Display(
        d.need("id").long,
        d.need("name").content,
        spot(d.getValue("size")).let { Extent(it.x, it.y) },
        d.need("scale").double,
        d["origin"]?.takeIf { it is JsonArray }?.let(::spot),
        (d["takesInput"] as? JsonPrimitive)?.booleanOrNull,
        (d["tellsAgents"] as? JsonPrimitive)?.booleanOrNull,
    )

    private fun JsonObject.need(key: String) = this[key]?.jsonPrimitive ?: throw GuardProblem(UPDATE)
    private fun JsonObject.flag(key: String) = need(key).booleanOrNull ?: throw GuardProblem(UPDATE)
    private fun JsonObject.getValue(key: String) = this[key] ?: throw GuardProblem(UPDATE)
    private fun spot(e: JsonElement): Spot = e.jsonArray.let { a ->
        if (a.size != 2) throw GuardProblem(UPDATE)
        Spot(a[0].jsonPrimitive.double, a[1].jsonPrimitive.double)
    }

    private fun picture(b: ByteBuffer): Picture {
        fun number() = b.int.toLong() and 0xFFFFFFFFL
        fun size() = b.float.toDouble().also { if (!it.isFinite()) throw GuardProblem(DAMAGED) }
        fun take(n: Long): ByteArray {
            if (n > b.remaining()) throw GuardProblem(DAMAGED)
            return ByteArray(n.toInt()).also(b::get)
        }
        val number = number()
        val display = number()
        val rect = Area(size(), size(), size(), size())
        val count = b.get().toInt() and 0xFF
        val parameters = List(count) { take(number()) }
        return Picture(number, display, rect, parameters, take(b.remaining().toLong()))
    }

    private const val UPDATE = "Update SmoothFlow here and on the Mac."
    private const val DAMAGED = "The picture is damaged."
}
