package ai.smoo.smoothflow.app.pearls

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** What of the world is lit, and how. */
data class SpaceState(val pearl: Int?, val project: Int?, val matches: Set<Int>, val showsClosed: Boolean, val isDark: Boolean)

class ProjectLabel(val project: ProjectSphere, val spot: Spot, val width: Float, val isCompact: Boolean, val isSelected: Boolean)

class PearlLabel(val pearl: PlacedPearl, val spot: Spot, val width: Float, val isSelected: Boolean)

/**
 * Where the person is among the pearls and what they picked. All sizes are dp, as the Mac and the
 * iPhone count in points: apps/smoothflow/Sources/PearlSpace/SpaceView.swift is its twin.
 */
class SpaceController(val layout: SpaceLayout, private val playsEntrance: Boolean = true, private val now: () -> Double = { System.nanoTime() / 1e9 }) {
    var pose by mutableStateOf(layout.homePose(1.6f))
        private set
    var pearl by mutableStateOf<Int?>(null)
        private set
    var project by mutableStateOf<Int?>(null)
        private set
    var query by mutableStateOf("")
        private set
    var projectHits by mutableStateOf(emptyList<ProjectSphere>())
        private set
    var hits by mutableStateOf(emptyList<PlacedPearl>())
        private set
    var isSearching by mutableStateOf(false)
        private set
    var showsClosed by mutableStateOf(true)
        private set
    var showsList by mutableStateOf(false)
        private set
    var width by mutableStateOf(1280f)
        private set
    var height by mutableStateOf(800f)
        private set

    /** What the controls cover: no name goes under them. */
    private var top by mutableStateOf(68f)
    private var bottom by mutableStateOf(58f)
    private var textScale by mutableStateOf(1f)

    /** The view that draws it: called when there is something new, and while [isMoving] it goes on by itself. */
    var onDraw: () -> Unit = {}
    var reducesMotion = false

    private var flight: CameraFlight? = null
    private var isEntering = false
    private var hasEntered = false

    val isMoving: Boolean get() = flight != null
    val home: CameraPose get() = layout.homePose(width / height)
    val isNarrow: Boolean get() = width < 680
    val hasCard: Boolean get() = pearl != null || project != null

    /** The list of what was found; on a phone a card replaces it. */
    val isListingHits: Boolean get() = isSearching || query.isNotEmpty() && !(isNarrow && hasCard)

    fun state(isDark: Boolean) = SpaceState(pearl, project, hits.mapTo(mutableSetOf()) { it.index }, showsClosed, isDark)

    /** The far view fits the window it is seen in; where the person went stays theirs. */
    fun fit(width: Float, height: Float, top: Float, bottom: Float, textScale: Float) {
        this.top = top
        this.bottom = bottom
        this.textScale = textScale
        if (width < 1 || height < 1 || width == this.width && height == this.height) return
        val wasHome = flight == null && pose == home
        this.width = width
        this.height = height
        if (wasHome) pose = home
        onDraw()
    }

    /** Once, from beside You back to where everything is in sight. */
    fun enter() {
        if (!playsEntrance || hasEntered) return
        hasEntered = true
        if (reducesMotion) return
        pose = layout.entrancePose(width / height)
        flight = CameraFlight(pose, home, now(), 2.1, landsSoftly = true)
        isEntering = true
        onDraw()
    }

    fun tick(now: Double) {
        val (at, isThere) = flight?.at(now) ?: return
        pose = at
        if (isThere) stop()
    }

    private fun stop() {
        flight = null
        isEntering = false
    }

    // Going somewhere

    fun goHome() = go(home, null, null)

    fun goToProject(index: Int) =
        go(beside(layout.projectPose(index, besideCard = !isNarrow), layout.projects[index].center), pearl = null, project = index)

    fun goToPearl(index: Int) =
        go(beside(layout.pearlPose(index, besideCard = !isNarrow), layout.pearls[index].position), pearl = index, project = null)

    private fun go(to: CameraPose, pearl: Int?, project: Int?) {
        stop()
        this.pearl = pearl
        this.project = project
        isSearching = false
        // On a phone it lies over what was picked.
        if (isNarrow) showsList = false
        if (reducesMotion) pose = to else flight = CameraFlight(pose, to, now(), 0.70)
        onDraw()
    }

