package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.screen.Extent
import ai.smoo.smoothflow.app.screen.Fingers
import ai.smoo.smoothflow.app.screen.MacKeys
import ai.smoo.smoothflow.app.screen.MacScreen
import ai.smoo.smoothflow.app.screen.ScreenCanvas
import ai.smoo.smoothflow.app.screen.ScreenDecoder
import ai.smoo.smoothflow.app.screen.ScreenTalk
import ai.smoo.smoothflow.app.screen.Spot
import ai.smoo.smoothflow.app.terminal.RawInputConnection
import android.annotation.SuppressLint
import android.content.Context
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.launch

private val Dim = Color.White.copy(alpha = 0.16f)
private val Edge = Color.White.copy(alpha = 0.18f)

/** The Mac's screen, all over the phone's. Dark in both modes, as the iPhone's. */
@Composable
fun MacScreenView(screen: MacScreen, onClose: () -> Unit) {
    val state = screen.state
    val isLive = state == MacScreen.State.Live
    BackHandler(onBack = onClose)
    WithoutBars(isLive)
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        when (state) {
            MacScreen.State.Live -> Live(screen, onClose)
            MacScreen.State.Connecting -> Middle {
                AuroraSpinner()
                White("Connecting to your Mac…")
            }
            is MacScreen.State.Compare -> Middle {
                White("Allow this on your Mac")
                Text(state.digits, Modifier.testTag("screen.digits"), color = Color.White, fontSize = 44.sp, fontWeight = FontWeight.SemiBold, fontFamily = FontFamily.Monospace)
                White("Only if it shows the same number. You can leave this app to do it: your Mac asks for five minutes. Next time it takes just ${screen.face.name}.")
            }
            is MacScreen.State.Over -> Middle {
                White(state.why, Modifier.testTag("screen.ended"))
                PrimaryButton("Connect again", screen::open, Modifier.testTag("screen.again"))
                if (state.isOtherMac) {
                    val scope = rememberCoroutineScope()
                    QuietButton("Forget the Mac from before", { scope.launch { screen.forget(); screen.open() } }, Modifier.testTag("screen.forget"), color = Color.White)
                }
            }
        }
        if (!isLive) Round(Icons.Default.Close, "Close", Modifier.safeDrawingPadding().padding(horizontal = 12.dp, vertical = 4.dp).testTag("screen.close"), onClose)
    }
}

/** Without the system's bars; and the phone stays awake while the Mac is seen. */
@Composable
private fun WithoutBars(isLive: Boolean) {
    val window = LocalActivity.current?.window ?: return
    val view = LocalView.current
    DisposableEffect(window) {
        val bars = WindowCompat.getInsetsController(window, view)
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { bars.show(WindowInsetsCompat.Type.systemBars()) }
    }
    DisposableEffect(isLive) {
        view.keepScreenOn = isLive
        onDispose { view.keepScreenOn = false }
    }
}

/** The picture ends where the bar begins, so nothing of the Mac hides behind it. */
@Composable
private fun Live(screen: MacScreen, onClose: () -> Unit) {
    var isBarShown by remember { mutableStateOf(true) }
    var isTyping by remember { mutableStateOf(false) }
    var hasButtons by remember { mutableStateOf(false) }
    var isHelping by remember { mutableStateOf(false) }
    val keys = remember(screen) { MacKeys(screen) }
    Column(Modifier.fillMaxSize().imePadding()) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            Picture(screen)
            if (!isBarShown) Round(Icons.Default.KeyboardArrowUp, "Show the controls", Modifier.align(Alignment.BottomEnd).safeDrawingPadding().padding(12.dp).testTag("screen.show")) { isBarShown = true }
            if (isTyping) KeyCatcher(keys) { isTyping = false }
        }
        screen.agents?.let { a ->
            val q = a.question
            if (q != null) AgentQuestion(q) { screen.answer(q, it) } else if (isBarShown || a.isHeld) AgentStrip(screen, a)
        }
        if (isTyping) Keys(keys)
        if (isBarShown) {
            if (hasButtons) Buttons(screen)
            Bar(screen, isTyping, hasButtons, onType = { isTyping = !isTyping }, onButtons = { hasButtons = !hasButtons }, onHelp = { isHelping = true }, onHide = { isBarShown = false; isTyping = false }, onClose = onClose)
        }
    }
    if (isHelping) Help(screen) { isHelping = false }
}

