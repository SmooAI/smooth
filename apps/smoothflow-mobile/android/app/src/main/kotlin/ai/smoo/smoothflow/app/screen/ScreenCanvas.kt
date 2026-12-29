package ai.smoo.smoothflow.app.screen

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.SurfaceTexture
import android.opengl.GLES11Ext
import android.opengl.GLES20
import android.opengl.GLSurfaceView
import android.view.Choreographer
import android.view.View
import android.widget.FrameLayout
import java.nio.ByteBuffer
import java.nio.ByteOrder
import javax.microedition.khronos.egl.EGLConfig
import javax.microedition.khronos.opengles.GL10

/**
 * Draws the last picture where it belongs, which needn't be all that is in view: moving shows at
 * once and the Mac fills in the rest. Beats once a frame for [screen] while it is on the glass.
 */
@SuppressLint("ViewConstructor")
class ScreenCanvas(context: Context, private val screen: MacScreen, private val decoder: ScreenDecoder, private val fingers: Fingers) : FrameLayout(context), Choreographer.FrameCallback {
    private val density = resources.displayMetrics.density
    private val painter = Painter(decoder)
    private val glass = GLSurfaceView(context).apply {
        setEGLContextClientVersion(2)
        setRenderer(painter)
        renderMode = GLSurfaceView.RENDERMODE_WHEN_DIRTY
    }
    private val arrow = Arrow(context)
    private var last = 0L

    init {
        setBackgroundColor(Color.BLACK)
        clipChildren = true
        addView(glass, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        addView(arrow, LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT))
        decoder.texture.setOnFrameAvailableListener { glass.requestRender() }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        Choreographer.getInstance().postFrameCallback(this)
    }

    override fun onDetachedFromWindow() {
        Choreographer.getInstance().removeFrameCallback(this)
        super.onDetachedFromWindow()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        screen.resized(Extent(w / density.toDouble(), h / density.toDouble()))
    }

    override fun doFrame(nanos: Long) {
        Choreographer.getInstance().postFrameCallback(this)
        val now = nanos / 1e9
        val seconds = if (last == 0L) 0.0 else (nanos - last) / 1e9
        last = nanos
        // The same clock as the fingers' events.
        fingers.tick(now)
        screen.tick(seconds, now, density.toDouble(), fingers.isPinching)
        val window = screen.window
        val place = Painter.Place(window, screen.display?.id)
        if (place != painter.place) {
            painter.place = place
            glass.requestRender()
        }
        val at = screen.pointer?.let { p -> window?.inView(p) }
        arrow.visibility = if (at == null) View.INVISIBLE else View.VISIBLE
        at?.let {
            arrow.translationX = (it.x * density).toFloat()
            arrow.translationY = (it.y * density).toFloat()
        }
    }

