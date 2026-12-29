package ai.smoo.smoothflow.app.ui

import android.provider.Settings
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.max

// The Aurora "orbital comet", drawn natively in Compose.
//
// A thin ring with a comet arc riding it: the tail fades in teal, warms through gold and lands on
// a coral head. Small spinners (buttons, inline rows) draw in the content color instead, so they
// sit quietly on any button. The tone follows the size the spinner is drawn at.
//
// - "Remove animations" (animator duration scale 0): the comet is replaced by a still, beaded ring
//   that breathes in opacity: activity without rotation.
// - TalkBack reads one indeterminate progress node, "Loading" by default.

enum class AuroraSpinnerTone {
    /** Teal → gold → coral comet. The default from [AuroraSpinnerSpec.AURORA_MIN_DP] up. */
    Aurora,

    /** The content color. The default below it. */
    Current,
}

/** The spinner's geometry and timing, shared with the web and iOS spinners. */
object AuroraSpinnerSpec {
    /** From this diameter (dp) a spinner reads as a standalone loader and carries the spectrum. */
    const val AURORA_MIN_DP = 20f
    const val ROTATION_MILLIS = 1_000L
    const val PULSE_MILLIS = 2_000L
    const val PULSE_MIN_ALPHA = 0.5f
    const val TRACK_ALPHA = 0.15f

    /** The still ring is cut into this many beads, each 20° of a 30° slot. */
    const val BEAD_COUNT = 12
    const val BEAD_SWEEP = 20f

    /** The ring is 12% of the diameter thick, and never thinner than 2dp. */
    const val RING_FRACTION = 0.12f
    const val MIN_RING_DP = 2f

    fun defaultTone(diameterDp: Float): AuroraSpinnerTone = if (diameterDp >= AURORA_MIN_DP) AuroraSpinnerTone.Aurora else AuroraSpinnerTone.Current

    fun ringWidth(diameter: Float, minWidth: Float): Float = max(diameter * RING_FRACTION, minWidth)

    /** The comet's clockwise angle, in degrees, [elapsedMillis] in. */
    fun rotationDegrees(elapsedMillis: Long): Float = Math.floorMod(elapsedMillis, ROTATION_MILLIS) * 360f / ROTATION_MILLIS

    /** The still ring's alpha, [elapsedMillis] in: 1 → 0.5 → 1 on a cosine. */
    fun pulseAlpha(elapsedMillis: Long): Float {
        val phase = Math.floorMod(elapsedMillis, PULSE_MILLIS).toDouble() / PULSE_MILLIS
        val wave = ((1 + cos(2 * PI * phase)) / 2).toFloat()
        return PULSE_MIN_ALPHA + (1 - PULSE_MIN_ALPHA) * wave
    }

    /** True when the system's animator duration scale is 0 ("Remove animations"). */
    fun reduceMotion(animatorDurationScale: Float): Boolean = animatorDurationScale == 0f
}

/** The three spectrum stops the spinner spends. */
private object AuroraPalette {
    val Heat0 = Color(0xFF00A6A6)
    val Heat3 = Color(0xFFF49F0A)
    val Heat5 = Color(0xFFFF6B6C)
}

/**
 * The Aurora loading spinner.
 *
 * @param size the diameter, used unless [modifier] already sizes it. 40dp, Material's own default.
 * @param tone [AuroraSpinnerTone.Aurora] or [AuroraSpinnerTone.Current]; defaults by drawn size.
 * @param color the [AuroraSpinnerTone.Current] color and the track's; defaults to the content color.
 * @param label what TalkBack reads.
 */
@Composable
fun AuroraSpinner(
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
    tone: AuroraSpinnerTone? = null,
    color: Color = Color.Unspecified,
    label: String = "Loading",
) {
    val ink = if (color == Color.Unspecified) LocalContentColor.current else color
    val reduceMotion = rememberReduceMotion()
    val elapsed = rememberElapsedMillis()
    Canvas(
        modifier
            .clearAndSetSemantics {
                contentDescription = label
                progressBarRangeInfo = ProgressBarRangeInfo.Indeterminate
            }.size(size),
    ) {
        val t = tone ?: AuroraSpinnerSpec.defaultTone(this.size.minDimension.toDp().value)
        drawAuroraSpinner(t, ink, reduceMotion, elapsed.value)
    }
}

