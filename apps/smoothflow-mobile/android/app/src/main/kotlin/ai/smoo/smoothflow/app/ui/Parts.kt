package ai.smoo.smoothflow.app.ui

import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Error
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

/** Diamond = needs you, dot = working, ring = quiet, tick = done, cross = dead. Beside words that say it, so TalkBack skips it. */
@Composable
fun StateIndicator(kind: Indicator, modifier: Modifier = Modifier, size: Dp = 14.dp) {
    val tint = kind.color
    Canvas(modifier.size(size).clearAndSetSemantics {}) {
        val c = center
        when (kind) {
            Indicator.ASK -> {
                val side = 7.5.dp.toPx()
                rotate(45f) { drawRoundRect(tint, Offset(c.x - side / 2, c.y - side / 2), Size(side, side), CornerRadius(1.8.dp.toPx())) }
            }
            Indicator.ON -> drawCircle(tint, 4.dp.toPx())
            Indicator.QUIET -> drawCircle(tint, 3.2.dp.toPx(), style = Stroke(1.6.dp.toPx()))
            Indicator.DONE -> {
                val u = 1.dp.toPx()
                val thick = 2 * u
                drawLine(tint, Offset(c.x - 4 * u, c.y + 0.2f * u), Offset(c.x - 1.2f * u, c.y + 3 * u), thick, StrokeCap.Round)
                drawLine(tint, Offset(c.x - 1.2f * u, c.y + 3 * u), Offset(c.x + 4 * u, c.y - 3.2f * u), thick, StrokeCap.Round)
            }
            Indicator.DEAD -> {
                val r = 3.4.dp.toPx()
                drawLine(tint, Offset(c.x - r, c.y - r), Offset(c.x + r, c.y + r), 2.dp.toPx(), StrokeCap.Round)
                drawLine(tint, Offset(c.x + r, c.y - r), Offset(c.x - r, c.y + r), 2.dp.toPx(), StrokeCap.Round)
            }
        }
    }
}

@Composable
fun Hairline(modifier: Modifier = Modifier) = HorizontalDivider(modifier, thickness = Dp.Hairline, color = Flow.border)

/** The small heading over a group. */
@Composable
fun SectionHeader(text: String, modifier: Modifier = Modifier) =
    Text(text.uppercase(), modifier.semantics { heading() }, style = Type.section, color = Flow.muted)

enum class Tone { STANDARD, ATTENTION, RECESSED }

/** Something raised, with a thin edge. The amber one is only for "needs you". */
@Composable
fun FlowCard(
    modifier: Modifier = Modifier,
    tone: Tone = Tone.STANDARD,
    padding: Dp = 14.dp,
    onClick: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val shape = RoundedCornerShape(12.dp)
    val fill = when (tone) {
        Tone.STANDARD -> Flow.surface
        Tone.ATTENTION -> Flow.amberWash
        Tone.RECESSED -> Flow.fieldGround
    }
    Column(
        modifier
            .fillMaxWidth()
            .clip(shape)
            .background(fill)
            .border(BorderStroke(1.dp, if (tone == Tone.ATTENTION) Flow.amberBorder else Flow.border), shape)
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(padding),
        content = content,
    )
}

private val buttonShape = RoundedCornerShape(12.dp)
private val buttonPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp)

/** The one main action of a screen. */
@Composable
fun PrimaryButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, icon: ImageVector? = null) =
    Button(
        onClick,
        modifier.heightIn(min = Flow.touch),
        enabled = enabled,
        shape = buttonShape,
        colors = ButtonDefaults.buttonColors(Flow.coral, Color.White, Flow.fieldGround, Flow.faint),
        border = if (enabled) null else BorderStroke(1.dp, Flow.border),
        elevation = null,
        contentPadding = buttonPadding,
    ) { ButtonLabel(text, icon, Type.title) }

@Composable
fun SecondaryButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, icon: ImageVector? = null) =
    Button(
        onClick,
        modifier.heightIn(min = Flow.touch),
        enabled = enabled,
        shape = buttonShape,
        colors = ButtonDefaults.buttonColors(Flow.surfaceElevated, Flow.ink, Flow.surfaceElevated, Flow.faint),
        border = BorderStroke(1.dp, Flow.borderStrong),
        elevation = null,
        contentPadding = buttonPadding,
    ) { ButtonLabel(text, icon, Type.callout.copy(fontWeight = FontWeight.Medium)) }

