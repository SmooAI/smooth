package ai.smoo.smoothflow.app.pearls

import android.annotation.SuppressLint
import android.app.ActivityManager
import android.content.Context
import android.opengl.GLSurfaceView
import android.view.Choreographer

/**
 * The picture itself. It draws when there is something new and, only while the camera flies, once
 * for every frame of the screen: a still picture costs nothing.
 */
@SuppressLint("ViewConstructor")
class SpaceSurface(context: Context, private val controller: SpaceController, onDrawn: () -> Unit, onProblem: () -> Unit) : GLSurfaceView(context) {
    private val renderer = SpaceRenderer(context.assets, controller.layout, { post(onDrawn) }, { post(onProblem) })
    private val clock = Choreographer.getInstance()
    private var isWaiting = false
    private val onFrame = Choreographer.FrameCallback { nanos ->
        isWaiting = false
        controller.tick(nanos / 1e9)
        show()
    }

    var isDark = false
        set(value) {
            field = value
            show()
        }

    init {
        setEGLContextClientVersion(3)
        setEGLConfigChooser(8, 8, 8, 0, 24, 0)
        preserveEGLContextOnPause = true
        setRenderer(renderer)
        renderMode = RENDERMODE_WHEN_DIRTY
    }

    // Another surface may have taken over before this one is let go.
    private val drawMe: () -> Unit = { show() }

    // Not called draw: a View has that already.
    private fun show() {
        renderer.frame = SpaceRenderer.Frame(controller.pose, controller.state(isDark))
        requestRender()
        if (controller.isMoving && !isWaiting && isAttachedToWindow) {
            isWaiting = true
            clock.postFrameCallback(onFrame)
        }
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        // Every point is a small calculation of its own: two for each dp are sharp enough, and half the work of three.
        val scale = minOf(1f, 2 / resources.displayMetrics.density)
        if (w > 0 && h > 0) holder.setFixedSize((w * scale).toInt(), (h * scale).toInt())
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        controller.onDraw = drawMe
        show()
    }

    override fun onDetachedFromWindow() {
        if (controller.onDraw === drawMe) controller.onDraw = {}
        clock.removeFrameCallback(onFrame)
        isWaiting = false
        super.onDetachedFromWindow()
    }

    companion object {
        /** Whether this phone can draw them (OpenGL ES 3.0). */
        fun isPossible(context: Context): Boolean = context.getSystemService(ActivityManager::class.java).deviceConfigurationInfo.reqGlEsVersion >= 0x30000
    }
}
