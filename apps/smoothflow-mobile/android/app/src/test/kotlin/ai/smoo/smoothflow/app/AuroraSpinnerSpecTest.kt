package ai.smoo.smoothflow.app.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

// SMOODEV-4102: the native spinner keeps the web spinner's geometry and timing.
// Compiled into each app's unit tests next to the shared AuroraSpinner.kt.
class AuroraSpinnerSpecTest {
    @Test
    fun standaloneSizesCarryTheSpectrumAndInlineSizesDoNot() {
        assertEquals(AuroraSpinnerTone.Current, AuroraSpinnerSpec.defaultTone(14f))
        assertEquals(AuroraSpinnerTone.Current, AuroraSpinnerSpec.defaultTone(19.9f))
        assertEquals(AuroraSpinnerTone.Aurora, AuroraSpinnerSpec.defaultTone(20f))
        assertEquals(AuroraSpinnerTone.Aurora, AuroraSpinnerSpec.defaultTone(40f))
    }

    @Test
    fun ringIsTwelvePercentOfTheDiameterButNeverThinnerThanTheMinimum() {
        assertEquals(40f * 0.12f, AuroraSpinnerSpec.ringWidth(40f, 2f), 0.0001f)
        assertEquals(2f, AuroraSpinnerSpec.ringWidth(12f, 2f), 0.0001f)
        assertEquals(6f, AuroraSpinnerSpec.ringWidth(16f, 6f), 0.0001f)
    }

    @Test
    fun cometTurnsOnceASecondClockwise() {
        assertEquals(0f, AuroraSpinnerSpec.rotationDegrees(0), 0.0001f)
        assertEquals(90f, AuroraSpinnerSpec.rotationDegrees(250), 0.0001f)
        assertEquals(180f, AuroraSpinnerSpec.rotationDegrees(10_500), 0.0001f)
        assertEquals(270f, AuroraSpinnerSpec.rotationDegrees(-250), 0.0001f)
    }

    @Test
    fun stillRingBreathesFromFullToHalfOverTwoSeconds() {
        assertEquals(1f, AuroraSpinnerSpec.pulseAlpha(0), 0.0001f)
        assertEquals(0.5f, AuroraSpinnerSpec.pulseAlpha(1_000), 0.0001f)
        assertEquals(1f, AuroraSpinnerSpec.pulseAlpha(2_000), 0.0001f)
        for (ms in 0L..2_000L step 50) {
            val alpha = AuroraSpinnerSpec.pulseAlpha(ms)
            assertTrue("alpha $alpha at $ms ms", alpha in 0.4999f..1.0001f)
        }
    }

    @Test
    fun onlyRemovedAnimationsCountAsReducedMotion() {
        assertTrue(AuroraSpinnerSpec.reduceMotion(0f))
        assertFalse(AuroraSpinnerSpec.reduceMotion(0.5f))
        assertFalse(AuroraSpinnerSpec.reduceMotion(1f))
    }
}