@Composable
fun DestructiveButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true) =
    Button(
        onClick,
        modifier.heightIn(min = Flow.touch),
        enabled = enabled,
        shape = buttonShape,
        colors = ButtonDefaults.buttonColors(Flow.surface, Flow.danger, Flow.surface, Flow.faint),
        border = BorderStroke(1.dp, if (enabled) Flow.dangerBorder else Flow.border),
        elevation = null,
        contentPadding = buttonPadding,
    ) { ButtonLabel(text, null, Type.callout.copy(fontWeight = FontWeight.Medium)) }

/** A word to tap: Skip, Done, Turn on. */
@Composable
fun QuietButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, color: Color = Flow.muted, enabled: Boolean = true) =
    TextButton(onClick, modifier.heightIn(min = Flow.touch), enabled = enabled, colors = ButtonDefaults.textButtonColors(contentColor = color, disabledContentColor = Flow.faint)) {
        Text(text, style = Type.callout.copy(fontWeight = FontWeight.Medium))
    }

@Composable
private fun ButtonLabel(text: String, icon: ImageVector?, style: TextStyle) {
    if (icon != null) {
        Icon(icon, null, Modifier.size(18.dp))
        Spacer(Modifier.width(8.dp))
    }
    Text(text, style = style, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

/** A square button with a picture: send, attach, the terminal's keys. */
@Composable
fun SquareButton(icon: ImageVector, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, main: Boolean = false) {
    val shape = RoundedCornerShape(12.dp)
    Box(
        modifier
            .size(Flow.touch)
            .clip(shape)
            .background(if (main && enabled) Flow.coral else Flow.surfaceElevated)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, label, Modifier.size(20.dp), tint = if (!enabled) Flow.faint else if (main) Color.White else Flow.ink)
    }
}

/** A round choice in a row of them. */
@Composable
fun Pill(text: String, selected: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, leading: (@Composable () -> Unit)? = null) {
    Row(
        modifier
            .heightIn(min = Flow.touch)
            .padding(vertical = 4.dp)
            .clip(CircleShape)
            .background(if (selected) Flow.surfaceElevated else Color.Transparent)
            .border(1.dp, if (selected) Flow.borderStrong else Color.Transparent, CircleShape)
            .clickable(enabled = enabled, role = Role.Tab, onClick = onClick)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        leading?.invoke()
        Text(text, style = Type.label, color = if (!enabled) Flow.faint else if (selected) Flow.ink else Flow.muted, maxLines = 1)
    }
}

@Composable
fun FlowField(
    value: String,
    onValueChange: (String) -> Unit,
    hint: String,
    modifier: Modifier = Modifier,
    style: TextStyle = Type.callout,
    singleLine: Boolean = false,
    minLines: Int = 1,
    maxLines: Int = if (singleLine) 1 else 4,
    keyboard: KeyboardOptions = KeyboardOptions.Default,
    actions: KeyboardActions = KeyboardActions.Default,
    /** Where the words go, for a tag of the field itself. */
    field: Modifier = Modifier,
) {
    val interaction = remember { MutableInteractionSource() }
    val focused by interaction.collectIsFocusedAsState()
    val shape = RoundedCornerShape(12.dp)
    BasicTextField(
        value,
        onValueChange,
        modifier.then(field),
        textStyle = style.copy(color = Flow.ink),
        singleLine = singleLine,
        minLines = minLines,
        maxLines = maxLines,
        keyboardOptions = keyboard,
        keyboardActions = actions,
        interactionSource = interaction,
        cursorBrush = SolidColor(Flow.coral),
        decorationBox = { inner ->
            Box(
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = Flow.touch)
                    .clip(shape)
                    .background(Flow.fieldGround)
                    .border(1.dp, if (focused) Flow.borderFocused else Flow.borderStrong, shape)
                    .padding(horizontal = 12.dp, vertical = 12.dp),
                contentAlignment = if (minLines > 1) Alignment.TopStart else Alignment.CenterStart,
            ) {
                if (value.isEmpty()) Text(hint, style = style, color = Flow.muted, maxLines = if (singleLine) 1 else 3, overflow = TextOverflow.Ellipsis)
                inner()
            }
        },
    )
}

