package ai.smoo.smoothflow.app.pearls

/**
 * The colours of the world, from apps/smoothflow/Sources/PearlSpace/Look.swift: a warm observatory
 * in the dark, a sunlit studio in the light. Amber is only for a pearl that needs you.
 */
class SpaceLook private constructor(val colors: Map<String, FloatArray>) {
    companion object {
        private fun c(r: Double, g: Double, b: Double) = floatArrayOf(r.toFloat(), g.toFloat(), b.toFloat())

        val DARK = SpaceLook(
            mapOf(
                "skyTop" to c(0.068, 0.060, 0.055), "skyHorizon" to c(0.122, 0.108, 0.096), "skyBottom" to c(0.054, 0.048, 0.044), "fogColor" to c(0.102, 0.091, 0.082),
                "colNeedsYou" to c(0.95, 0.68, 0.18), "colInProgress" to c(0.26, 0.80, 0.58), "colOpen" to c(0.68, 0.63, 0.58), "colClosed" to c(0.34, 0.30, 0.27),
                "colProjectCore" to c(0.74, 0.66, 0.56), "colYouCore" to c(0.99, 0.96, 0.90), "colYouGlow" to c(0.96, 0.89, 0.76), "colCoral" to c(0.88, 0.37, 0.24),
                "colLinkProject" to c(0.86, 0.78, 0.67), "colLinkActive" to c(0.76, 0.70, 0.62), "colLinkClosed" to c(0.42, 0.38, 0.34), "colLinkSelected" to c(0.90, 0.40, 0.26), "colLinkUrgent" to c(0.92, 0.66, 0.20),
            ),
        )
        val LIGHT = SpaceLook(
            mapOf(
                "skyTop" to c(0.976, 0.965, 0.941), "skyHorizon" to c(0.945, 0.929, 0.896), "skyBottom" to c(0.902, 0.878, 0.835), "fogColor" to c(0.945, 0.929, 0.896),
                "colNeedsYou" to c(0.80, 0.49, 0.04), "colInProgress" to c(0.11, 0.56, 0.38), "colOpen" to c(0.48, 0.44, 0.40), "colClosed" to c(0.76, 0.72, 0.67),
                "colProjectCore" to c(0.34, 0.29, 0.25), "colYouCore" to c(0.15, 0.13, 0.11), "colYouGlow" to c(0.24, 0.20, 0.16), "colCoral" to c(0.78, 0.27, 0.14),
                "colLinkProject" to c(0.24, 0.20, 0.17), "colLinkActive" to c(0.34, 0.30, 0.26), "colLinkClosed" to c(0.68, 0.64, 0.58), "colLinkSelected" to c(0.78, 0.27, 0.14), "colLinkUrgent" to c(0.76, 0.47, 0.04),
            ),
        )
    }
}
