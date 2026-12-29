package ai.smoo.smoothflow.app.screen

import kotlin.math.abs
import kotlin.math.hypot

/**
 * What fingers on the Mac's screen mean. On a Mac that can be used they are its trackpad: one moves
 * the pointer, a tap clicks, holding drags, two scroll, zoom, or click right. On one that can only
 * be seen they move the picture. In points; the time in seconds.
 */
class Fingers(private val screen: MacScreen, private val onHold: () -> Unit = {}) {
    data class Finger(val id: Long, val at: Spot)

    private enum class Doing { WAITING, MOVING, HOLDING, SCROLLING, ZOOMING, NOTHING }

    var isPinching = false
        private set
    private var doing = Doing.WAITING
    private var down: List<Finger> = emptyList()
    private var most = 0
    private var since = 0.0
    private var start = Spot(0.0, 0.0)

    /** Two fingers: how far apart they were, and the zoom then. */
    private var apart = 0.0
    private var zoomBefore = 1.0
    private var middle = Spot(0.0, 0.0)

    /** Where and when, of the last moment: how fast it went. */
    private val trail = ArrayDeque<Pair<Double, Spot>>()
    private var lastTap: Pair<Double, Spot>? = null

    /** The fingers that are on the glass now. */
    fun at(now: Double, fingers: List<Finger>) {
        val before = down
        down = fingers
        when {
            before.isEmpty() && fingers.isEmpty() -> return
            before.isEmpty() -> begin(now, fingers)
            fingers.isEmpty() -> finish(now)
            before.map { it.id }.toSet() != fingers.map { it.id }.toSet() -> changed(now, before, fingers)
            fingers.size == 1 -> one(now, before[0].at, fingers[0].at)
            fingers.size == 2 -> two(now, fingers)
        }
    }

    /** Time passes also while nothing moves. */
    fun tick(now: Double) {
        if (doing == Doing.WAITING && down.size == 1 && most == 1 && now - since >= HOLD && screen.isUsable) hold()
    }

    /** Somebody else took them over: nothing stays pressed. */
    fun cancel() {
        if (doing == Doing.HOLDING) screen.press(ScreenTalk.Button.LEFT, false)
        reset()
    }

    private fun reset() {
        down = emptyList()
        most = 0
        doing = Doing.WAITING
        isPinching = false
        trail.clear()
    }

    private fun begin(now: Double, fingers: List<Finger>) {
        since = now
        most = 0
        doing = Doing.WAITING
        trail.clear()
        start = fingers[0].at
        most = fingers.size
        if (fingers.size == 2) pair(fingers)
    }

    private fun changed(now: Double, before: List<Finger>, fingers: List<Finger>) {
        most = maxOf(most, fingers.size)
        if (doing == Doing.HOLDING) {
            // The one that holds left, or another came: it is let go where it is.
            screen.press(ScreenTalk.Button.LEFT, false)
            doing = Doing.NOTHING
            return
        }
        if (fingers.size > before.size && fingers.size == 2) {
            if (doing == Doing.MOVING) since = -HOLD
            doing = Doing.WAITING
            trail.clear()
            pair(fingers)
            return
        }
        // One of two left: the other says nothing more, or the pointer would jump at the end.
        if (doing == Doing.SCROLLING) fling(now)
        isPinching = false
        if (doing != Doing.WAITING || fingers.size > 2) doing = Doing.NOTHING
    }

    private fun pair(fingers: List<Finger>) {
        apart = distance(fingers)
        middle = middle(fingers)
        start = middle
        zoomBefore = screen.window?.zoom ?: 1.0
    }

    private fun distance(f: List<Finger>) = hypot(f[0].at.x - f[1].at.x, f[0].at.y - f[1].at.y).coerceAtLeast(1.0)
    private fun middle(f: List<Finger>) = Spot((f[0].at.x + f[1].at.x) / 2, (f[0].at.y + f[1].at.y) / 2)

