package ai.smoo.smoothflow.app.pearls

import ai.smoo.smoothflow.app.board.Pearl
import ai.smoo.smoothflow.app.board.SpaceData
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.math.tan

/** A state is a shape too, not only a colour. The order is the one the shader knows. */
enum class PearlShape(val label: String) { NEEDS_YOU("Needs you"), IN_PROGRESS("In progress"), OPEN("Open"), CLOSED("Finished") }

/** How one pearl is connected to another. [code] is what the shader calls it, [pull] how close it brings them. */
data class LinkKind(val code: Int, val order: Int, val outgoing: String, val incoming: String, val pull: Float) {
    companion object {
        val BLOCKS = LinkKind(1, 0, "Waits for", "Waiting on this", 0.34f)
        val PART_OF = LinkKind(2, 1, "Part of", "Contains", 0.26f)
        val RELATED = LinkKind(3, 3, "Related to", "Related to", 0.14f)
        val FOLLOWS = LinkKind(4, 2, "Follows", "Followed by", 0.22f)
        val DUPLICATE = LinkKind(5, 4, "Duplicate of", "Has duplicate", 0.30f)

        fun of(raw: String): LinkKind = when (raw) {
            "blocks" -> BLOCKS
            "part-of", "part_of", "partOf" -> PART_OF
            "related" -> RELATED
            "follows" -> FOLLOWS
            "duplicate" -> DUPLICATE
            else -> raw.split("-", " ").joinToString(" ") { w -> w.lowercase().replaceFirstChar(Char::uppercase) }.let { LinkKind(3, 5, it, it, 0.14f) }
        }
    }
}

class PlacedPearl(
    val index: Int,
    val pearl: Pearl,
    val project: Int,
    val position: Vec3,
    val radius: Float,
    val degree: Int,
    val shape: PearlShape,
    val seed: UInt,
) {
    val needsYou: Boolean get() = shape == PearlShape.NEEDS_YOU
    val isInProgress: Boolean get() = pearl.status == "in_progress"
    val isUrgent: Boolean get() = !pearl.isFinished && pearl.priority == 0
    val changed: String get() = pearl.updated.ifEmpty { pearl.created }
}

class PlacedLink(val from: Int, val to: Int, val kind: LinkKind, val isLive: Boolean, val touchesNeedsYou: Boolean, val crosses: Boolean)

/** A project: a ball of its own pearls. It hangs on [parent], or on You. */
class ProjectSphere(
    val index: Int,
    val name: String,
    val parent: Int?,
    val children: List<Int>,
    val depth: Int,
    val center: Vec3,
    val radius: Float,
    val coreRadius: Float,
    val total: Int,
    val open: Int,
    val inProgress: Int,
    val closed: Int,
    val needsYou: Int,
) {
    val live: Int get() = open + inProgress
}

class RelationGroup(val title: String, val items: List<PlacedPearl>)

sealed interface PickTarget {
    data object You : PickTarget
    data class Project(val index: Int) : PickTarget
    data class OfPearl(val index: Int) : PickTarget
}

/**
 * Where everything is. You are in the middle, the projects around you, and what is part of a project
 * hangs on that, to any depth. The same pearls are always at the same places, and at the ones of the
 * Mac and the iPhone: apps/smoothflow/Sources/PearlSpace/Space.swift is where the numbers come from,
 * and `space-vectors.json` in the tests holds this to them.
 */