@Composable
private fun rememberReduceMotion(): Boolean {
    val context = LocalContext.current
    return remember(context) {
        AuroraSpinnerSpec.reduceMotion(Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f))
    }
}

// Read only inside the draw lambda, so each frame redraws the canvas without
// recomposing. The infinite frame clock lets Compose UI tests go idle.
@Composable
private fun rememberElapsedMillis(): State<Long> =
    produceState(0L) {
        val start = withInfiniteAnimationFrameMillis { it }
        while (true) {
            withInfiniteAnimationFrameMillis { value = it - start }
        }
    }

private fun DrawScope.drawAuroraSpinner(
    tone: AuroraSpinnerTone,
    ink: Color,
    reduceMotion: Boolean,
    elapsedMillis: Long,
) {
    val diameter = size.minDimension
    val width = AuroraSpinnerSpec.ringWidth(diameter, AuroraSpinnerSpec.MIN_RING_DP.dp.toPx())
    val radius = (diameter - width) / 2
    val arcTopLeft = Offset(center.x - radius, center.y - radius)
    val arcSize = Size(radius * 2, radius * 2)
    val stroke = Stroke(width)

    // Track: a faint ring that keeps the shape legible on any ground.
    drawCircle(ink.copy(alpha = ink.alpha * AuroraSpinnerSpec.TRACK_ALPHA), radius, center, style = stroke)

    if (reduceMotion) {
        // A still, beaded ring that breathes instead of spinning. The aurora
        // sweep starts at 140° from 12 o'clock, like the orbital-ring avatar.
        val alpha = AuroraSpinnerSpec.pulseAlpha(elapsedMillis)
        rotate(50f) {
            val brush =
                when (tone) {
                    AuroraSpinnerTone.Aurora ->
                        Brush.sweepGradient(listOf(AuroraPalette.Heat0, AuroraPalette.Heat3, AuroraPalette.Heat5, AuroraPalette.Heat0), center)
                    AuroraSpinnerTone.Current -> Brush.sweepGradient(listOf(ink, ink), center)
                }
            val slot = 360f / AuroraSpinnerSpec.BEAD_COUNT
            for (bead in 0 until AuroraSpinnerSpec.BEAD_COUNT) {
                drawArc(brush, bead * slot, AuroraSpinnerSpec.BEAD_SWEEP, false, arcTopLeft, arcSize, alpha, stroke)
            }
        }
        return
    }

    // Comet: tail to head, clockwise. A sweep gradient starts at 3 o'clock, so
    // turn the frame back a quarter to start the tail (and land the head) at 12.
    rotate(AuroraSpinnerSpec.rotationDegrees(elapsedMillis) - 90f) {
        val (brush, head) =
            when (tone) {
                AuroraSpinnerTone.Aurora ->
                    Brush.sweepGradient(
                        0f to AuroraPalette.Heat0.copy(alpha = 0f),
                        70f / 360f to AuroraPalette.Heat0.copy(alpha = 0f),
                        130f / 360f to AuroraPalette.Heat0.copy(alpha = 0.35f),
                        200f / 360f to AuroraPalette.Heat0,
                        290f / 360f to AuroraPalette.Heat3,
                        1f to AuroraPalette.Heat5,
                        center = center,
                    ) to AuroraPalette.Heat5
                AuroraSpinnerTone.Current ->
                    Brush.sweepGradient(
                        0f to ink.copy(alpha = 0f),
                        90f / 360f to ink.copy(alpha = 0f),
                        180f / 360f to ink.copy(alpha = ink.alpha * 0.45f),
                        300f / 360f to ink,
                        1f to ink,
                        center = center,
                    ) to ink
            }
        drawArc(brush, 0f, 360f, false, arcTopLeft, arcSize, style = stroke)
        drawCircle(head, width / 2, Offset(center.x + radius, center.y))
    }
}
