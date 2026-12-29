package ai.smoo.smoothflow.app.pearls

import ai.smoo.smoothflow.app.board.Pearl
import ai.smoo.smoothflow.app.board.SpaceData
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The Kotlin side of apps/smoothflow/Tests/PearlSpaceTests.swift. */
class SpaceControllerTest {
    private var now = 100.0
    private var drawn = 0

    private fun pearl(i: Int, project: String, title: String = "Pearl $i") =
        Pearl("th-$i", project, title, if (i % 3 == 0) "closed" else "open", 2, "task", null, "2026-12-2${i % 5}", "2026-12-24")

    /** One big project, some smaller ones and many tiny ones that hang on nothing. */
    private val many by lazy {
        var next = 0
        SpaceLayout.build(SpaceData((listOf(4800, 1800, 600) + List(16) { 6 }).flatMapIndexed { p, n -> List(n) { pearl(++next, "p$p") } }))
    }
    private val few = SpaceLayout.build(SpaceData(List(40) { pearl(it, if (it % 2 == 0) "a" else "b") }, listOf(SpaceData.Link("th-3", "th-4"))))

    private fun space(layout: SpaceLayout = few, width: Float = 393f, height: Float = 852f, entrance: Boolean = false) = SpaceController(layout, entrance) { now }.apply {
        fit(width, height, 140f, 58f, 1f)
        onDraw = { drawn++ }
    }

    private fun SpaceController.arrive() {
        now += 5
        tick(now)
    }

    @Test
    fun `every project is in sight in any window`() {
        assertEquals("also those the list of projects leaves out", 19, many.projects.size)
        for ((w, h) in listOf(1280f to 800f, 640f to 900f, 390f to 780f, 1800f to 500f)) {
            val pose = many.homePose(w / h)
            for (p in many.projects) for (edge in listOf(pose.right, -pose.right, pose.up, -pose.up)) {
                val at = Lens(pose, w, h).spot(p.center + edge * p.radius)
                assertTrue("${p.name} at $at in $w x $h", at != null && at.x in 0f..w && at.y in 0f..h)
            }
        }
    }

    @Test
    fun `names stay off each other and in the window`() {
        val long = SpaceLayout.build(SpaceData(List(90) { pearl(it, if (it % 9 == 0) "a" else "a-folder-named-after-a-whole-sentence-${it % 9}") }))
        for ((w, h) in listOf(700f to 600f, 393f to 852f)) {
            val space = space(long, w, h)
            val labels = space.projectLabels()
            assertTrue(labels.size > 1)
            for ((i, a) in labels.withIndex()) {
                assertTrue(a.spot.x - a.width / 2 >= 0 && a.spot.x + a.width / 2 <= w)
                assertTrue("under the controls", a.spot.y > 140 && a.spot.y < h - 58)
                for (b in labels.drop(i + 1)) assertFalse(kotlin.math.abs(a.spot.x - b.spot.x) < (a.width + b.width) / 2 && kotlin.math.abs(a.spot.y - b.spot.y) < 26)
            }
        }
    }

    @Test
    fun `a still camera asks for nothing`() {
        val space = space()
        space.goToPearl(3)
        assertTrue(space.isMoving)
        space.arrive()
        assertFalse(space.isMoving)
        val there = space.pose
        drawn = 0
        repeat(200) { space.tick(now + it / 60.0) }
        assertEquals(there, space.pose)
        assertEquals(0, drawn)
        space.goHome()
        space.look(1f, 1f)
        assertFalse("a hand ends the flight", space.isMoving)
    }

    @Test
    fun `on a phone the pearl is above its card`() {
        val space = space()
        space.reducesMotion = true
        for (i in 0 until 40) {
            space.goToPearl(i)
            val at = Lens(space.pose, 393f, 852f).spot(few.pearls[i].position)!!
            assertTrue("pearl $i at $at", at.x in 40f..353f && at.y in 140f..420f)
            assertTrue("its name is there", space.pearlLabels().any { it.isSelected })
        }
        space.goToProject(0)
        assertTrue(Lens(space.pose, 393f, 852f).spot(few.projects[0].center)!!.y in 140f..420f)
    }

    @Test
    fun `the far view follows the window`() {
        val space = space(width = 500f, height = 900f)
        assertEquals(space.home, space.pose)
        space.look(40f, 0f)
        val mine = space.pose
        space.fit(1500f, 900f, 76f, 58f, 1f)
        assertEquals("where the person looks is theirs", mine, space.pose)
    }

    @Test
    fun `the way in is flown once, and not with animations off`() {
        val space = space(entrance = true)
        space.enter()
        assertTrue(space.isMoving)
        assertNotEquals(space.home, space.pose)
        space.arrive()
        assertEquals(space.home, space.pose)
        space.enter()
        assertFalse(space.isMoving)

        val still = space(entrance = true).apply { reducesMotion = true; enter() }
        assertFalse(still.isMoving)
        assertEquals(still.home, still.pose)
    }