/** What went wrong, with the engine's words, until dismissed. Never amber. */
@Composable
fun InlineError(message: String, modifier: Modifier = Modifier, tag: String = "", dismissTag: String = "", onDismiss: (() -> Unit)? = null) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        modifier
            .fillMaxWidth()
            .clip(shape)
            .background(Flow.dangerWash)
            .border(1.dp, Flow.dangerBorder, shape)
            .padding(start = 12.dp, end = if (onDismiss == null) 12.dp else 0.dp)
            .padding(vertical = if (onDismiss == null) 10.dp else 0.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(Icons.Default.Error, null, Modifier.size(18.dp), tint = Flow.danger)
        Text(message, Modifier.weight(1f).testTag(tag), style = Type.label.copy(fontWeight = FontWeight.Normal), color = Flow.ink)
        if (onDismiss != null) {
            IconButton(onDismiss, Modifier.testTag(dismissTag)) { Icon(Icons.Default.Close, "Dismiss", Modifier.size(16.dp), tint = Flow.muted) }
        }
    }
}

/** The engine's last `flow.error`: a refused start, answer or message is shown, never silent. */
@Composable
fun FlowErrorBanner(error: String?, onDismiss: () -> Unit) {
    if (error != null) InlineError(error, Modifier.padding(horizontal = 16.dp).padding(bottom = 8.dp), "flow.error", "flow.error.dismiss", onDismiss)
}

/** The top of a page: back, its name, and what else can be done. */
@Composable
fun TopBar(title: String, onBack: (() -> Unit)?, modifier: Modifier = Modifier, under: String? = null, underColor: Color = Flow.muted, actions: @Composable RowScope.() -> Unit = {}) {
    Row(modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        if (onBack != null) IconButton(onBack, Modifier.testTag("nav.back")) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back", tint = Flow.ink) }
        if (title.isEmpty()) Spacer(Modifier.weight(1f)) else Column(Modifier.weight(1f).padding(start = if (onBack == null) 12.dp else 4.dp)) {
            Text(title, Modifier.semantics { heading() }, style = Type.title, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (under != null) Text(under, style = Type.micro, color = underColor, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        actions()
    }
}

/** How many sheets are open: a question from the Mac waits until there is none. */
internal var openSheets by mutableIntStateOf(0)
    private set

/** A sheet from below that opens all the way. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FlowSheet(onDismiss: () -> Unit, /** A question from the Mac waits for it to close. */ counts: Boolean = true, content: @Composable ColumnScope.() -> Unit) {
    if (counts) DisposableEffect(Unit) {
        openSheets++
        onDispose { openSheets-- }
    }
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        // Below the clock, so its handle can be seen.
        modifier = Modifier.statusBarsPadding(),
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        shape = RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp),
        containerColor = Flow.ground,
        contentColor = Flow.ink,
        tonalElevation = 0.dp,
        content = content,
    )
}

/** Animations take 160 ms, or no time when the phone has them off. */
@Composable
fun <T> flowSpec() = if (animationsOn()) tween<T>(160) else snap()

@Composable
fun animationsOn(): Boolean {
    val context = LocalContext.current
    return remember {
        android.provider.Settings.Global.getFloat(context.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) != 0f
    }
}

/** Felt only when answering something an agent asked. */
fun HapticFeedback.answered() = performHapticFeedback(HapticFeedbackType.LongPress)

private val clock = DateTimeFormatter.ofPattern("h:mma")

/** "4:00pm" for a usage-limit resume time. */
fun Instant.clockLabel(): String = clock.format(atZone(ZoneId.systemDefault())).lowercase()

fun ageLabel(at: Instant?, now: Instant = Instant.now()): String {
    at ?: return ""
    val m = (now.epochSecond - at.epochSecond) / 60
    return when {
        m < 1 -> "now"
        m < 60 -> "${m}m"
        m < 60 * 24 -> "${m / 60}h"
        else -> "${m / 60 / 24}d"
    }
}