@Composable
private fun Picture(screen: MacScreen) {
    val decoder = screen.pictures as? ScreenDecoder
    val feel = LocalHapticFeedback.current
    val fingers = remember(screen) { Fingers(screen, onHold = feel::answered) }
    if (decoder == null) return
    key(decoder) {
        AndroidView(
            { ScreenCanvas(it, screen, decoder, fingers) },
            Modifier
                .fillMaxSize()
                // The pointer goes to the edges, too: there the system would take a finger for "back".
                .systemGestureExclusion()
                .pointerInput(screen) {
                    try {
                        awaitPointerEventScope {
                            while (true) {
                                val e = awaitPointerEvent()
                                val now = e.changes.maxOf { it.uptimeMillis } / 1000.0
                                val down = e.changes.filter { it.pressed }.map { Fingers.Finger(it.id.value, Spot(it.position.x.toDouble() / density, it.position.y.toDouble() / density)) }
                                // Already used up when it leaves: the system took it.
                                if (down.isEmpty() && e.changes.any { it.isConsumed }) fingers.cancel() else fingers.at(now, down)
                                e.changes.forEach { it.consume() }
                            }
                        }
                    } finally {
                        fingers.cancel()
                    }
                }
                .testTag("screen.canvas")
                .semantics {
                    contentDescription = "Your Mac's screen"
                    if (screen.isUsable) {
                        onClick("Click where the pointer is") {
                            screen.click()
                            true
                        }
                    }
                },
        )
    }
}

@Composable
private fun Bar(
    screen: MacScreen,
    isTyping: Boolean,
    hasButtons: Boolean,
    onType: () -> Unit,
    onButtons: () -> Unit,
    onHelp: () -> Unit,
    onHide: () -> Unit,
    onClose: () -> Unit,
) {
    Column(Modifier.background(Color.Black)) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Edge))
        Row(Modifier.fillMaxWidth().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))) {
            if (screen.isUsable) {
                Tool(if (isTyping) Icons.Default.Keyboard else Icons.Outlined.Keyboard, "Keyboard", "screen.keyboard", isTyping, onType)
                Tool(if (hasButtons) Icons.Default.Mouse else Icons.Outlined.Mouse, "Mouse buttons", "screen.mouse", hasButtons, onButtons)
            } else {
                Tool(if (screen.follows) Icons.Default.NearMe else Icons.Outlined.NearMe, "Follow the pointer", "screen.follow", screen.follows) { screen.follows = !screen.follows }
            }
            Tool(if (screen.seesAll) Icons.Default.OpenInFull else Icons.Default.CloseFullscreen, if (screen.seesAll) "Larger" else "Show all of it", "screen.fit") { screen.zoomOut(!screen.seesAll) }
            if (screen.displays.size > 1) {
                var isOpen by remember { mutableStateOf(false) }
                Box(Modifier.weight(1f)) {
                    Row { Tool(Icons.Outlined.DesktopWindows, "Choose a display", "screen.displays") { isOpen = true } }
                    DropdownMenu(isOpen, { isOpen = false }, containerColor = Flow.surface) {
                        screen.displays.forEach { d ->
                            val isThis = d.id == screen.display?.id
                            DropdownMenuItem(
                                { Text(d.name, style = Type.callout, color = Flow.ink) },
                                {
                                    isOpen = false
                                    screen.follows = false
                                    screen.choose(d)
                                },
                                Modifier.testTag("screen.display.${d.id}").semantics { selected = isThis },
                                trailingIcon = { if (isThis) Icon(Icons.Default.Check, null, tint = Flow.ink) },
                            )
                        }
                    }
                }
            }
            Tool(Icons.Default.QuestionMark, "Help", "screen.help", onClick = onHelp)
            Tool(Icons.Default.KeyboardArrowDown, "Hide the controls", "screen.hide", onClick = onHide)
            Tool(Icons.Default.Close, "Close", "screen.close", onClick = onClose)
        }
    }
}

@Composable
private fun RowScope.Tool(icon: ImageVector, label: String, tag: String, isOn: Boolean = false, onClick: () -> Unit) {
    Box(
        Modifier
            .weight(1f)
            .height(52.dp)
            .testTag(tag)
            .semantics(mergeDescendants = true) {
                contentDescription = label
                selected = isOn
            }
            .clickable(role = Role.Button, onClick = onClick)
            .padding(4.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(if (isOn) Edge else Color.Transparent),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, null, Modifier.size(22.dp), tint = Color.White.copy(alpha = if (isOn) 1f else 0.8f)) }
}

