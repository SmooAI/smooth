package ai.smoo.smoothflow.app.pearls

import android.content.res.AssetManager
import android.opengl.GLES30.*
import android.opengl.GLSurfaceView
import android.util.Log
import java.nio.ByteBuffer
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.opengles.GL10

/**
 * Draws the world: the backdrop, then every body in one go, then every ribbon in one go. The
 * shaders are in assets/pearls. All of it runs on the thread of the GLSurfaceView.
 */
class SpaceRenderer(private val assets: AssetManager, private val layout: SpaceLayout, private val onDrawn: () -> Unit, private val onProblem: () -> Unit) : GLSurfaceView.Renderer {
    /** What to draw next; set by the view, from its own thread. */
    @Volatile var frame: Frame? = null

    class Frame(val pose: CameraPose, val state: SpaceState)

    private class Program(val id: Int) {
        private val places = mutableMapOf<String, Int>()
        fun place(name: String) = places.getOrPut(name) { glGetUniformLocation(id, name) }
    }

    private var sky: Program? = null
    private var ribbons: Program? = null
    private var bodies: Program? = null
    private val arrays = IntArray(3)
    private val buffers = IntArray(2)
    private var uploaded: SpaceState? = null
    private var bodyCount = 0
    private var ribbonCount = 0
    private var aspect = 1f
    private var hasDrawn = false

    override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) {
        // Also after the phone took the graphics memory back: nothing from before is there any more.
        uploaded = null
        try {
            sky = program("sky")
            ribbons = program("link")
            bodies = program("pearl")
        } catch (e: IllegalStateException) {
            Log.e("SmoothFlow", "the pearls can't be drawn", e)
            sky = null
            onProblem()
            return
        }
        glGenVertexArrays(3, arrays, 0)
        glGenBuffers(2, buffers, 0)
        records(arrays[1], buffers[0], SpaceShapes.BODY, floats = 1)
        records(arrays[2], buffers[1], SpaceShapes.RIBBON, floats = 2)
        glDepthFunc(GL_LEQUAL)
        glBlendFuncSeparate(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, GL_ONE, GL_ONE_MINUS_SRC_ALPHA)
    }

    override fun onSurfaceChanged(gl: GL10?, width: Int, height: Int) {
        glViewport(0, 0, width, height)
        aspect = width.toFloat() / maxOf(1, height)
    }

    override fun onDrawFrame(gl: GL10?) {
        val frame = frame ?: return
        val sky = sky ?: return
        val shown = uploaded
        // Light or dark is no reason to send everything again.
        if (shown?.copy(isDark = frame.state.isDark) != frame.state) upload(SpaceShapes.of(layout, frame.state))
        uploaded = frame.state

        glDepthMask(true)
        glClear(GL_COLOR_BUFFER_BIT or GL_DEPTH_BUFFER_BIT)
        glDisable(GL_DEPTH_TEST)
        glDisable(GL_BLEND)
        use(sky, frame)
        glBindVertexArray(arrays[0])
        glDrawArrays(GL_TRIANGLES, 0, 3)

        glEnable(GL_DEPTH_TEST)
        glEnable(GL_BLEND)
        use(bodies!!, frame)
        glBindVertexArray(arrays[1])
        glDrawArraysInstanced(GL_TRIANGLE_STRIP, 0, 4, bodyCount)

        glDepthMask(false)
        use(ribbons!!, frame)
        glBindVertexArray(arrays[2])
        glDrawArraysInstanced(GL_TRIANGLE_STRIP, 0, RIBBON_POINTS, ribbonCount)
        glBindVertexArray(0)
        if (!hasDrawn) {
            hasDrawn = true
            onDrawn()
        }
    }

    private fun upload(shapes: SpaceShapes) {
        fun send(buffer: Int, data: ByteBuffer) {
            glBindBuffer(GL_ARRAY_BUFFER, buffer)
            glBufferData(GL_ARRAY_BUFFER, data.remaining(), data, GL_DYNAMIC_DRAW)
        }
        send(buffers[0], shapes.bodies)
        send(buffers[1], shapes.ribbons)
        bodyCount = shapes.bodyCount
        ribbonCount = shapes.ribbonCount
    }

    private fun use(program: Program, frame: Frame) {
        glUseProgram(program.id)
        val view = frame.pose.viewMatrix()
        val lens = CameraPose.perspective(aspect)
        glUniformMatrix4fv(program.place("view"), 1, false, view, 0)
        glUniformMatrix4fv(program.place("proj"), 1, false, lens, 0)
        glUniformMatrix4fv(program.place("viewProj"), 1, false, times(lens, view), 0)
        fun set(name: String, v: Vec3, w: Float) = glUniform4f(program.place(name), v.x, v.y, v.z, w)
        set("cameraPosMode", frame.pose.position, if (frame.state.isDark) 1f else 0f)
        set("cameraRight", frame.pose.right, aspect)
        set("cameraUp", frame.pose.up, 0f)
        val look = if (frame.state.isDark) SpaceLook.DARK else SpaceLook.LIGHT
        // The fog hides what is this far away.
        for ((name, c) in look.colors) glUniform4f(program.place(name), c[0], c[1], c[2], if (name == "fogColor") maxOf(380f, layout.worldRadius * 2.75f) else 1f)
    }

    /** One record for each thing, not for each corner: [floats] times four floats, then four whole numbers. */
    private fun records(array: Int, buffer: Int, size: Int, floats: Int) {
        glBindVertexArray(array)
        glBindBuffer(GL_ARRAY_BUFFER, buffer)
        for (i in 0..floats) {
            glEnableVertexAttribArray(i)
            if (i < floats) glVertexAttribPointer(i, 4, GL_FLOAT, false, size, i * 16) else glVertexAttribIPointer(i, 4, GL_UNSIGNED_INT, size, i * 16)
            glVertexAttribDivisor(i, 1)
        }
        glBindVertexArray(0)
    }

    private fun program(name: String): Program {
        val id = glCreateProgram()
        for ((kind, end) in listOf(GL_VERTEX_SHADER to "vert", GL_FRAGMENT_SHADER to "frag")) {
            val shader = glCreateShader(kind)
            glShaderSource(shader, assets.open("pearls/$name.$end").bufferedReader().use { it.readText() })
            glCompileShader(shader)
            val ok = IntArray(1)
            glGetShaderiv(shader, GL_COMPILE_STATUS, ok, 0)
            check(ok[0] == GL_TRUE) { "$name.$end: ${glGetShaderInfoLog(shader)}" }
            glAttachShader(id, shader)
            glDeleteShader(shader)
        }
        glLinkProgram(id)
        val ok = IntArray(1)
        glGetProgramiv(id, GL_LINK_STATUS, ok, 0)
        check(ok[0] == GL_TRUE) { "$name: ${glGetProgramInfoLog(id)}" }
        return Program(id)
    }

    companion object {
        /** 18 pieces, as link.vert divides it. */
        private const val RIBBON_POINTS = 38

        /** [a] after [b], column by column. */
        fun times(a: FloatArray, b: FloatArray) = FloatArray(16) { i -> (0 until 4).sumOf { k -> (a[k * 4 + i % 4] * b[i / 4 * 4 + k]).toDouble() }.toFloat() }
    }
}