    @Test
    fun `a tap while flying in goes straight there`() {
        val space = space(entrance = true)
        space.enter()
        val nothing = (0..38).flatMap { x -> (0..85).map { x * 10f to it * 10f } }.first { (x, y) -> few.pick(x, y, space.pose, 393f, 852f) == null }
        space.tap(nothing.first, nothing.second)
        assertFalse(space.isMoving)
        assertEquals(space.home, space.pose)
    }

    @Test
    fun `a tap picks, and one on nothing lets go`() {
        val space = space()
        val at = Lens(space.pose, 393f, 852f).spot(few.projects[1].center)!!
        space.tap(at.x, at.y)
        assertTrue("the project, or a pearl of it that is in front", space.project == 1 || few.pearls[space.pearl!!].project == 1)
        space.arrive()
        space.tap(1f, 1f)
        assertFalse(space.hasCard)
        space.tap(196f, 800f)
        assertFalse(space.hasCard)
    }

    @Test
    fun `the search key goes to the best one, and back undoes one thing at a time`() {
        val space = space(SpaceLayout.build(SpaceData(listOf(pearl(1, "a", "Bread"), pearl(2, "a", "Songs"), pearl(4, "bread box", "Roses")))))
        space.openSearch()
        space.search("bread")
        assertTrue(space.isListingHits)
        assertEquals(listOf("bread box"), space.projectHits.map { it.name })
        space.goToBestHit()
        assertEquals("Bread", space.layout.pearls[space.pearl!!].pearl.title)
        assertFalse("the card has the room now", space.isListingHits)
        assertTrue(space.canStepBack)
        space.stepBack()
        assertNull(space.pearl)
        assertTrue(space.isListingHits)
        space.stepBack()
        assertEquals("", space.query)
        assertFalse(space.canStepBack)

        space.search("box")
        space.goToBestHit()
        assertEquals("the word is only in a project's name", "Roses", space.layout.pearls[space.pearl!!].pearl.title)
    }

    @Test
    fun `the list goes when something in it was picked, on a phone`() {
        val phone = space()
        phone.showList(true)
        assertTrue(phone.projectsInView().size == 2 && phone.pearlsInView().isNotEmpty())
        phone.goToProject(0)
        assertFalse(phone.showsList)
        val tablet = space(width = 1200f)
        tablet.showList(true)
        tablet.goToProject(0)
        assertTrue(tablet.showsList)
    }

    @Test
    fun `without the finished ones there are fewer, but never less than what was picked`() {
        val space = space()
        fun bodies() = SpaceShapes.of(few, space.state(isDark = false)).bodyCount
        assertEquals(1 + 2 + 40, bodies())
        space.showClosed(false)
        assertEquals(1 + 2 + 26, bodies())
        assertTrue(space.pearlsInView(100).none { it.pearl.isFinished })
        space.goToPearl(few.pearls.first { it.pearl.isFinished && it.degree == 0 }.index)
        assertEquals(1 + 2 + 27, bodies())
    }

    @Test
    fun `one cannot get lost, or stand on one's head`() {
        val space = space()
        repeat(500) { space.move(-60f, 40f, 0f) }
        assertTrue(space.pose.position.length <= maxOf(380f, few.worldRadius * 2.8f, space.home.position.length * 1.2f) + 1)
        space.look(0f, 9000f)
        assertEquals(-SpaceController.STEEPEST, space.pose.pitch, 0.001f)
    }

    @Test
    fun `the graphics chip gets what its shaders read`() {
        val space = space()
        space.goToPearl(few.find("th-4")!!.index)
        val shapes = SpaceShapes.of(few, space.state(isDark = true))
        assertEquals(shapes.bodyCount * SpaceShapes.BODY, shapes.bodies.remaining())
        assertEquals(shapes.ribbonCount * SpaceShapes.RIBBON, shapes.ribbons.remaining())
        assertEquals("one to each project, and the link", 3, shapes.ribbonCount)
        assertEquals("You first", 5, shapes.bodies.getInt(16))
        fun flags(i: Int) = shapes.bodies.getInt((3 + i) * SpaceShapes.BODY + 20)
        assertEquals(SpaceShapes.SELECTED, flags(few.find("th-4")!!.index))
        assertEquals("linked with it", 0, flags(few.find("th-3")!!.index))
        assertEquals(SpaceShapes.DIMMED, flags(few.find("th-9")!!.index))
        val link = shapes.ribbons.getInt(2 * SpaceShapes.RIBBON + 32)
        assertEquals(SpaceShapes.LIVE or SpaceShapes.TOUCHES_SELECTED or SpaceShapes.CROSSES, link)
    }
}
