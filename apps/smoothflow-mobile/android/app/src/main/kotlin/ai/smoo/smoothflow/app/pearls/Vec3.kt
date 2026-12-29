package ai.smoo.smoothflow.app.pearls

import kotlin.math.asin
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.math.tan

data class Vec3(val x: Float, val y: Float, val z: Float) {
    val length: Float get() = sqrt(this dot this)

    operator fun plus(o: Vec3) = Vec3(x + o.x, y + o.y, z + o.z)
    operator fun minus(o: Vec3) = Vec3(x - o.x, y - o.y, z - o.z)
    operator fun times(f: Float) = Vec3(x * f, y * f, z * f)
    operator fun div(f: Float) = Vec3(x / f, y / f, z / f)
    operator fun unaryMinus() = Vec3(-x, -y, -z)
    infix fun dot(o: Vec3) = x * o.x + y * o.y + z * o.z
    infix fun cross(o: Vec3) = Vec3(y * o.z - z * o.y, z * o.x - x * o.z, x * o.y - y * o.x)
    fun distance(o: Vec3) = (this - o).length

    /** As long as 1, or [orElse] when it points nowhere. */
    fun normalized(orElse: Vec3 = X): Vec3 = length.let { if (it > 1e-6f) this / it else orElse }

    companion object {
        val ZERO = Vec3(0f, 0f, 0f)
        val X = Vec3(1f, 0f, 0f)
        val Y = Vec3(0f, 1f, 0f)
    }
}

/** Where somebody stands and looks. */
data class CameraPose(val position: Vec3, val yaw: Float, val pitch: Float) {
    val forward: Vec3 get() = Vec3(sin(yaw) * cos(pitch), sin(pitch), -cos(yaw) * cos(pitch)).normalized()
    val right: Vec3 get() = (forward cross Vec3.Y).normalized()
    val up: Vec3 get() = (right cross forward).normalized()

    /** Column by column, as OpenGL wants it. */
    fun viewMatrix(): FloatArray {
        val f = forward
        val r = right
        val u = up
        return floatArrayOf(r.x, u.x, -f.x, 0f, r.y, u.y, -f.y, 0f, r.z, u.z, -f.z, 0f, -(r dot position), -(u dot position), f dot position, 1f)
    }

    companion object {
        /** How much is seen from top to bottom, in radians. */
        const val FIELD = 0.88f
        const val NEAR = 0.4f
        const val FAR = 1400f

        fun looking(from: Vec3, at: Vec3): CameraPose {
            val d = (at - from).normalized()
            return CameraPose(from, atan2(d.x, -d.z), asin(d.y.coerceIn(-0.98f, 0.98f)))
        }

        fun perspective(aspect: Float): FloatArray {
            val ys = 1 / tan(FIELD / 2)
            return floatArrayOf(ys / maxOf(0.1f, aspect), 0f, 0f, 0f, 0f, ys, 0f, 0f, 0f, 0f, (FAR + NEAR) / (NEAR - FAR), -1f, 0f, 0f, 2 * FAR * NEAR / (NEAR - FAR), 0f)
        }
    }
}

/** A place on the screen, in dp, and how far away what is there is. */
data class Spot(val x: Float, val y: Float, val depth: Float)

/** Puts the world on a screen of [width] by [height] dp. The camera is worked out once, for thousands of points. */
class Lens(pose: CameraPose, private val width: Float, private val height: Float) {
    private val eye = pose.position
    private val forward = pose.forward
    private val right = pose.right
    private val up = pose.up
    private val slope = tan(CameraPose.FIELD / 2)
    private val aspect = maxOf(0.1f, width / maxOf(1f, height))

    /** Null when it is behind, or too far to be drawn. */
    fun spot(at: Vec3): Spot? {
        if (width <= 1 || height <= 1) return null
        val dx = at.x - eye.x
        val dy = at.y - eye.y
        val dz = at.z - eye.z
        val depth = dx * forward.x + dy * forward.y + dz * forward.z
        if (depth <= CameraPose.NEAR || depth > CameraPose.FAR) return null
        val x = (dx * right.x + dy * right.y + dz * right.z) / (depth * slope * aspect)
        val y = (dx * up.x + dy * up.y + dz * up.z) / (depth * slope)
        return Spot((x * 0.5f + 0.5f) * width, (0.5f - y * 0.5f) * height, depth)
    }

    /** Which way a finger at this place points. */
    fun ray(x: Float, y: Float): Vec3 =
        (forward + right * ((x / width * 2 - 1) * aspect * slope) + up * ((1 - y / height * 2) * slope)).normalized()
}

/** From one place to another; times are in seconds. */
class CameraFlight(private val from: CameraPose, private val to: CameraPose, private val start: Double, private val duration: Double, private val landsSoftly: Boolean = false) {
    fun at(now: Double): Pair<CameraPose, Boolean> {
        if (duration <= 0.001) return to to true
        val raw = ((now - start) / duration).coerceIn(0.0, 1.0).toFloat()
        val t = if (landsSoftly) 1 - (1 - raw) * (1 - raw) * (1 - raw) else raw * raw * raw * (raw * (raw * 6 - 15) + 10)
        if (raw >= 1) return to to true
        var turn = to.yaw - from.yaw
        while (turn > PI) turn -= 2 * PI
        while (turn < -PI) turn += 2 * PI
        return CameraPose(from.position + (to.position - from.position) * t, from.yaw + turn * t, from.pitch + (to.pitch - from.pitch) * t) to false
    }

    private companion object {
        const val PI = Math.PI.toFloat()
    }
}
