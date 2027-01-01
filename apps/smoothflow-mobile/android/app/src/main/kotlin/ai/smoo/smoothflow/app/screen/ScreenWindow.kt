package ai.smoo.smoothflow.app.screen

import kotlin.math.exp
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min

/**
 * The part of a display a phone shows, and how it follows the pointer. Twin of the Swift
 * `ScreenWindow`, step for step; a change makes a new one.
 */
data class ScreenWindow private constructor(
    /** The display and the phone's view, in points. */
    val display: Extent,
    val view: Extent,
    /** Phone points for one of the Mac's. */
    val zoom: Double,
    /** The Mac's point in the middle of the view. */
    val center: Spot,
) {
    /** All of the display at once. */
    val whole get() = whole(display, view)

    val rect: Area
        get() = Extent(view.width / zoom, view.height / zoom).let { Area(center.x - it.width / 2, center.y - it.height / 2, it.width, it.height) }

    fun inView(p: Spot) = Spot((p.x - rect.x) * zoom, (p.y - rect.y) * zoom)
    fun onMac(p: Spot) = Spot(rect.x + p.x / zoom, rect.y + p.y / zoom)

    /** The place under the fingers stays there. */
    fun pinch(to: Double, around: Spot): ScreenWindow {
        val before = onMac(around)
        val zoomed = copy(zoom = min(max(to, whole), MOST))
        val after = zoomed.onMac(around)
        return zoomed.at(center.x + before.x - after.x, center.y + before.y - after.y)
    }

    fun drag(dx: Double, dy: Double) = at(center.x - dx / zoom, center.y - dy / zoom)

    /**
     * Where it has to go so that the pointer is comfortably in view. Nowhere while the pointer moves
     * in the middle: following every move would make reading impossible.
     */
    fun following(p: Spot): Spot {
        val r = rect
        val (left, right) = r.x + r.width * CALM / 2 to r.right - r.width * CALM / 2
        val (top, bottom) = r.y + r.height * CALM / 2 to r.bottom - r.height * CALM / 2
        return at(center.x + if (p.x < left) p.x - left else max(0.0, p.x - right), center.y + if (p.y < top) p.y - top else max(0.0, p.y - bottom)).center
    }

    /** With the pointer in the middle, as far as the display goes. */
    fun holding(p: Spot): Spot = at(p.x, p.y).center

    /** There at once. */
    fun jump(to: Spot) = at(to.x, to.y)

    /** All of a part of the display, as large as it goes. */
    fun show(r: Area) = copy(zoom = min(max(min(view.width / max(r.width, 1.0), view.height / max(r.height, 1.0)), whole), MOST)).at(r.x + r.width / 2, r.y + r.height / 2)

    /** One frame of the way there, the same speed at any frame rate. */
    fun glide(to: Spot, seconds: Double): ScreenWindow {
        val k = 1 - exp(-12 * min(max(seconds, 0.0), 0.1))
        val next = Spot(center.x + (to.x - center.x) * k, center.y + (to.y - center.y) * k)
        return if (hypot(to.x - next.x, to.y - next.y) * zoom < 0.5) at(to.x, to.y) else at(next.x, next.y)
    }

    /** What to ask the Mac for: some more around it, so that moving shows no gap. */
    fun look(id: Long, pixels: Double, around: Double = 0.25): ScreenTalk.Look {
        // Moved inside, not cut off: another size would start the video over.
        val r = rect
        val w = min(r.width * (1 + 2 * around), display.width)
        val h = min(r.height * (1 + 2 * around), display.height)
        val x = min(max(r.x + r.width / 2 - w / 2, 0.0), display.width - w)
        val y = min(max(r.y + r.height / 2 - h / 2, 0.0), display.height - h)
        return ScreenTalk.Look(id, Area(x, y, w, h), (w * zoom * pixels).toInt(), (h * zoom * pixels).toInt())
    }

    private fun at(x: Double, y: Double): ScreenWindow {
        fun kept(c: Double, seen: Double, all: Double) = if (seen >= all) all / 2 else min(max(c, seen / 2), all - seen / 2)
        return copy(center = Spot(kept(x, view.width / zoom, display.width), kept(y, view.height / zoom, display.height)))
    }

    companion object {
        const val MOST = 4.0
        private const val CALM = 0.3

        private fun whole(display: Extent, view: Extent) = min(view.width / max(display.width, 1.0), view.height / max(display.height, 1.0))

        operator fun invoke(display: Extent, view: Extent, zoom: Double? = null, center: Spot? = null): ScreenWindow {
            val whole = whole(display, view)
            val c = center ?: Spot(display.width / 2, display.height / 2)
            return ScreenWindow(display, view, min(max(zoom ?: max(1.0, whole), whole), MOST), c).at(c.x, c.y)
        }
    }
}