    /** The phone's own pointer: the Mac leaves its one out of the picture. */
    private class Arrow(context: Context) : View(context) {
        private val d = resources.displayMetrics.density
        private val path = Path().apply {
            for ((i, p) in listOf(0f to 0f, 0f to 17f, 4f to 13.2f, 6.6f to 19.2f, 9.2f to 18.1f, 6.7f to 12.3f, 12f to 12.3f).withIndex()) {
                if (i == 0) moveTo(p.first * d, p.second * d) else lineTo(p.first * d, p.second * d)
            }
            close()
        }
        private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.BLACK }
        private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            style = Paint.Style.STROKE
            strokeWidth = 1.5f * d
            strokeJoin = Paint.Join.ROUND
        }

        override fun onMeasure(w: Int, h: Int) = setMeasuredDimension((16 * d).toInt(), (22 * d).toInt())

        override fun onDraw(canvas: Canvas) {
            canvas.drawPath(path, fill)
            canvas.drawPath(path, line)
        }
    }

    /** On the drawing thread. */
    private class Painter(private val decoder: ScreenDecoder) : GLSurfaceView.Renderer {
        data class Place(val window: ScreenWindow?, val display: Long?)

        @Volatile var place = Place(null, null)
        private var name = 0
        private var program = 0
        private val matrix = FloatArray(16)
        private val corners = ByteBuffer.allocateDirect(8 * 4).order(ByteOrder.nativeOrder()).asFloatBuffer()
        private val whole = ByteBuffer.allocateDirect(8 * 4).order(ByteOrder.nativeOrder()).asFloatBuffer().apply {
            put(floatArrayOf(0f, 1f, 1f, 1f, 0f, 0f, 1f, 0f))
            position(0)
        }

        override fun onSurfaceCreated(gl: GL10?, config: EGLConfig?) {
            val names = IntArray(1)
            GLES20.glGenTextures(1, names, 0)
            name = names[0]
            // From a drawing that is gone: its context took the old name along.
            runCatching { decoder.texture.detachFromGLContext() }
            runCatching { decoder.texture.attachToGLContext(name) }
            GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, name)
            for ((k, v) in listOf(GLES20.GL_TEXTURE_MIN_FILTER to GLES20.GL_LINEAR, GLES20.GL_TEXTURE_MAG_FILTER to GLES20.GL_LINEAR, GLES20.GL_TEXTURE_WRAP_S to GLES20.GL_CLAMP_TO_EDGE, GLES20.GL_TEXTURE_WRAP_T to GLES20.GL_CLAMP_TO_EDGE)) {
                GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, k, v)
            }
            program = GLES20.glCreateProgram()
            for ((kind, text) in listOf(GLES20.GL_VERTEX_SHADER to VERTEX, GLES20.GL_FRAGMENT_SHADER to FRAGMENT)) {
                val shader = GLES20.glCreateShader(kind)
                GLES20.glShaderSource(shader, text)
                GLES20.glCompileShader(shader)
                GLES20.glAttachShader(program, shader)
            }
            GLES20.glLinkProgram(program)
            GLES20.glClearColor(0f, 0f, 0f, 1f)
        }

        override fun onSurfaceChanged(gl: GL10?, width: Int, height: Int) = GLES20.glViewport(0, 0, width, height)

        override fun onDrawFrame(gl: GL10?) {
            GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT)
            val texture: SurfaceTexture = decoder.texture
            // It is released when the connection ends, maybe right now.
            if (runCatching { texture.updateTexImage() }.isFailure) return
            val picture = decoder.at(texture.timestamp) ?: return
            val (window, display) = place
            // Another display's picture has no place on this one.
            if (window == null || picture.display != display) return
            texture.getTransformMatrix(matrix)
            val a = window.inView(Spot(picture.rect.x, picture.rect.y))
            val b = window.inView(Spot(picture.rect.right, picture.rect.bottom))
            fun x(v: Double) = (v / window.view.width * 2 - 1).toFloat()
            fun y(v: Double) = (1 - v / window.view.height * 2).toFloat()
            corners.position(0)
            corners.put(floatArrayOf(x(a.x), y(a.y), x(b.x), y(a.y), x(a.x), y(b.y), x(b.x), y(b.y)))
            corners.position(0)
            GLES20.glUseProgram(program)
            val at = GLES20.glGetAttribLocation(program, "at")
            val from = GLES20.glGetAttribLocation(program, "from")
            GLES20.glUniformMatrix4fv(GLES20.glGetUniformLocation(program, "turn"), 1, false, matrix, 0)
            GLES20.glActiveTexture(GLES20.GL_TEXTURE0)
            GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, name)
            GLES20.glEnableVertexAttribArray(at)
            GLES20.glEnableVertexAttribArray(from)
            GLES20.glVertexAttribPointer(at, 2, GLES20.GL_FLOAT, false, 0, corners)
            GLES20.glVertexAttribPointer(from, 2, GLES20.GL_FLOAT, false, 0, whole)
            GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4)
        }

        private companion object {
            const val VERTEX = "attribute vec2 at; attribute vec2 from; uniform mat4 turn; varying vec2 v; void main() { gl_Position = vec4(at, 0.0, 1.0); v = (turn * vec4(from, 0.0, 1.0)).xy; }"
            const val FRAGMENT = "#extension GL_OES_EGL_image_external : require\nprecision mediump float; varying vec2 v; uniform samplerExternalOES picture; void main() { gl_FragColor = texture2D(picture, v); }"
        }
    }
}
