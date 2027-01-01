package ai.smoo.smoothflow.app.screen

import ai.smoo.smoothflow.app.flow.FlowE2E
import ai.smoo.smoothflow.app.flow.MacSocket
import ai.smoo.smoothflow.app.flow.NotConnected
import ai.smoo.smoothflow.app.flow.Refusal
import ai.smoo.smoothflow.app.guard.FaceKey
import ai.smoo.smoothflow.app.guard.FaceProblem
import ai.smoo.smoothflow.app.guard.GuardProblem
import ai.smoo.smoothflow.app.store.SavedText
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.truncate
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import okhttp3.WebSocket

/** Draws what the Mac sends; [ScreenDecoder] on a phone. */
interface PictureTaker {
    fun take(p: ScreenTalk.Picture)
    fun release()
}

/**
 * The Mac's screen on this phone (SMOODEV-4327): one connection, from the finger until it is closed.
 * Used from [scope]'s one thread, the main one. Twin of the iPhone's `MacScreen`.
 */
class MacScreen(
    private val scope: CoroutineScope,
    private val phone: String,
    private val mac: String,
    private val name: String,
    val face: FaceKey,
    private val saved: SavedText,
    private val decoder: (onShown: (Shown) -> Unit, onLost: () -> Unit, onBroken: () -> Unit) -> PictureTaker = { s, l, b -> ScreenDecoder(s, l, b) },
    private val sockets: WebSocket.Factory = MacSocket.shared,
    /** A fresh address for one connection. */
    private val address: suspend () -> String,
) {
    sealed interface State {
        data object Connecting : State

        /** The Mac shows the same digits and somebody there has to allow it. */
        data class Compare(val digits: String) : State
        data object Live : State
        data class Over(val why: String, /** It may be set up anew: the old one can be forgotten. */ val isOtherMac: Boolean = false) : State
    }

    /** A picture that is ready to be drawn. */
    data class Shown(val number: Long, val display: Long, val rect: Area)

    var state by mutableStateOf<State>(State.Connecting)
        private set
    var displays by mutableStateOf<List<ScreenTalk.Display>>(emptyList())
        private set
    var display by mutableStateOf<ScreenTalk.Display?>(null)
        private set

    /** Follows the Mac's pointer until the person moves the picture themselves. */
    var follows by mutableStateOf(true)
    var seesAll by mutableStateOf(false)
        private set

    /** What draws the pictures of this connection. */
    var pictures by mutableStateOf<PictureTaker?>(null)
        private set
    var pointer: Spot? = null
        private set

    /** Whether fingers move the Mac's pointer. Otherwise they move the picture. */
    val isUsable get() = display?.takesInput == true

    /** Agents that use the Mac. null from one that doesn't tell. */
    var agents by mutableStateOf<ScreenTalk.Agents?>(null)
        private set

    /** The agent's own window is shown, not the screen. */
    val isWatching get() = display?.id == ScreenTalk.AGENT_WINDOW

    /** Opened to see the agent: goes to its window as soon as there is one. */
    var goesToAgent = false

    /** Said here, until the Mac does it. */
    private var isTakingOver = false
    private var isHandingBack = false

    /** When the Mac last heard that this phone wants to know about agents. */
    private var listenedAt = 0.0

    /** Where the Mac last had it. */
    private var reported: Spot? = null

    /** Moved here and not told yet. */
    private var isMoved = false

    /** Until then the fingers know better than the Mac, whose word is older. */
    private var ownUntil = 0.0
    private var gliding = Extent.Zero
    private var unscrolled = Extent.Zero

    /** What goes to the Mac, for the tests. */
    var onSay: ((ScreenTalk.FromPhone) -> Unit)? = null
    var window: ScreenWindow? = null
        set(value) {
            field = value
            seesAll = value != null && value.zoom <= value.whole * 1.05
        }

    /** The phone's view, in points. */
    private var view = Extent.Zero
    private var line: ScreenLine? = null
    private var running: Job? = null

    /** Closed only because the person left the app. */
    private var isAway = false
    private var asked: ScreenTalk.Look? = null
    private var askedAt = 0.0

    fun open() {
        close()
        isAway = false
        state = State.Connecting
        displays = emptyList()
        display = null
        window = null
        pointer = null
        asked = null
        reported = null
        isMoved = false
        ownUntil = 0.0
        gliding = Extent.Zero
        unscrolled = Extent.Zero
        agents = null
        isTakingOver = false
        isHandingBack = false
        listenedAt = 0.0
        // Not started before it is known as the one that runs: it may begin, and even end, at once.
        val here = scope.launch(start = CoroutineStart.LAZY) {
            try {
                run()
            } catch (e: Exception) {
                // Also a cancelled one: when the connection ends, so does whoever waits for an answer.
                currentCoroutineContext().ensureActive()
                end(said(e), isOtherMac = (e as? GuardProblem)?.isOtherMac == true)
            }
        }
        running = here
        here.start()
    }

    fun close() {
        running?.cancel()
        running = null
        line?.hangUp()
        line = null
        pictures?.release()
        pictures = null
    }

    private fun end(why: String, isOtherMac: Boolean = false) {
        if (running == null) return
        state = State.Over(why, isOtherMac)
        close()
    }

    /** Android cuts the connection soon after; better to say so than to show an old picture. */
    fun left() {
        if (running == null) return
        // The digits stay for a look back: the person may be on their way to the Mac's question.
        if (state is State.Compare) {
            close()
        } else {
            goesToAgent = goesToAgent || isWatching
            end("Closed while you were in another app.")
        }
        isAway = true
    }

    fun back() { if (isAway) open() }

    private suspend fun run() {
        val all = read().toMutableMap()
        val known = all[mac]
        val line = ScreenLine(address(), sockets)
        this.line = line
        val own = known?.let { FaceKey.Made(checkNotNull(FlowE2E.unb64(it.blob)), checkNotNull(FlowE2E.unb64(it.key))) } ?: face.make()
        suspend fun keep(k: KnownMac?) {
            if (k == null) all.remove(mac) else all[mac] = k
            write(all)
        }
        try {
            val met = try {
                line.meet(phone, name, known, own, face)
            } catch (_: OtherMac) {
                keep(null)
                throw FaceProblem.Said("Your Mac didn't answer as before. Connect again and compare the numbers.")
            } catch (_: FaceProblem.Changed) {
                // The chip threw the key away: from here on this is a new phone to the Mac.
                keep(null)
                throw FaceProblem.Said("The fingerprints or faces on this phone were changed. Connect again; your Mac will ask once more.")
            }
            currentCoroutineContext().ensureActive()
            line.seal(met.channel)
            val here = currentCoroutineContext()[Job]
            fun ifStill(what: () -> Unit) { scope.launch { if (running === here) what() } }
            val pictures = decoder({ s -> ifStill { show(s) } }, { line.say(ScreenTalk.FromPhone.Whole) }, { ifStill { end("This phone can't show your Mac's picture.") } })
            this.pictures = pictures
            line.say(ScreenTalk.FromPhone.Whole)
            var isCompared = known != null
            while (true) {
                val m = line.hear() ?: throw GuardProblem(LOST)
                when (m) {
                    ScreenTalk.Asking -> {
                        isCompared = true
                        // Before the digits show: with them the person may leave for the Mac.
                        keep(met.known.copy(isAsked = true))
                        state = State.Compare(met.digits)
                    }
                    is ScreenTalk.Displays -> {
                        // Somebody in between would like to skip it, and be typed to.
                        if (!isCompared) throw GuardProblem("Your Mac didn't ask about this phone. Connect again and compare the numbers.")
                        keep(met.known)
                        began(m.all)
                    }
                    is ScreenTalk.Pointer -> moved(m.display, m.at)
                    is ScreenTalk.Agents -> heard(m)
                    is ScreenTalk.Ended -> {
                        if (all[mac]?.isAsked == true) keep(null)
                        throw GuardProblem(m.why)
                    }
                    is ScreenTalk.Picture -> pictures.take(m)
                }
            }
        } finally {
            line.hangUp()
            // A key that no Mac will ever ask for.
            if (all[mac]?.blob != FlowE2E.b64(own.blob)) scope.launch { face.forget(own.blob) }
        }
    }

    // Looking

    fun began(d: List<ScreenTalk.Display>) {
        displays = d
        state = State.Live
        (d.firstOrNull { it.id == display?.id } ?: d.firstOrNull())?.let(::choose)
        // Not to an older Mac: it gives up on a word it doesn't know.
        if (tellsAgents) say(ScreenTalk.FromPhone.Agents)
    }

    private val tellsAgents get() = displays.any { it.tellsAgents == true }

    fun choose(d: ScreenTalk.Display) {
        if (d == display) return
        val before = if (display?.id == d.id) window else null
        display = d
        reported = null
        isMoved = false
        if (d.id == ScreenTalk.AGENT_WINDOW) {
            // All of it at first. When it grows on the Mac, who saw all of it still does.
            val zoom = before?.let { if (it.zoom <= it.whole * 1.01) 0.0 else it.zoom } ?: 0.0
            pointer = null
            window = if (view.width > 0) ScreenWindow(d.size, view, zoom, before?.center) else null
        } else {
            window = if (view.width > 0) ScreenWindow(d.size, view, center = pointer) else null
        }
        asked = null
    }

    // Agents

    fun heard(a: ScreenTalk.Agents) {
        val wasHeld = agents?.isHeld == true
        agents = a
        if (a.isHeld) {
            if (goesToAgent || !wasHeld && (isTakingOver || isWatching)) goToDisplay(a.window)
            isTakingOver = false
            goesToAgent = false
        } else if (a.window != null) {
            if (goesToAgent || isHandingBack || isWatching) choose(a.window)
            goesToAgent = false
            isHandingBack = false
        } else if (isWatching) {
            goToDisplay(null)
        }
    }

    /** The agent's own window, or back to the whole screen. */
    fun watch(isOn: Boolean) { if (isOn) agents?.window?.let(::choose) else goToDisplay(null) }

    fun takeOver() {
        isTakingOver = true
        isHandingBack = false
        say(ScreenTalk.FromPhone.TakeOver)
    }

    /** Whoever gives it back wants to see what comes of it. */
    fun handBack() {
        isHandingBack = true
        say(ScreenTalk.FromPhone.HandBack)
    }

    fun stopAgents() {
        goesToAgent = false
        isHandingBack = false
        say(ScreenTalk.FromPhone.StopAgents)
    }

    fun answer(q: ScreenTalk.Agents.Question, a: ScreenTalk.Answer) {
        if (q.isSensitive && a == ScreenTalk.Answer.ALWAYS) return
        say(ScreenTalk.FromPhone.Answer(q.id, a))
    }

    /** The display the window is on, with the pointer in the middle of it, where fingers count. */
    private fun goToDisplay(w: ScreenTalk.Display?) {
        if (w == null) {
            if (isWatching) displays.firstOrNull()?.let(::choose)
            return
        }
        val at = w.place.middle
        val d = displays.firstOrNull { it.id != ScreenTalk.EVERYTHING && at in it.place } ?: displays.firstOrNull() ?: return
        val r = w.place.run { copy(x = x - d.place.x, y = y - d.place.y) }
        choose(d)
        window = window?.show(r)
        if (isUsable) {
            pointer = ScreenTalk.kept(r.middle, d.id, displays)
            isMoved = true
        } else {
            follows = false
        }
    }

    fun resized(to: Extent) {
        if (to == view || to.width <= 0 || to.height <= 0) return
        // The keyboard takes some of the height; only turning the phone changes the width.
        val isTurned = view.width != to.width
        view = to
        val display = display ?: return
        // Turned: who saw all of it still does.
        val sawAll = isTurned && window?.let { it.zoom <= it.whole * 1.01 } == true
        window = ScreenWindow(display.size, to, if (sawAll) 0.0 else window?.zoom, window?.center ?: pointer)
    }

    /** All of it, or back to reading size at the pointer. */
    fun zoomOut(isOut: Boolean) {
        val w = window ?: return
        window = w.pinch(if (isOut) w.whole else max(1.0, w.whole * 2), pointer?.let(w::inView) ?: Spot(view.width / 2, view.height / 2))
    }

    fun moved(id: Long, at: Spot) {
        // From before the Mac knew.
        if (isWatching) return
        if (id != display?.id) {
            // Said before the Mac knew what is looked at.
            if (display?.id == ScreenTalk.EVERYTHING) return
            val d = displays.firstOrNull { it.id == id }
            pointer = if (follows && d != null) at else null
            if (follows && d != null) choose(d)
            return
        }
        reported = at
        if (!isMoved && ownUntil == 0.0) pointer = at
    }

    // Using

    /** Like on a trackpad: a quick finger goes further. [speed] in points a second. */
    fun move(dx: Double, dy: Double, speed: Double) {
        val display = display ?: return
        val w = window ?: return
        val k = (1 + min(max(speed - 150, 0.0) / 700, 1.5)) / w.zoom
        val from = pointer ?: w.center
        pointer = ScreenTalk.kept(Spot(from.x + dx * k, from.y + dy * k), display.id, displays)
        isMoved = true
    }

    /** Where the pointer is here is where it has to be there. */
    private fun tellPointer(isAsked: Boolean = false) {
        val display = display ?: return
        if (!isUsable || !(isMoved || isAsked)) return
        val at = pointer ?: window?.center ?: Spot(0.0, 0.0)
        pointer = at
        isMoved = false
        say(ScreenTalk.FromPhone.Point(display.id, at))
    }

    fun press(b: ScreenTalk.Button, isDown: Boolean) {
        if (!isUsable) return
        tellPointer(isAsked = isDown)
        say(ScreenTalk.FromPhone.Press(b, isDown))
    }

    fun click(b: ScreenTalk.Button = ScreenTalk.Button.LEFT) {
        press(b, true)
        press(b, false)
    }

    fun scroll(dx: Double, dy: Double) {
        gliding = Extent.Zero
        unscrolled = Extent(unscrolled.width + dx, unscrolled.height + dy)
    }

    /** It goes on for a moment, as everywhere on a phone. */
    fun fling(dx: Double, dy: Double) { gliding = if (hypot(dx, dy) > 250) Extent(dx, dy) else Extent.Zero }

    fun type(s: String) { if (isUsable && s.isNotEmpty()) say(ScreenTalk.FromPhone.Type(s)) }
    fun key(s: String) { if (isUsable) say(ScreenTalk.FromPhone.Key(s)) }

    private fun say(m: ScreenTalk.FromPhone) {
        line?.say(m)
        onSay?.invoke(m)
    }

    private fun use(seconds: Double, now: Double) {
        if (isMoved) ownUntil = now + 0.8
        tellPointer()
        if (ownUntil > 0 && now > ownUntil) {
            ownUntil = 0.0
            reported?.let { pointer = it }
        }
        if (gliding != Extent.Zero) {
            unscrolled = Extent(unscrolled.width + gliding.width * seconds, unscrolled.height + gliding.height * seconds)
            val k = exp(-3.5 * seconds)
            gliding = Extent(gliding.width * k, gliding.height * k)
            if (hypot(gliding.width, gliding.height) < 20) gliding = Extent.Zero
        }
        // The Mac takes whole points; the rest waits for the next frame.
        val whole = Extent(truncate(unscrolled.width) + 0.0, truncate(unscrolled.height) + 0.0)
        if (abs(whole.width) + abs(whole.height) > 0) {
            unscrolled = Extent(unscrolled.width - whole.width, unscrolled.height - whole.height)
            say(ScreenTalk.FromPhone.Scroll(whole))
        }
    }

    /** Once for every frame the phone draws. [scale]: the phone's pixels in a point. */
    fun tick(seconds: Double, now: Double, scale: Double, isPinching: Boolean) {
        val display = display ?: return
        if (state != State.Live) return
        val before = window ?: return
        // So that the Mac can tell a phone that only looks from one that is gone.
        if (tellsAgents && now - listenedAt > 20) {
            if (listenedAt > 0) say(ScreenTalk.FromPhone.Agents)
            listenedAt = now
        }
        // Before the pointer: the Mac takes none while it thinks this phone only looks at a window.
        if (asked == null) look(before.look(display.id, scale), now)
        if (isUsable) {
            use(seconds, now)
            pointer?.let { p ->
                // Its picture moves under the pointer, as fast as the finger.
                window = window?.let { w -> w.holding(p).let { to -> if (ownUntil > now) w.jump(to) else w.glide(to, seconds) } }
            }
        } else if (follows) {
            pointer?.let { p -> window = window?.let { it.glide(it.following(p), seconds) } }
        }
        val look = window?.look(display.id, scale) ?: return
        // Every size starts the video over, so not at every step of a pinch.
        if (look == asked || now - askedAt <= (if (isPinching) 0.25 else 0.04)) return
        look(look, now)
    }

    private fun look(l: ScreenTalk.Look, now: Double) {
        asked = l
        askedAt = now
        say(ScreenTalk.FromPhone.See(l))
    }

    /** Said for one that comes too late as well: the Mac counts them. */
    fun show(s: Shown) = say(ScreenTalk.FromPhone.Drew(s.number))

    // What is kept

    private suspend fun read(): Map<String, KnownMac> = read(saved)

    /** The next one that answers is new here, and asks for the numbers to be compared. */
    suspend fun forget() = forget(mac, saved, face)

    private suspend fun write(all: Map<String, KnownMac>) = saved.write(Json.encodeToString(all))

    private fun said(e: Exception): String = when (e) {
        is FaceProblem.Said -> e.text
        is FaceProblem.Cancelled -> "${face.name.replaceFirstChar(Char::uppercase)} is needed to see your Mac's screen."
        is Refusal -> e.message.orEmpty()
        is GuardProblem -> e.text
        is NotConnected -> "This phone isn't connected to your Mac right now."
        else -> LOST
    }

    companion object {
        private const val LOST = "The connection to your Mac was lost."

        private suspend fun read(saved: SavedText): Map<String, KnownMac> {
            val text = try {
                saved.read()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                throw FaceProblem.Said("This phone can't read what it keeps for your Mac right now. Try again.")
            }
            return text?.let { runCatching { Json.decodeFromString<Map<String, KnownMac>>(it) }.getOrNull() }.orEmpty()
        }

        /** [mac] is asked about this phone again the next time. The key that was made for it goes too. */
        suspend fun forget(mac: String, saved: SavedText, face: FaceKey) {
            val all = read(saved)
            val known = all[mac] ?: return
            saved.write(Json.encodeToString(all - mac))
            FlowE2E.unb64(known.blob)?.let { face.forget(it) }
        }
    }
}