@Composable
private fun Buttons(screen: MacScreen) {
    Row(
        Modifier.fillMaxWidth().background(Color.Black).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)).padding(horizontal = 12.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        listOf(ScreenTalk.Button.LEFT to "Left", ScreenTalk.Button.MIDDLE to "Middle", ScreenTalk.Button.RIGHT to "Right").forEach { (button, name) ->
            var isDown by remember { mutableStateOf(false) }
            Box(
                Modifier
                    .weight(1f)
                    .heightIn(min = Flow.touch)
                    .testTag("screen.button.${button.name.lowercase()}")
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (isDown) Color.White else Dim)
                    // Down as long as the finger is, so that another one can drag meanwhile.
                    .pointerInput(button) {
                        awaitEachGesture {
                            awaitFirstDown()
                            isDown = true
                            screen.press(button, true)
                            try {
                                waitForUpOrCancellation()
                            } finally {
                                isDown = false
                                screen.press(button, false)
                            }
                        }
                    }
                    .clearAndSetSemantics {
                        contentDescription = "$name mouse button"
                        onClick("Click") {
                            screen.click(button)
                            true
                        }
                    },
                contentAlignment = Alignment.Center,
            ) { Text(name, style = Type.callout, fontWeight = FontWeight.Medium, color = if (isDown) Color.Black else Color.White) }
        }
    }
}

@Composable
private fun Keys(keys: MacKeys) {
    Row(
        Modifier.fillMaxWidth().background(Color.Black).horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        MacKeys.HELD.forEach { (id, sign, name) -> Cap(sign, name, id, isOn = id in keys.held) { keys.hold(id) } }
        MacKeys.PRESSED.forEach { (id, sign, name) -> Cap(sign, name, id) { keys.press(id) } }
    }
}

@Composable
private fun Cap(sign: String, name: String, id: String, isOn: Boolean? = null, onClick: () -> Unit) {
    Box(
        Modifier
            .testTag("screen.key.$id")
            .semantics(mergeDescendants = true) { isOn?.let { selected = it } }
            .clip(RoundedCornerShape(8.dp))
            .background(if (isOn == true) Color.White else Dim)
            .clickable(role = Role.Button, onClick = onClick)
            .heightIn(min = Flow.touch)
            .widthIn(min = Flow.touch)
            .padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) { Text(sign, Modifier.clearAndSetSemantics { contentDescription = name }, style = Type.callout, fontSize = if (isOn != null) 20.sp else Type.callout.fontSize, fontWeight = FontWeight.Medium, color = if (isOn == true) Color.Black else Color.White) }
}