    /** On a phone the card is below: back off a bit and look lower, so that what it is about is above it. */
    private fun beside(pose: CameraPose, target: Vec3): CameraPose {
        if (!isNarrow) return pose
        return CameraPose(target - pose.forward * pose.position.distance(target) * 1.7f, pose.yaw, (pose.pitch - 0.16f).coerceIn(-STEEPEST, STEEPEST))
    }

    fun closeCard() {
        pearl = null
        project = null
        onDraw()
    }

    // The hand on the camera

    fun look(dx: Float, dy: Float) {
        stop()
        pose = pose.copy(yaw = pose.yaw + dx * 0.0048f, pitch = (pose.pitch - dy * 0.0048f).coerceIn(-STEEPEST, STEEPEST))
        onDraw()
    }

    fun move(forward: Float, right: Float, up: Float) {
        stop()
        val fast = (pose.position.length / 72).coerceIn(0.35f, 3.4f)
        val to = pose.position + pose.forward * (forward * fast) + pose.right * (right * fast) + Vec3.Y * (up * fast)
        val furthest = maxOf(380f, layout.worldRadius * 2.8f, home.position.length * 1.2f)
        pose = pose.copy(position = if (to.length > furthest) to * (furthest / to.length) else to)
        onDraw()
    }

    fun tap(x: Float, y: Float) {
        val wasEntering = isEntering
        if (wasEntering) stop()
        when (val hit = layout.pick(x, y, pose, width, height)) {
            PickTarget.You -> goHome()
            is PickTarget.Project -> goToProject(hit.index)
            is PickTarget.OfPearl -> goToPearl(hit.index)
            null -> if (wasEntering) { pose = home; onDraw() } else if (hasCard) closeCard()
        }
    }

    // Search, filter, list

    fun openSearch() {
        isSearching = true
    }

    fun search(text: String) {
        if (text.isNotEmpty() && isEntering) stop()
        // Typing goes on where a card had taken over.
        if (text != query && text.isNotEmpty()) isSearching = true
        query = text
        projectHits = layout.searchProjects(text)
        hits = layout.search(text)
        onDraw()
    }

    fun closeSearch() {
        isSearching = false
        search("")
    }

    /** The search key: straight to the best one. */
    fun goToBestHit() {
        hits.firstOrNull()?.let { return goToPearl(it.index) }
        projectHits.firstOrNull()?.let { goToProject(it.index) }
    }

    fun showClosed(isOn: Boolean) {
        showsClosed = isOn
        onDraw()
    }

    fun showList(isOn: Boolean) {
        showsList = isOn
    }

    /** What the back gesture closes before it leaves the page. */
    val canStepBack: Boolean get() = isListingHits || showsList || hasCard

    fun stepBack() = when {
        isListingHits -> closeSearch()
        showsList -> showList(false)
        else -> closeCard()
    }

    // Names over the picture

    private val lens get() = Lens(pose, width, height)
    private val left: Float get() = if (isListingHits) 452f else 12f
    private val right: Float get() = if (hasCard && width > 760) width - 376 else width - 12
    private fun isFree(s: Spot) = s.x > left && s.x < right && s.y > top && s.y < height - bottom

    /** Among the pearls of a project the names of projects are only in the way. */
    private val isCloseUp: Boolean
        get() {
            pearl?.let { if (pose.position.distance(layout.pearls[it].position) < 28) return true }
            if (project != null) return false
            return layout.projects.any { p -> pose.position.distance(p.center).let { it < p.radius + 24 && it > p.radius - 18 } }
        }

    private class Box(val left: Float, val top: Float, val right: Float, val bottom: Float) {
        fun meets(o: Box) = left < o.right && o.left < right && top < o.bottom && o.top < bottom
    }

    private fun box(s: Spot, width: Float, height: Float) = Box(s.x - width / 2 - 3, s.y - height / 2, s.x + width / 2 + 3, s.y + height / 2)

    /** A long name near the edge moves in rather than being cut off. */
    private fun inside(s: Spot, w: Float) = s.copy(x = s.x.coerceIn(w / 2 + 8, maxOf(width - w / 2 - 8, w / 2 + 8)))

    fun youSpot(): Spot? = if (isCloseUp) null else lens.spot(Vec3(0f, SpaceLayout.YOU_RADIUS * 1.48f + 3.2f, 0f))?.takeIf(::isFree)