    private fun one(now: Double, from: Spot, to: Spot) {
        if (most > 1 || doing == Doing.NOTHING) return
        val (dx, dy) = to.x - from.x to to.y - from.y
        note(now, to)
        when (doing) {
            Doing.HOLDING -> screen.move(dx, dy, 0.0)
            Doing.WAITING -> {
                // It rested until now, even when the phone was too busy to notice.
                if (now - since >= HOLD && screen.isUsable) {
                    hold()
                    return screen.move(to.x - start.x, to.y - start.y, 0.0)
                }
                if (hypot(to.x - start.x, to.y - start.y) < SLOP) return
                doing = Doing.MOVING
                drag(to.x - start.x, to.y - start.y)
            }
            else -> drag(dx, dy)
        }
    }

    private fun drag(dx: Double, dy: Double) {
        if (dx == 0.0 && dy == 0.0) return
        if (screen.isUsable) return screen.move(dx, dy, speed().let { hypot(it.width, it.height) })
        screen.follows = false
        screen.window = screen.window?.drag(dx, dy)
    }

    private fun hold() {
        doing = Doing.HOLDING
        onHold()
        screen.press(ScreenTalk.Button.LEFT, true)
    }

    private fun two(now: Double, fingers: List<Finger>) {
        if (doing == Doing.NOTHING) return
        val m = middle(fingers)
        val scale = distance(fingers) / apart
        val (dx, dy) = m.x - middle.x to m.y - middle.y
        note(now, m)
        if (!screen.isUsable) {
            // The picture goes with both, as a photo does.
            if (doing == Doing.WAITING && abs(scale - 1) < PINCH && hypot(m.x - start.x, m.y - start.y) < SLOP) return
            doing = Doing.ZOOMING
            isPinching = true
            screen.window = screen.window?.drag(dx, dy)?.pinch(zoomBefore * scale, m)
            middle = m
            return
        }
        if (doing == Doing.WAITING) {
            // Either scroll or zoom, whichever they start with.
            if (abs(scale - 1) > PINCH && abs(distance(fingers) - apart) > SLOP) doing = Doing.ZOOMING else if (hypot(m.x - start.x, m.y - start.y) > SLOP) doing = Doing.SCROLLING
        }
        when (doing) {
            Doing.SCROLLING -> {
                screen.scroll(dx, dy)
                middle = m
            }
            Doing.ZOOMING -> {
                isPinching = true
                // Around the pointer, which stays in the middle.
                screen.window = screen.window?.let { w -> w.pinch(zoomBefore * scale, screen.pointer?.let(w::inView) ?: m) }
            }
            else -> Unit
        }
    }

    private fun finish(now: Double) {
        val at = start
        when {
            doing == Doing.HOLDING -> screen.press(ScreenTalk.Button.LEFT, false)
            doing == Doing.SCROLLING -> fling(now)
            doing == Doing.WAITING && now - since < HOLD -> tapped(now, at)
        }
        reset()
    }

    private fun tapped(now: Double, at: Spot) {
        if (screen.isUsable) {
            // Two taps are two clicks.
            if (most == 1) screen.click() else if (most == 2) screen.click(ScreenTalk.Button.RIGHT)
            return
        }
        if (most != 1) return
        val before = lastTap
        if (before == null || now - before.first > TWICE || hypot(at.x - before.second.x, at.y - before.second.y) > 40) {
            lastTap = now to at
            return
        }
        lastTap = null
        // All of it, and back to reading size there.
        screen.window = screen.window?.let { w -> w.pinch(if (w.zoom > w.whole * 1.05) w.whole else maxOf(1.0, w.whole * 2), at) }
    }

    private fun note(now: Double, at: Spot) {
        trail += now to at
        while (trail.size > 2 && now - trail.first().first > 0.1) trail.removeFirst()
    }

    /** In points a second, over the last tenth of one. */
    private fun speed(): Extent {
        if (trail.size < 2) return Extent.Zero
        val (from, to) = trail.first() to trail.last()
        val t = to.first - from.first
        return if (t <= 0) Extent.Zero else Extent((to.second.x - from.second.x) / t, (to.second.y - from.second.y) / t)
    }

    private fun fling(now: Double) {
        // Resting before they leave ends it.
        if (now - (trail.lastOrNull()?.first ?: 0.0) < 0.1) speed().let { screen.fling(it.width, it.height) }
        trail.clear()
    }

    private companion object {
        const val HOLD = 0.4
        const val TWICE = 0.35
        const val SLOP = 8.0
        const val PINCH = 0.06
    }
}
