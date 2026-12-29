package ai.smoo.smoothflow.app.pearls

import ai.smoo.smoothflow.app.board.SpaceData
import kotlinx.serialization.json.*
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The world is the same one as on the Mac: scripts/SpaceVectors.swift asked its own code. */
class SpaceLayoutTest {
    private val said = Json.parseToJsonElement(javaClass.getResource("/space-vectors.json")!!.readText()).jsonObject
    private val space = SpaceLayout.build(SpaceData.decode(said["input"]!!), said["asking"]!!.jsonArray.map { it.jsonPrimitive.content }.toSet())

    private fun JsonElement.list(name: String) = jsonObject[name]!!.jsonArray
    private fun JsonElement.int(name: String) = jsonObject[name]!!.jsonPrimitive.int
    private fun JsonElement.text(name: String) = jsonObject[name]!!.jsonPrimitive.content
    private fun JsonElement.floats() = jsonArray.map { it.jsonPrimitive.float }
    private fun JsonElement.ints() = jsonArray.map { it.jsonPrimitive.int }

    private fun near(what: String, expected: List<Float>, vararg actual: Float, by: Float = 0.01f) {
        assertEquals(what, expected.size, actual.size)
        expected.zip(actual.toList()).forEach { (e, a) -> assertEquals("$what: $expected and ${actual.toList()}", e, a, by) }
    }

    private fun near(what: String, expected: JsonElement, actual: CameraPose) = near(what, expected.floats(), actual.position.x, actual.position.y, actual.position.z, actual.yaw, actual.pitch, by = 0.02f)

    @Test
    fun `every project is where the Mac has it`() {
        val expected = said.list("projects")
        assertEquals(expected.map { it.text("name") }, space.projects.map { it.name })
        for ((e, p) in expected.zip(space.projects)) {
            near(p.name, e.jsonObject["at"]!!.floats(), p.center.x, p.center.y, p.center.z)
            near(p.name, listOf(e.jsonObject["radius"]!!.jsonPrimitive.float, e.jsonObject["core"]!!.jsonPrimitive.float), p.radius, p.coreRadius)
            assertEquals(p.name, e.int("parent"), p.parent ?: -1)
            assertEquals(p.name, e.list("children").ints(), p.children)
            assertEquals(p.name, e.int("depth"), p.depth)
            assertEquals(p.name, e.list("counts").ints(), listOf(p.total, p.open, p.inProgress, p.closed, p.needsYou))
        }
        assertEquals(said["worldRadius"]!!.jsonPrimitive.float, space.worldRadius, 0.01f)
    }

    @Test
    fun `every pearl is where the Mac has it, and looks the same`() {
        val expected = said.list("pearls")
        assertEquals(expected.map { it.text("id") }, space.pearls.map { it.pearl.id })
        for ((e, p) in expected.zip(space.pearls)) {
            near(p.pearl.id, e.jsonObject["at"]!!.floats(), p.position.x, p.position.y, p.position.z)
            assertEquals(e.jsonObject["radius"]!!.jsonPrimitive.float, p.radius, 0.001f)
            assertEquals(listOf(e.int("project"), e.int("degree"), e.int("shape")), listOf(p.project, p.degree, p.shape.ordinal))
            assertEquals(e.jsonObject["seed"]!!.jsonPrimitive.long, p.seed.toLong())
        }
    }

    @Test
    fun `the links are the same`() {
        fun Boolean.one() = if (this) 1 else 0
        assertEquals(said.list("links").map { it.ints() }, space.links.map { listOf(it.from, it.to, it.kind.code, it.isLive.one(), it.touchesNeedsYou.one(), it.crosses.one()) })
        assertEquals(said.list("relations").map { r -> r.jsonArray.map { it.text("title") to it.list("items").ints() } }, space.pearls.map { p -> space.relations(p.index).map { g -> g.title to g.items.map { it.index } } })
    }

    @Test
    fun `the camera stands where the Mac's does`() {
        said.list("homes").forEach { near("home", it.jsonObject["pose"]!!, space.homePose(it.jsonObject["aspect"]!!.jsonPrimitive.float)) }
        near("entrance", said["entrance"]!!, space.entrancePose(0.5f))
        said.list("projectPoses").forEachIndexed { i, both -> both.jsonArray.forEachIndexed { k, e -> near("project $i", e, space.projectPose(i, besideCard = k == 1)) } }
        said.list("pearlPoses").forEachIndexed { i, both -> both.jsonArray.forEachIndexed { k, e -> near("pearl $i", e, space.pearlPose(i, besideCard = k == 1)) } }
    }