    fun projectLabels(): List<ProjectLabel> {
        if (isCloseUp) return emptyList()
        val lens = lens
        val taken = mutableListOf<Box>()
        youSpot()?.let { taken += box(it, 96 * textScale, 36 * textScale) }
        val ranked = layout.projects.mapNotNull { p ->
            val isSelected = project == p.index
            val lift = if (isSelected || pose.position.distance(p.center) < p.radius * 3.5f) p.coreRadius + 2.6f else p.radius + 3.4f
            val spot = lens.spot(p.center + Vec3(0f, lift, 0f))?.takeIf(::isFree) ?: return@mapNotNull null
            val rank = maxOf(0f, 320 - spot.depth).toInt() + (if (p.live > 0) 35 else 0) + when {
                isSelected -> 1200
                p.depth == 1 -> 380
                p.total >= 20 -> 220
                p.total >= 6 -> 130
                else -> 40
            }
            val isCompact = !isSelected && p.total < 30 && spot.depth > 140
            rank to widthOf(p, isCompact).let { ProjectLabel(p, inside(spot, it), it, isCompact, isSelected) }
        }.sortedByDescending { it.first }
        return ranked.map { it.second }.filter { taken.claim(box(it.spot, it.width, 32 * textScale)) }.take(12)
    }

    fun pearlLabels(): List<PearlLabel> {
        // With a project picked from outside, only projects have names, unless something was searched.
        if (project != null && hits.isEmpty()) return emptyList()
        val lens = lens
        val eye = pose.position
        val near = pearl?.let(layout::neighbours).orEmpty()
        val found = hits.mapTo(mutableSetOf()) { it.index }
        val taken = mutableListOf<Box>()
        return layout.pearls.mapNotNull { p ->
            val isSelected = pearl == p.index
            val isNear = p.index in near
            if (!showsClosed && p.pearl.isFinished && !isNear && !isSelected) return@mapNotNull null
            val range = when {
                isSelected -> 260f
                isNear || p.index in found -> 140f
                p.isInProgress || p.needsYou -> 30f
                else -> 16f
            }
            val dx = p.position.x - eye.x
            val dy = p.position.y - eye.y
            val dz = p.position.z - eye.z
            if (dx * dx + dy * dy + dz * dz >= range * range) return@mapNotNull null
            val spot = lens.spot(p.position + Vec3(0f, p.radius + 0.72f, 0f))?.takeIf(::isFree) ?: return@mapNotNull null
            val rank = maxOf(0f, 150 - spot.depth).toInt() + minOf(50, p.degree * 5) + when {
                isSelected -> 1000
                isNear -> 300
                p.index in found -> 220
                p.needsYou -> 160
                p.isInProgress -> 90
                else -> 0
            }
            val w = minOf(WIDEST, (p.pearl.title.length * 6.6f + 16) * textScale + 32)
            rank to PearlLabel(p, inside(spot, w), w, isSelected)
        }.sortedByDescending { it.first }.map { it.second }.filter { taken.claim(box(it.spot, it.width, 30 * textScale)) }.take(7)
    }

    private fun MutableList<Box>.claim(box: Box) = none(box::meets).also { if (it) add(box) }

    /** About how wide it is drawn, to keep names off each other. */
    private fun widthOf(p: ProjectSphere, isCompact: Boolean): Float {
        val name = short(p.name).length
        if (isCompact) return name * 6.6f * textScale + 18
        val live = if (p.live > 0) "${p.live} live".length * 6.2f * textScale + 8 else 0f
        return name * 8f * textScale + live + (if (p.needsYou > 0) 24 + 10 * textScale else 0f) + 24
    }

    // The list for those who don't see the picture

    fun projectsInView(): List<ProjectSphere> = lens.let { l -> layout.projects.filter { p -> l.spot(p.center)?.let(::isSeen) == true } }

    fun pearlsInView(limit: Int = 20): List<PlacedPearl> = lens.let { l ->
        layout.pearls.mapNotNull { p -> if (!showsClosed && p.pearl.isFinished) null else l.spot(p.position)?.takeIf(::isSeen)?.let { it.depth to p } }
    }.sortedWith(compareBy({ it.second.shape }, { it.first })).take(limit).map { it.second }

    private fun isSeen(s: Spot) = s.x in 0f..width && s.y in 0f..height

    companion object {
        /** How far up or down one can look, in radians. */
        const val STEEPEST = 1.42f
        const val WIDEST = 230f

        /** A name made for a folder can be a whole sentence. */
        fun short(name: String): String = if (name.length > 26) "${name.take(15)}…${name.takeLast(8)}" else name
    }
}
