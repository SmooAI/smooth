package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.board.Agent
import ai.smoo.smoothflow.app.board.Folder
import ai.smoo.smoothflow.app.board.Project
import ai.smoo.smoothflow.app.flow.FlowAttention
import ai.smoo.smoothflow.app.flow.FlowState
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * The same look as the iPhone app (ios/App/Views/FlowTheme.swift): warm ink in the dark, warm
 * alabaster in the light.
 *
 * - Coral: only the one main action of a screen ("Allow", "Answer", "Send", "Start").
 * - Amber: only "needs you".
 * - Online green: live, working, connected.
 */
data class FlowColors(
    val dark: Boolean,
    val ground: Color,
    val panelGround: Color,
    val surface: Color,
    val surfaceElevated: Color,
    val fieldGround: Color,
    val selection: Color,
    val border: Color,
    val borderStrong: Color,
    val borderFocused: Color,
    val ink: Color,
    val muted: Color,
    val faint: Color,
    val coral: Color,
    val coralWash: Color,
    val coralBorder: Color,
    val amber: Color,
    val amberWash: Color,
    val amberBorder: Color,
    val online: Color,
    val danger: Color,
    val dangerWash: Color,
    val dangerBorder: Color,
    val added: Color,
)

private fun rgb(hex: Long, alpha: Float = 1f) = Color(0xFF000000 or hex).copy(alpha = alpha)

val DarkFlow = FlowColors(
    dark = true,
    ground = rgb(0x171513),
    panelGround = rgb(0x1B1816),
    surface = rgb(0x231F1C),
    surfaceElevated = rgb(0x2C2723),
    fieldGround = rgb(0x1A1715),
    selection = rgb(0xF5EFE6, 0.09f),
    border = rgb(0xF5EFE6, 0.09f),
    borderStrong = rgb(0xF5EFE6, 0.17f),
    borderFocused = rgb(0xF5EFE6, 0.34f),
    ink = rgb(0xEFEAE2),
    muted = rgb(0xA89F94),
    faint = rgb(0x857C72),
    coral = rgb(0xCC5031),
    coralWash = rgb(0xCC5031, 0.14f),
    coralBorder = rgb(0xCC5031, 0.38f),
    amber = rgb(0xE8A62E),
    amberWash = rgb(0xE8A62E, 0.12f),
    amberBorder = rgb(0xE8A62E, 0.38f),
    online = rgb(0x3EB884),
    danger = rgb(0xE05A5A),
    dangerWash = rgb(0xE05A5A, 0.15f),
    dangerBorder = rgb(0xE05A5A, 0.38f),
    added = rgb(0x52C17A),
)

val LightFlow = FlowColors(
    dark = false,
    ground = rgb(0xF5F2EC),
    panelGround = rgb(0xF8F6F1),
    surface = rgb(0xFFFFFF),
    surfaceElevated = rgb(0xEFEBE3),
    fieldGround = rgb(0xFFFFFF),
    selection = rgb(0x1F1B18, 0.075f),
    border = rgb(0x1F1B18, 0.10f),
    borderStrong = rgb(0x1F1B18, 0.18f),
    borderFocused = rgb(0x1F1B18, 0.34f),
    ink = rgb(0x1F1B18),
    muted = rgb(0x635B52),
    faint = rgb(0x91877D),
    coral = rgb(0xBE4424),
    coralWash = rgb(0xBE4424, 0.10f),
    coralBorder = rgb(0xBE4424, 0.30f),
    amber = rgb(0xB57007),
    amberWash = rgb(0xFEF3D6),
    amberBorder = rgb(0xC9840F, 0.40f),
    online = rgb(0x1A8759),
    danger = rgb(0xC43434),
    dangerWash = rgb(0xC43434, 0.10f),
    dangerBorder = rgb(0xC43434, 0.30f),
    added = rgb(0x1C8A4B),
)

private val LocalFlow = staticCompositionLocalOf { LightFlow }