    @Test
    fun `a finger and a name land where the Mac's do`() {
        val home = space.homePose(0.5f)
        val lens = Lens(home, 400f, 800f)
        said.list("spots").forEachIndexed { i, e -> lens.spot(space.projects[i].center).let { s -> if (s == null) assertEquals(0, e.jsonArray.size) else near("spot $i", e.floats(), s.x, s.y, s.depth, by = 0.05f) } }
        val picks = said.list("picks").map { it.ints() }
        assertTrue("some hit, some miss", picks.any { it[2] == 0 } && picks.any { it[2] == 1 } && picks.any { it[2] == 2 } && picks.any { it[2] == -1 })
        for (e in picks) {
            val got = when (val hit = space.pick(e[0].toFloat(), e[1].toFloat(), home, 400f, 800f)) {
                PickTarget.You -> listOf(0, 0)
                is PickTarget.Project -> listOf(1, hit.index)
                is PickTarget.OfPearl -> listOf(2, hit.index)
                null -> listOf(-1, 0)
            }
            assertEquals("at ${e.take(2)}", e.drop(2), got)
        }
    }

    @Test
    fun `finding gives the same, in the same order`() {
        for (e in said.list("searches")) {
            assertEquals(e.text("query"), e.list("pearls").ints(), space.search(e.text("query")).map { it.index })
            assertEquals(e.text("query"), e.list("projects").ints(), space.searchProjects(e.text("query")).map { it.index })
        }
        assertEquals(said.list("newest").map { it.ints() }, space.projects.map { p -> space.newest(p.index).map { it.index } })
    }

    @Test
    fun `an urgent pearl is not one that asks`() {
        val data = SpaceData.decode(
            Json.parseToJsonElement(
                """{"projects":[{"name":"smooth","partOf":null,"path":"/code/smooth"},{"name":"group","partOf":null}],
                "pearls":[{"id":"th-1","project":"smooth","title":"A","status":"in_progress","priority":0,"kind":"task","parent":null,"created":"2026-12-01","updated":"2026-12-02"}],
                "links":[{"from":"th-1","to":"th-gone","kind":"part-of","why":"x"}]}""",
            ),
        )
        assertEquals(mapOf("smooth" to "/code/smooth"), data.roots)
        val layout = SpaceLayout.build(data)
        assertEquals(1, layout.pearls.size)
        assertEquals("a link to nothing is none", 0, layout.links.size)
        assertEquals(0, layout.needsYou)
        assertEquals(1, SpaceLayout.build(data, setOf("th-1")).needsYou)
    }

    @Test
    fun `what is behind the camera is nowhere on the screen`() {
        val pose = CameraPose.looking(Vec3(0f, 0f, 10f), Vec3.ZERO)
        assertNull(Lens(pose, 400f, 800f).spot(Vec3(0f, 0f, 20f)))
        near("the middle", listOf(200f, 400f, 10f), *Lens(pose, 400f, 800f).spot(Vec3.ZERO)!!.let { floatArrayOf(it.x, it.y, it.depth) })
    }

    /** The picture and the names over it come from two calculations. */
    @Test
    fun `the graphics chip puts things where the names are`() {
        val pose = CameraPose(Vec3(3f, 9f, 40f), 0.4f, -0.3f)
        val all = SpaceRenderer.times(CameraPose.perspective(0.5f), pose.viewMatrix())
        for (at in listOf(Vec3(12f, 0f, 0f), Vec3(5f, 3f, -20f), Vec3(20f, -14f, -9f))) {
            val clip = (0 until 4).map { r -> all[r] * at.x + all[4 + r] * at.y + all[8 + r] * at.z + all[12 + r] }
            val spot = Lens(pose, 400f, 800f).spot(at)!!
            near("$at", listOf(spot.x, spot.y, spot.depth), (clip[0] / clip[3] + 1) * 200, (1 - clip[1] / clip[3]) * 400, clip[3])
        }
    }
}
