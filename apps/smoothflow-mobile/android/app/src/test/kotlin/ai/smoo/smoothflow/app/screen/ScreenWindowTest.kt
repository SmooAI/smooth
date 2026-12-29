package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.guard.GuardVectors
import ai.smoo.smoothflow.app.guard.text
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Test

class ScreenWindowTest {
    private fun numbers(e: JsonElement?) = e!!.jsonArray.map { it.jsonPrimitive.double }

    @Test
    fun `it moves as the iPhone's does`() {
        var w = ScreenWindow(Extent(4480.0, 1440.0), Extent(390.0, 700.0))
        GuardVectors.window.jsonArray.map { it.jsonObject }.forEachIndexed { i, step ->
            val a = numbers(step["with"])
            w = when (val what = step.text("do")) {
                "start" -> w
                "pinch" -> w.pinch(a[0], Spot(a[1], a[2]))
                "drag" -> w.drag(a[0], a[1])
                "follow" -> w.jump(w.following(Spot(a[0], a[1])))
                "glide" -> w.glide(w.holding(Spot(a[0], a[1])), a[2])
                "show" -> w.show(Area(a[0], a[1], a[2], a[3]))
                else -> error(what)
            }
            val look = w.look(3, 3.0)
            assertEquals("zoom $i", step["zoom"]!!.jsonPrimitive.double, w.zoom, 1e-9)
            val got = listOf(w.center.x, w.center.y, look.rect.x, look.rect.y, look.rect.width, look.rect.height)
            (numbers(step["center"]) + numbers(step["look"])).zip(got) { want, has -> assertEquals("step $i", want, has, 1e-6) }
            assertEquals("step $i", numbers(step["size"]), listOf(look.width.toDouble(), look.height.toDouble()))
        }
    }

    @Test
    fun `there and back is the same place`() {
        val w = ScreenWindow(Extent(1000.0, 1000.0), Extent(300.0, 500.0), 2.0, Spot(400.0, 500.0))
        assertEquals(Spot(420.0, 380.0), w.onMac(w.inView(Spot(420.0, 380.0))))
    }
}