class SpaceLayout(
    val pearls: List<PlacedPearl>,
    val links: List<PlacedLink>,
    val projects: List<ProjectSphere>,
    private val members: List<IntArray>,
    private val outgoing: List<List<Int>>,
    private val incoming: List<List<Int>>,
    val worldRadius: Float,
) {
    val needsYou: Int = pearls.count { it.needsYou }
    private val byId = pearls.associateBy { it.pearl.id }

    fun find(id: String): PlacedPearl? = byId[id]

    fun linksOf(index: Int): List<PlacedLink> = (outgoing[index] + incoming[index]).map(links::get)

    /** The pearls it is linked with, itself left out. */
    fun neighbours(index: Int): Set<Int> = linksOf(index).mapTo(mutableSetOf()) { if (it.from == index) it.to else it.from }

    /** The last to change, the unfinished first. */
    fun newest(project: Int, limit: Int = 4): List<PlacedPearl> = members[project].map(pearls::get)
        .sortedWith(compareByDescending<PlacedPearl> { it.changed }.thenBy { it.pearl.isFinished }.thenByDescending { it.isInProgress }.thenByDescending { it.pearl.id })
        .take(limit)

    /** What it is connected with, the most telling first. */
    fun relations(index: Int): List<RelationGroup> {
        class Named(val order: Int, val title: String, val pearl: PlacedPearl)
        val named = outgoing[index].map { links[it] }.map { Named(it.kind.order * 2, it.kind.outgoing, pearls[it.to]) } +
            incoming[index].map { links[it] }.map { Named(it.kind.order * 2 + 1, it.kind.incoming, pearls[it.from]) }
        return named.groupBy { it.title }.values.sortedBy { it.first().order }.map { group ->
            RelationGroup(group.first().title, group.map { it.pearl }.distinct().sortedWith(compareBy({ it.pearl.isFinished }, { it.pearl.title })))
        }
    }

    fun searchProjects(query: String, limit: Int = 4): List<ProjectSphere> {
        val q = query.trim().lowercase().ifEmpty { return emptyList() }
        return projects.filter { q in it.name.lowercase() }.sortedWith(compareBy({ !it.name.lowercase().startsWith(q) }, { -it.total })).take(limit)
    }

    fun search(query: String, limit: Int = HITS): List<PlacedPearl> {
        val words = query.trim().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }.ifEmpty { return emptyList() }
        return pearls.mapNotNull { p ->
            val title = p.pearl.title.lowercase()
            val project = p.pearl.project.lowercase()
            var score = 0
            for (w in words) {
                score += when {
                    title.startsWith(w) -> 36
                    w in title -> 22
                    project.startsWith(w) -> 14
                    w in project -> 8
                    w in p.pearl.id.lowercase() -> 18
                    else -> return@mapNotNull null
                }
            }
            score += when (p.shape) {
                PearlShape.NEEDS_YOU -> 18
                PearlShape.IN_PROGRESS -> 12
                PearlShape.OPEN -> 8
                PearlShape.CLOSED -> 0
            }
            score + minOf(10, p.degree) to p
        }.sortedWith(compareBy({ -it.first }, { it.second.index })).take(limit).map { it.second }
    }

    // Places to look from.

    /** Beside You, where the first look begins. */
    fun entrancePose(aspect: Float): CameraPose {
        val back = homePose(aspect).position.normalized()
        return CameraPose.looking(back * (YOU_RADIUS * 4.6f) + Vec3(0f, 4f, 0f), Vec3.ZERO)
    }

    /** So far back that You and every project fit, with room for the names and the controls at the edges. */
    fun homePose(aspect: Float): CameraPose {
        val back = Vec3(0.12f, 0.34f, 0.96f).normalized()
        val looking = CameraPose.looking(back, Vec3.ZERO)
        val spheres = listOf(Vec3.ZERO to YOU_RADIUS * 2) + projects.map { it.center to it.radius }

        /** How far back one direction needs the camera, and where its middle is. */
        fun fit(axis: Vec3, slope: Float): Pair<Float, Float> {
            val high = spheres.maxOf { (c, r) -> (c dot axis) + r * (1 + slope) + (c dot back) * slope }
            val low = spheres.minOf { (c, r) -> (c dot axis) - r * (1 + slope) - (c dot back) * slope }
            return (high - low) / (2 * slope) to (high + low) / 2
        }
        val slope = tan(CameraPose.FIELD / 2)
        val across = fit(looking.right, slope * maxOf(0.3f, aspect) * 0.88f)
        val upward = fit(looking.up, slope * 0.78f)
        // Outside every sphere, or the nearest one hides the rest.
        val nearest = spheres.maxOf { (c, r) -> (c dot back) + r + 40 }
        val distance = minOf(1100f, maxOf(148f, across.first, maxOf(upward.first, nearest)))
        return looking.copy(position = looking.right * across.second + looking.up * upward.second + back * distance)
    }

    fun projectPose(index: Int, besideCard: Boolean): CameraPose {
        val p = projects[index]
        val toParent = ((p.parent?.let { projects[it].center } ?: Vec3.ZERO) - p.center).normalized(-Vec3.X)
        val side = (Vec3.Y cross toParent).normalized()
        val dir = (side * 0.88f - toParent * 0.22f + Vec3(0f, 0.30f, 0f)).normalized()
        val distance = maxOf(30f, p.radius * 2.95f)
        val shift = if (besideCard) (-dir cross Vec3.Y).normalized() * (distance * 0.14f) else Vec3.ZERO
        return CameraPose.looking(p.center + dir * distance + shift, p.center + shift)
    }

    /** From outside its project, and from where the fewest others are in the way. */
    fun pearlPose(index: Int, besideCard: Boolean): CameraPose {
        val p = pearls[index]
        val outward = (p.position - projects[p.project].center).let { if (it dot it < 1e-4f) Vec3(0.3f, 0.3f, 1f) else it }.normalized()
        val hint = if (abs(outward.y) > 0.9f) Vec3(0f, 0f, 1f) else Vec3.Y
        val right = (hint cross outward).normalized()
        val up = (outward cross right).normalized()
        val distance = maxOf(9.6f, p.radius * 7.2f)
        val eye = ANGLES.map { (ax, ay) ->
            val from = p.position + (outward + right * ax + up * ay).normalized() * distance
            val way = p.position - from
            val far = way.length
            val ray = way / maxOf(0.001f, far)
            var clear = 999f
            for (o in pearls) {
                if (o.index == index) continue
                val to = o.position - from
                val along = to dot ray
                if (along <= 0.3f || along >= far - p.radius * 0.5f) continue
                clear = minOf(clear, (to - ray * along).length - o.radius)
            }
            from to minOf(clear, 4f) * 10 - abs(ax) * 1.2f - abs(ay - 0.18f)
        }.maxBy { it.second }.first
        val side = if (besideCard) (hint cross (eye - p.position).normalized()).normalized() else Vec3.ZERO
        return CameraPose.looking(eye + side * 2.4f, p.position + side * 2.1f)
    }

    /** The nearest thing under a finger. */
    fun pick(x: Float, y: Float, pose: CameraPose, width: Float, height: Float): PickTarget? {
        val ray = Lens(pose, width, height).ray(x, y)
        var best: PickTarget? = null
        var nearest = Float.MAX_VALUE
        fun consider(at: Vec3, radius: Float, target: () -> PickTarget) {
            val to = at - pose.position
            val along = to dot ray
            if (along <= 0.5f || along >= nearest) return
            val hit = maxOf(radius * 1.45f, along * 0.015f)
            val off = to - ray * along
            if (off dot off <= hit * hit) {
                nearest = along
                best = target()
            }
        }
        consider(Vec3.ZERO, YOU_RADIUS * 1.15f) { PickTarget.You }
        projects.forEach { consider(it.center, it.coreRadius * 1.25f) { PickTarget.Project(it.index) } }
        pearls.forEach { consider(it.position, it.radius) { PickTarget.OfPearl(it.index) } }
        return best
    }

    companion object {
        const val YOU_RADIUS = 8.8f

        /** The most a search shows. */
        const val HITS = 24
        private const val GOLDEN = 2.39996323f
        private val ANGLES = listOf(0f to 0.18f, 0.32f to 0.22f, -0.32f to 0.22f, 0.58f to 0.28f, -0.58f to 0.28f, 0f to 0.50f)

        /** [asking] are the pearls whose agent waits for the person; an urgent one is not amber for that. */
        fun build(data: SpaceData, asking: Set<String> = emptySet()): SpaceLayout {
            val pearls = data.pearls.distinctBy { it.id }.sortedBy { it.id }
            val byId = pearls.withIndex().associate { (i, p) -> p.id to i }
            val shapes = pearls.map { p ->
                when {
                    p.id in asking -> PearlShape.NEEDS_YOU
                    p.status == "in_progress" -> PearlShape.IN_PROGRESS
                    p.isFinished -> PearlShape.CLOSED
                    else -> PearlShape.OPEN
                }
            }
            val tree = ProjectTree(pearls, data.projects.orEmpty())
            val sphere = tree.names.map { 4.6f + maxOf(1, tree.count(it)).toFloat().pow(0.36f) * 1.92f }
            val core = tree.names.map { 1.65f + maxOf(1, tree.count(it)).toFloat().pow(0.22f) * 0.48f }
            val centers = placeProjects(tree, sphere)
            val owner = IntArray(pearls.size) { tree.index.getValue(pearls[it].project) }

            val outgoing = List(pearls.size) { mutableListOf<Int>() }
            val incoming = List(pearls.size) { mutableListOf<Int>() }
            val links = mutableListOf<PlacedLink>()
            for (l in data.links) {
                val from = byId[l.from] ?: continue
                val to = byId[l.to] ?: continue
                if (from == to) continue
                outgoing[from] += links.size
                incoming[to] += links.size
                links += PlacedLink(
                    from, to, LinkKind.of(l.kind),
                    isLive = !pearls[from].isFinished || !pearls[to].isFinished,
                    touchesNeedsYou = shapes[from] == PearlShape.NEEDS_YOU || shapes[to] == PearlShape.NEEDS_YOU,
                    crosses = owner[from] != owner[to],
                )
            }

            // Each pearl on a shell of its project: the finished ones inside, those that ask outside.
            val days = IntArray(pearls.size) { day(pearls[it].created) }
            val first = days.minOrNull() ?: 0
            val span = maxOf(first + 1, days.maxOrNull() ?: 0) - first
            val positions = Array(pearls.size) { Vec3.ZERO }
            val shells = FloatArray(pearls.size) { 1f }
            val members = tree.names.map { name -> tree.members[name].orEmpty().sortedWith(compareBy({ days[it] }, { pearls[it].id })).toIntArray() }
            members.forEachIndexed { project, mine ->
                val r = sphere[project]
                val inner = core[project] * 1.72f + 2
                fun shell(shape: PearlShape, from: Float, to: Float, phase: Float) {
                    val list = mine.filter { shapes[it] == shape }
                    val low = maxOf(inner, from * r)
                    val high = maxOf(low + 0.8f, to * r)
                    list.forEachIndexed { rank, i ->
                        val t = ((days[i] - first).toFloat() / span).coerceIn(0f, 1f)
                        val part = (rank + 0.5f) / list.size
                        val y = 1 - 2 * part
                        val ring = sqrt(maxOf(0f, 1 - y * y))
                        val angle = rank * GOLDEN + phase + project * 0.91f
                        val off = offset(pearls[i].id)
                        val dir = Vec3(cos(angle) * ring + off.x * 0.08f, y + off.y * 0.08f, sin(angle) * ring + off.z * 0.08f).normalized()
                        shells[i] = low + (high - low) * (t * 0.72f + part * 0.28f + maxOf(0, 2 - pearls[i].priority) * 0.08f).coerceIn(0f, 1f)
                        positions[i] = centers[project] + dir * shells[i]
                    }
                }
                val small = mine.size <= 16
                shell(PearlShape.CLOSED, if (small) 0.60f else 0.28f, if (small) 0.74f else 0.56f, 0.2f)
                shell(PearlShape.OPEN, if (small) 0.76f else 0.65f, if (small) 0.92f else 0.85f, 1.4f)
                shell(PearlShape.IN_PROGRESS, if (small) 0.88f else 0.90f, 1.02f, 2.7f)
                shell(PearlShape.NEEDS_YOU, if (small) 1.05f else 1.06f, if (small) 1.13f else 1.14f, 4.0f)
            }
            if (links.isNotEmpty()) repeat(3) { pullTogether(links, positions, shells, owner, centers) }

            val placed = pearls.mapIndexed { i, p ->
                val seed = hash(p.id).let { (it xor (it shr 32)).toUInt() }
                val degree = outgoing[i].size + incoming[i].size
                val linked = minOf(0.32f, degree * 0.024f)
                val urgent = if (!p.isFinished && p.priority == 0) 0.24f else 0f
                val lift = maxOf(0, 2 - p.priority)
                val radius = when (shapes[i]) {
                    PearlShape.NEEDS_YOU -> 1.56f + linked
                    PearlShape.IN_PROGRESS -> 1.20f + urgent + lift * 0.08f + linked
                    PearlShape.OPEN -> 0.62f + urgent * 0.85f + lift * 0.05f + linked * 0.55f
                    PearlShape.CLOSED -> 0.46f + minOf(0.10f, linked * 0.25f)
                } * (0.91f + (seed and 0xFFu).toFloat() / 255 * 0.18f)
                PlacedPearl(i, p, owner[i], positions[i], radius, degree, shapes[i], seed)
            }
            val projects = tree.names.mapIndexed { i, name ->
                val mine = members[i].map(pearls::get)
                val closed = mine.count { it.isFinished }
                val inProgress = mine.count { it.status == "in_progress" }
                ProjectSphere(
                    i, name, tree.parent[i], tree.children[i], tree.depth[i], centers[i], sphere[i], core[i],
                    total = mine.size, open = mine.size - closed - inProgress, inProgress = inProgress, closed = closed,
                    needsYou = members[i].count { shapes[it] == PearlShape.NEEDS_YOU },
                )
            }
            val world = maxOf(40f, projects.maxOfOrNull { it.center.length + it.radius } ?: 0f, placed.maxOfOrNull { it.position.length + it.radius } ?: 0f)
            return SpaceLayout(placed, links, projects, members, outgoing, incoming, world)
        }

        private fun placeProjects(tree: ProjectTree, radius: List<Float>): List<Vec3> {
            val centers = Array(tree.names.size) { Vec3.ZERO }
            val placed = mutableListOf<Int>()

            fun collides(at: Vec3, r: Float, parent: Int?): Boolean {
                if (at.length < r + YOU_RADIUS + 22) return true
                return placed.any { o ->
                    val gap = if (o == parent) 9.5f else if (r > 18 || radius[o] > 18) 10.5f else 6.2f
                    at.distance(centers[o]) < r + radius[o] + gap
                }
            }

            tree.roots.forEachIndexed { i, idx ->
                val (around, above) = when (tree.roots.size) {
                    1 -> 0f to 0.06f
                    2 -> if (i == 0) -0.24f to 0.06f else 2.74f to -0.04f
                    // The biggest come first: the golden angle keeps them apart however many there are.
                    else -> i * GOLDEN - 0.30f to (if (i % 2 == 0) 0.12f else -0.12f)
                }
                val dir = Vec3(cos(around) * cos(above), sin(above), sin(around) * cos(above))
                val near = YOU_RADIUS + radius[idx] + 26
                // Whatever happens it is somewhere: further out than any other.
                centers[idx] = (0 until 40).map { dir * (near + it * 4f) }.firstOrNull { !collides(it, radius[idx], null) }
                    ?: (dir * ((placed.maxOfOrNull { centers[it].length + radius[it] } ?: 0f) + radius[idx] + 26))
                placed += idx
            }

            fun placeChildren(of: Int) {
                val kids = tree.children[of]
                val from = tree.parent[of]?.let { centers[it] } ?: Vec3.ZERO
                val out = (centers[of] - from).normalized()
                val u = ((if (abs(out.y) > 0.9f) Vec3.X else Vec3.Y) cross out).normalized()
                val v = (out cross u).normalized()
                kids.forEachIndexed { i, kid ->
                    val r = radius[kid]
                    val major = r > 18
                    val cone = if (i == 0 && major) 0.42f else 0.48f + (i + 1f) / (kids.size + 1f) * 0.98f
                    val spin = if (i == 0 && major) 0.65f else i * GOLDEN + of * 1.1f + 1.35f
                    val near = radius[of] + r + if (major) 15.5f else 10.5f
                    fun at(cone: Float, spin: Float, far: Float) = centers[of] + (out * cos(cone) + (u * cos(spin) + v * sin(spin)) * sin(cone)).normalized() * far
                    centers[kid] = (0 until 28).firstNotNullOfOrNull { ring ->
                        val step = if (ring == 0) 0f else (if (ring % 2 == 0) 1 else -1) * ((ring + 1) / 2) * 0.24f
                        at(minOf(1.48f, cone + (ring / 6) * 0.14f), spin + step, near + ring * 3.8f).takeIf { !collides(it, r, of) }
                    } ?: at(cone, spin, near + 48)
                    placed += kid
                }
                kids.forEach(::placeChildren)
            }
            tree.roots.forEach(::placeChildren)
            return centers.toList()
        }

        /** Brings linked pearls closer to each other, each staying on its own shell. */
        private fun pullTogether(links: List<PlacedLink>, at: Array<Vec3>, shells: FloatArray, owner: IntArray, centers: List<Vec3>) {
            val pull = Array(at.size) { Vec3.ZERO }
            val weight = FloatArray(at.size)
            for (l in links) {
                val a = at[l.from]
                val b = at[l.to]
                if (l.crosses) {
                    val ca = centers[owner[l.from]]
                    val cb = centers[owner[l.to]]
                    val dir = (cb - ca + Vec3(1e-4f, 0f, 0f)).normalized()
                    pull[l.from] += (ca + dir * shells[l.from] - a) * 0.24f
                    pull[l.to] += (cb - dir * shells[l.to] - b) * 0.24f
                    weight[l.from] += 0.6f
                    weight[l.to] += 0.6f
                } else {
                    val way = b - a
                    val far = way.length
                    if (far <= 3.2f) continue
                    val by = way * ((far - 3.2f) / far) * l.kind.pull
                    pull[l.from] += by
                    pull[l.to] -= by
                    weight[l.from] += 1f
                    weight[l.to] += 1f
                }
            }
            for (i in at.indices) {
                if (weight[i] <= 0) continue
                val center = centers[owner[i]]
                val away = at[i] + pull[i] / weight[i] - center
                if (away.length > 1e-3f) at[i] = center + away / away.length * shells[i]
            }
        }

        /** `2026-12-24` as a number of days; good enough to put them in order. */
        private fun day(iso: String): Int {
            if (iso.length < 10) return 0
            fun part(from: Int, to: Int) = iso.substring(from, to).toIntOrNull() ?: 0
            return part(0, 4) * 365 + part(5, 7) * 31 + part(8, 10)
        }

        private fun hash(key: String): ULong = key.encodeToByteArray().fold(14_695_981_039_346_656_037uL) { h, b -> (h xor b.toUByte().toULong()) * 1_099_511_628_211uL }

        private fun offset(key: String): Vec3 = hash(key).let { h ->
            fun part(shift: Int) = ((h shr shift) and 0xFFFFuL).toFloat() / 32767.5f - 1
            Vec3(part(0), part(16), part(32))
        }
    }
}