/** `Flow.ink`, `Flow.coral`…: the colours of the mode the phone is in. */
object Flow {
    val colors: FlowColors @Composable @ReadOnlyComposable get() = LocalFlow.current
    val ground @Composable @ReadOnlyComposable get() = colors.ground
    val panelGround @Composable @ReadOnlyComposable get() = colors.panelGround
    val surface @Composable @ReadOnlyComposable get() = colors.surface
    val surfaceElevated @Composable @ReadOnlyComposable get() = colors.surfaceElevated
    val fieldGround @Composable @ReadOnlyComposable get() = colors.fieldGround
    val selection @Composable @ReadOnlyComposable get() = colors.selection
    val border @Composable @ReadOnlyComposable get() = colors.border
    val borderStrong @Composable @ReadOnlyComposable get() = colors.borderStrong
    val borderFocused @Composable @ReadOnlyComposable get() = colors.borderFocused
    val ink @Composable @ReadOnlyComposable get() = colors.ink
    val muted @Composable @ReadOnlyComposable get() = colors.muted
    val faint @Composable @ReadOnlyComposable get() = colors.faint
    val coral @Composable @ReadOnlyComposable get() = colors.coral
    val amber @Composable @ReadOnlyComposable get() = colors.amber
    val amberWash @Composable @ReadOnlyComposable get() = colors.amberWash
    val amberBorder @Composable @ReadOnlyComposable get() = colors.amberBorder
    val online @Composable @ReadOnlyComposable get() = colors.online
    val danger @Composable @ReadOnlyComposable get() = colors.danger
    val dangerWash @Composable @ReadOnlyComposable get() = colors.dangerWash
    val dangerBorder @Composable @ReadOnlyComposable get() = colors.dangerBorder
    val added @Composable @ReadOnlyComposable get() = colors.added

    /** The least a finger needs. */
    val touch = 48.dp
}

/** The text sizes; all in sp, so they follow the phone's font size. */
object Type {
    val pageTitle = TextStyle(fontSize = 22.sp, lineHeight = 28.sp, fontWeight = FontWeight.Bold)
    val heroTitle = TextStyle(fontSize = 20.sp, lineHeight = 25.sp, fontWeight = FontWeight.Bold)
    val title = TextStyle(fontSize = 15.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold)
    val body = TextStyle(fontSize = 16.sp, lineHeight = 22.sp)
    val callout = TextStyle(fontSize = 15.sp, lineHeight = 20.sp)
    val label = TextStyle(fontSize = 13.sp, lineHeight = 18.sp, fontWeight = FontWeight.Medium)
    val caption = TextStyle(fontSize = 12.sp, lineHeight = 16.sp)
    val micro = TextStyle(fontSize = 11.sp, lineHeight = 13.sp)
    val section = TextStyle(fontSize = 12.sp, lineHeight = 16.sp, fontWeight = FontWeight.SemiBold)
    val mono = TextStyle(fontSize = 12.sp, lineHeight = 16.sp, fontFamily = FontFamily.Monospace)
    val monoBody = TextStyle(fontSize = 13.sp, lineHeight = 18.sp, fontFamily = FontFamily.Monospace)
}

/** A state is a shape as well as a colour ([StateIndicator]). */
enum class Indicator {
    ASK, ON, QUIET, DONE, DEAD;

    val color: Color
        @Composable @ReadOnlyComposable get() = when (this) {
            ASK -> Flow.amber
            ON -> Flow.online
            QUIET -> Flow.faint
            DONE -> Flow.muted
            DEAD -> Flow.danger
        }

    companion object {
        fun of(agent: Agent): Indicator = if (!agent.isLive) DONE else if (agent.needsYou) ASK else if (agent.isWorking) ON else QUIET
        fun of(project: Project): Indicator = if (project.needsYou) ASK else if (project.isWorking) ON else if (project.card.isDone) DONE else QUIET
        fun of(folder: Folder): Indicator = if (folder.needsYou) ASK else if (folder.isWorking) ON else QUIET

        fun of(state: FlowState, attention: FlowAttention? = null): Indicator = when (state) {
            FlowState.NEEDS_YOU, FlowState.LIMITED -> ASK
            FlowState.WORKING, FlowState.STARTING -> ON
            FlowState.IDLE -> if (attention?.reason == "held") ASK else QUIET
            FlowState.DONE -> DONE
            FlowState.DEAD -> DEAD
        }
    }
}

/** Material's own parts (sheets, menus, switches, ripples) in the same colours. */
@Composable
fun FlowTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val c = if (dark) DarkFlow else LightFlow
    val base = if (dark) darkColorScheme() else lightColorScheme()
    val scheme = base.copy(
        primary = c.ink,
        onPrimary = c.ground,
        primaryContainer = c.surfaceElevated,
        onPrimaryContainer = c.ink,
        secondary = c.ink,
        onSecondary = c.ground,
        secondaryContainer = c.surfaceElevated,
        onSecondaryContainer = c.ink,
        tertiary = c.ink,
        background = c.ground,
        onBackground = c.ink,
        surface = c.ground,
        onSurface = c.ink,
        surfaceVariant = c.surfaceElevated,
        onSurfaceVariant = c.muted,
        surfaceContainerLowest = c.ground,
        surfaceContainerLow = c.ground,
        surfaceContainer = c.surface,
        surfaceContainerHigh = c.surfaceElevated,
        surfaceContainerHighest = c.surfaceElevated,
        surfaceTint = Color.Transparent,
        outline = c.borderStrong,
        outlineVariant = c.border,
        error = c.danger,
        onError = Color.White,
    )
    CompositionLocalProvider(LocalFlow provides c) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}
