package ai.smoo.smoothflow.app.terminal

import android.content.Context
import android.graphics.Paint
import android.graphics.Typeface
import kotlin.math.ceil

/**
 * The terminal font (th-ce191b), same rule as iOS `TerminalFont`: SmoothFlow ships
 * **JetBrainsMono Nerd Font** (OFL) — the very files in `ios/App/Fonts`, copied into the APK's
 * assets at build time (app/build.gradle.kts) — so starship/Claude Code glyphs render. If an
 * asset is missing the platform monospace face stands in.
 *
 * Size: the in-app pinch size wins, else [DEFAULT_SIZE] (sp, so it follows the system scale).
 */
object TerminalFont {
    const val DEFAULT_SIZE = 11f
    const val MIN_SIZE = 7f
    const val MAX_SIZE = 28f
    private const val PREFS = "smoothflow.terminal"
    private const val KEY_SIZE = "fontSize"

    class Faces(val regular: Typeface, val bold: Typeface, val italic: Typeface, val boldItalic: Typeface) {
        fun of(bold: Boolean, italic: Boolean): Typeface = when {
            bold && italic -> boldItalic
            bold -> this.bold
            italic -> this.italic
            else -> regular
        }
    }

    @Volatile private var faces: Faces? = null

    fun faces(context: Context): Faces = faces ?: synchronized(this) {
        faces ?: load(context.applicationContext).also { faces = it }
    }

    private fun load(context: Context): Faces {
        fun asset(name: String): Typeface? = runCatching { Typeface.createFromAsset(context.assets, "fonts/$name.ttf") }.getOrNull()
        val regular = asset("JetBrainsMonoNerdFont-Regular") ?: Typeface.MONOSPACE
        val bold = asset("JetBrainsMonoNerdFont-Bold") ?: Typeface.create(regular, Typeface.BOLD)
        val italic = asset("JetBrainsMonoNerdFont-Italic") ?: Typeface.create(regular, Typeface.ITALIC)
        val boldItalic = asset("JetBrainsMonoNerdFont-BoldItalic") ?: Typeface.create(bold, Typeface.ITALIC)
        return Faces(regular, bold, italic, boldItalic)
    }

    /** Pinch steps land on half points, inside [MIN_SIZE]..[MAX_SIZE]. */
    fun clamp(size: Float): Float = (Math.round(size * 2f) / 2f).coerceIn(MIN_SIZE, MAX_SIZE)

    fun savedSize(context: Context): Float =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getFloat(KEY_SIZE, DEFAULT_SIZE).let(::clamp)

    fun saveSize(context: Context, size: Float) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putFloat(KEY_SIZE, clamp(size)).apply()
    }
}

/** One cell's pixel box for a text size, measured from the regular face. */
data class CellMetrics(val width: Float, val height: Float, val baseline: Float, val textSize: Float) {
    /** How many whole cells fit in a `widthPx × heightPx` box. */
    fun grid(widthPx: Float, heightPx: Float): Pair<Int, Int> =
        (widthPx / width).toInt().coerceAtLeast(1) to (heightPx / height).toInt().coerceAtLeast(1)

    companion object {
        fun measure(face: Typeface, textSizePx: Float): CellMetrics {
            val p = Paint().apply {
                typeface = face
                textSize = textSizePx
            }
            val fm = p.fontMetrics
            val h = ceil(fm.descent - fm.ascent)
            return CellMetrics(p.measureText("M"), h, -fm.ascent, textSizePx)
        }
    }
}
