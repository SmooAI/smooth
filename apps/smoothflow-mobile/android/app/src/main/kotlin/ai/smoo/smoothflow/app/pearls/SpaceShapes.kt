package ai.smoo.smoothflow.app.pearls

import java.nio.ByteBuffer
import java.nio.ByteOrder

/** What the graphics chip gets: one record for every body and one for every ribbon between them. */
class SpaceShapes private constructor(val bodies: ByteBuffer, val bodyCount: Int, val ribbons: ByteBuffer, val ribbonCount: Int) {
    companion object {
        /** Four floats and four whole numbers. */
        const val BODY = 32

        /** Eight floats and four whole numbers. */
        const val RIBBON = 48

        // Flags of a body, as pearl.frag reads them.
        const val SELECTED = 1
        const val MATCH = 4
        const val DIMMED = 8
        const val URGENT = 16

        // Flags of a ribbon, as link.frag reads them.
        const val LIVE = 1
        const val TOUCHES_NEEDS_YOU = 2
        const val TOUCHES_SELECTED = 4
        const val TOUCHES_MATCH = 8
        const val OUT_OF_FOCUS = 16
        const val CROSSES = 32
        const val FROM_YOU = 64

        fun of(layout: SpaceLayout, state: SpaceState): SpaceShapes {
            val near = state.pearl?.let(layout::neighbours).orEmpty()
            val hasFocus = state.pearl != null || state.matches.isNotEmpty()
            val lit = mutableSetOf<Int>()
            (near + listOfNotNull(state.pearl) + state.matches).forEach { lit += layout.pearls[it].project }
            state.project?.let { p -> lit += layout.projects[p].let { it.children + listOfNotNull(it.parent) + p } }

            val bodies = room((1 + layout.projects.size + layout.pearls.size) * BODY)
            bodies.put(Vec3.ZERO, SpaceLayout.YOU_RADIUS).putInt(5).putInt(if (hasFocus) DIMMED else 0).putInt(0xA51A70BE.toInt()).putInt(0)
            for (p in layout.projects) {
                val flags = (if (state.project == p.index) SELECTED else 0) or (if (hasFocus && p.index !in lit) DIMMED else 0)
                bodies.put(p.center, p.coreRadius).putInt(4).putInt(flags).putInt(p.index * 0x9E3779B1.toInt()).putInt(0)
            }
            for (p in layout.pearls) {
                val isSelected = state.pearl == p.index
                val isMatch = p.index in state.matches
                val isLit = isSelected || isMatch || p.index in near
                if (!state.showsClosed && p.pearl.isFinished && !isLit) continue
                val flags = (if (isSelected) SELECTED else 0) or (if (isMatch) MATCH else 0) or (if (hasFocus && !isLit) DIMMED else 0) or (if (p.isUrgent && !p.needsYou) URGENT else 0)
                bodies.put(p.position, p.radius).putInt(p.shape.ordinal).putInt(flags).putInt(p.seed.toInt()).putInt(0)
            }

            val ribbons = room((layout.projects.size + layout.links.size) * RIBBON)
            for (p in layout.projects) {
                val from = p.parent?.let { layout.projects[it].center } ?: Vec3.ZERO
                val touches = state.project != null && (p.index == state.project || p.parent == state.project)
                val flags = LIVE or (if (p.parent == null) FROM_YOU else 0) or (if (touches) TOUCHES_SELECTED else 0) or (if (hasFocus && p.index !in lit) OUT_OF_FOCUS else 0)
                ribbons.put(from, (from.distance(p.center) * 0.09f).coerceIn(2.2f, 13f))
                ribbons.put(p.center, if (p.parent == null) 0.68f else if (p.depth == 2) 0.36f else 0.24f)
                ribbons.putInt(flags).putInt(0).putInt(0).putInt(0)
            }
            for (l in layout.links) {
                val touchesSelected = state.pearl == l.from || state.pearl == l.to
                val touchesMatch = l.from in state.matches || l.to in state.matches
                if (!state.showsClosed && !l.isLive && !touchesSelected && !touchesMatch) continue
                val from = layout.pearls[l.from].position
                val to = layout.pearls[l.to].position
                val far = from.distance(to)
                val lift = if (l.crosses) (far * 0.22f + (l.from * 31 + l.to * 17) % 11 * 1.4f).coerceIn(7f, 36f) else (far * 0.14f).coerceIn(0.85f, 6.2f)
                val width = when {
                    touchesSelected -> if (l.crosses) 0.20f else 0.16f
                    l.touchesNeedsYou && l.kind == LinkKind.BLOCKS -> 0.14f
                    l.crosses -> 0.08f
                    l.kind == LinkKind.BLOCKS -> if (l.isLive) 0.11f else 0.06f
                    else -> if (l.isLive) 0.075f else 0.05f
                }
                val flags = (if (l.isLive) LIVE else 0) or (if (l.touchesNeedsYou) TOUCHES_NEEDS_YOU else 0) or (if (touchesSelected) TOUCHES_SELECTED else 0) or
                    (if (touchesMatch) TOUCHES_MATCH else 0) or (if (hasFocus && !touchesSelected && !touchesMatch) OUT_OF_FOCUS else 0) or (if (l.crosses) CROSSES else 0)
                ribbons.put(from, lift).put(to, width).putInt(flags).putInt(l.kind.code).putInt(0).putInt(0)
            }
            return SpaceShapes(bodies, bodies.position() / BODY, ribbons, ribbons.position() / RIBBON).also { bodies.flip(); ribbons.flip() }
        }

        private fun room(bytes: Int) = ByteBuffer.allocateDirect(bytes).order(ByteOrder.nativeOrder())
        private fun ByteBuffer.put(at: Vec3, w: Float) = putFloat(at.x).putFloat(at.y).putFloat(at.z).putFloat(w)
    }
}