/** Brings up the keyboard without a field: what is typed goes to the Mac as it is. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun KeyCatcher(keys: MacKeys, onEnd: () -> Unit) {
    val isUp = WindowInsets.isImeVisible
    var wasUp by remember { mutableStateOf(false) }
    // Put away with the system's own button or gesture.
    LaunchedEffect(isUp) { if (isUp) wasUp = true else if (wasUp) onEnd() }
    DisposableEffect(Unit) { onDispose { keys.letGo() } }
    AndroidView({ Catcher(it, keys) }, Modifier.size(1.dp).clearAndSetSemantics { }, onRelease = Catcher::end)
}

@SuppressLint("ViewConstructor")
private class Catcher(context: Context, private val keys: MacKeys) : View(context) {
    private val input get() = context.getSystemService(InputMethodManager::class.java)

    init {
        isFocusable = true
        isFocusableInTouchMode = true
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        post {
            requestFocus()
            input.showSoftInput(this, 0)
        }
    }

    fun end() {
        input.hideSoftInputFromWindow(windowToken, 0)
        clearFocus()
    }

    override fun onCheckIsTextEditor() = true
    override fun onCreateInputConnection(out: EditorInfo): InputConnection = RawInputConnection(this, out, keys::type) { keys.press("delete") }

    override fun onKeyDown(code: Int, event: KeyEvent): Boolean =
        keys.typed(code, event.getUnicodeChar(event.metaState and KeyEvent.META_SHIFT_MASK), event.isMetaPressed, event.isCtrlPressed, event.isAltPressed, event.isShiftPressed) || super.onKeyDown(code, event)
}

@Composable
private fun Help(screen: MacScreen, onDismiss: () -> Unit) {
    FlowSheet(onDismiss) {
        Column(Modifier.testTag("screen.helpsheet").verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Your Mac's screen", Modifier.semantics { heading() }, style = Type.pageTitle, color = Flow.ink)
            if (screen.agents?.let { it.work != null || it.isHeld } == true) {
                SectionHeader("Agents")
                HelpRow(Icons.Outlined.Visibility, "Watch", "Shows the agent's own window, also when others cover it. You only look.")
                HelpRow(Icons.Outlined.BackHand, "Take over", "The agent waits and you use the Mac. Hand it back when you are done. If this phone is away for ten minutes, the agent is stopped.")
                HelpRow(Icons.Outlined.StopCircle, "Stop", "Ends what the agent is doing. It has to ask you again.")
            }
            if (screen.isWatching) {
                SectionHeader("Looking")
                HelpRow(Icons.Outlined.PanTool, "Drag", "Moves the picture.")
                HelpRow(Icons.Default.OpenInFull, "Pinch", "Makes it larger or smaller.")
                HelpRow(Icons.Outlined.TouchApp, "Tap twice", "Reading size there, and back.")
            } else if (screen.isUsable) {
                SectionHeader("Your fingers")
                HelpRow(Icons.Outlined.PanTool, "Drag", "Moves the pointer. It stays in the middle and the screen goes past.")
                HelpRow(Icons.Outlined.TouchApp, "Tap", "Clicks where the pointer is. Twice for a double click.")
                HelpRow(Icons.Outlined.HighlightAlt, "Hold, then drag", "Drags and drops, or selects text.")
                HelpRow(Icons.Outlined.AdsClick, "Tap with two fingers", "Right click.")
                HelpRow(Icons.Default.SwapVert, "Drag with two fingers", "Scrolls.")
                HelpRow(Icons.Default.OpenInFull, "Pinch", "Makes it larger or smaller.")
                SectionHeader("The bar")
                HelpRow(Icons.Default.CloseFullscreen, "Show all", "Everything at once, and back to reading size.")
                HelpRow(Icons.Outlined.Keyboard, "Keyboard", "Types on your Mac. Tap ⌘, ⌥, ⌃ or ⇧ first for a shortcut.")
                HelpRow(Icons.Outlined.Mouse, "Mouse buttons", "Hold one while another finger drags.")
                if (screen.displays.size > 1) HelpRow(Icons.Outlined.DesktopWindows, "Displays", "All together, or one of them.")
            } else {
                Text(
                    if (screen.display?.takesInput == null) {
                        "Update SmoothFlow on your Mac to control it from here."
                    } else {
                        "To control your Mac from here, open SmoothFlow there, Settings, Permissions, and switch on “Use Mac apps”. Then connect again."
                    },
                    style = Type.callout,
                    color = Flow.ink,
                )
                SectionHeader("Looking")
                HelpRow(Icons.Outlined.PanTool, "Drag", "Moves the picture.")
                HelpRow(Icons.Default.OpenInFull, "Pinch", "Makes it larger or smaller.")
                HelpRow(Icons.Outlined.TouchApp, "Tap twice", "Shows all of it.")
            }
            screen.display?.let { d ->
                SectionHeader("What you see")
                Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) { }) {
                    Text(d.name, Modifier.weight(1f), style = Type.callout, color = Flow.ink)
                    Text(d.size.shown, style = Type.callout, color = Flow.muted)
                }
            }
        }
    }
}

private val Extent.shown get() = "${width.toInt()} × ${height.toInt()}"

@Composable
private fun HelpRow(icon: ImageVector, title: String, text: String) {
    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) { }, horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(icon, null, Modifier.size(22.dp), tint = Flow.muted)
        Column {
            Text(title, style = Type.callout, color = Flow.ink)
            Text(text, style = Type.caption, color = Flow.muted)
        }
    }
}

@Composable
private fun Round(icon: ImageVector, label: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Box(
        modifier.size(Flow.touch).clip(CircleShape).background(Color.Black.copy(alpha = 0.55f)).border(1.dp, Edge, CircleShape).clickable(onClickLabel = null, role = Role.Button, onClick = onClick).semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) { Icon(icon, null, Modifier.size(20.dp), tint = Color.White) }
}

@Composable
private fun White(text: String, modifier: Modifier = Modifier) = Text(text, modifier, style = Type.callout, color = Color.White, textAlign = TextAlign.Center)

@Composable
private fun BoxScope.Middle(content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.align(Alignment.Center).widthIn(max = 420.dp).verticalScroll(rememberScrollState()).padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        content = content,
    )
}