/** Which project is part of which. Names that go round in a circle are cut open. */
private class ProjectTree(pearls: List<Pearl>, specs: List<SpaceData.Spec>) {
    val members: Map<String, List<Int>> = pearls.indices.groupBy { pearls[it].project }
    private val partOf = specs.associate { it.name to it.partOf }
    val names: List<String> = (partOf.keys + members.keys).sortedWith(compareBy({ -count(it) }, { it }))
    val index: Map<String, Int> = names.withIndex().associate { (i, n) -> n to i }
    val parent: Array<Int?> = Array(names.size) { i -> partOf[names[i]]?.let(index::get)?.takeIf { it != i } }
    val children: List<List<Int>>
    val roots: List<Int>
    val depth = IntArray(names.size) { 1 }

    init {
        for (i in names.indices) {
            val seen = mutableSetOf(i)
            var at = parent[i]
            while (at != null) {
                if (!seen.add(at)) {
                    parent[i] = null
                    break
                }
                at = parent[at]
            }
        }
        val kids = names.indices.groupBy { parent[it] }
        val weight = IntArray(names.size)
        fun measure(i: Int, deep: Int): Int {
            depth[i] = deep
            weight[i] = count(names[i]) + 12 + kids[i].orEmpty().sumOf { measure(it, deep + 1) }
            return weight[i]
        }
        kids[null].orEmpty().forEach { measure(it, 1) }
        val biggest = compareBy<Int>({ -weight[it] }, { -count(names[it]) }, { names[it] })
        roots = kids[null].orEmpty().sortedWith(biggest)
        children = names.indices.map { kids[it].orEmpty().sortedWith(biggest) }
    }

    fun count(name: String): Int = members[name]?.size ?: 0
}
