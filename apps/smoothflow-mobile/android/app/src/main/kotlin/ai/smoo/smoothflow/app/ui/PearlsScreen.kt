package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.Outcome
import ai.smoo.smoothflow.app.board.WorkName
import ai.smoo.smoothflow.app.pearls.PearlShape
import ai.smoo.smoothflow.app.pearls.PlacedPearl
import ai.smoo.smoothflow.app.pearls.ProjectSphere
import ai.smoo.smoothflow.app.pearls.SpaceController
import ai.smoo.smoothflow.app.pearls.SpaceLayout
import ai.smoo.smoothflow.app.pearls.SpaceSurface
import ai.smoo.smoothflow.app.pearls.Spot
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculateCentroidSize
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.Adjust
import androidx.compose.material.icons.filled.Cancel
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlin.math.roundToInt
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** The pearls as they are being looked at: kept while a pearl's own page is open over them. */
class PearlSpace(val controller: SpaceController, val roots: Map<String, String>)

/** Every pearl on the Mac as a place to fly through, like the Mac's and the iPhone's own. */
@Composable
fun PearlsScreen(graph: FlowGraph, onOpen: (HomeRoute) -> Unit, onBack: () -> Unit) {
    val space = graph.space
    var problem by remember { mutableStateOf<String?>(null) }
    var cantDraw by remember { mutableStateOf(false) }
    WhileSeen {
        while (graph.space == null) {
            when (val got = graph.board.graph()) {
                is Outcome.Failed -> problem = got.text
                is Outcome.Done -> if (got.value.pearls.isEmpty()) problem = "No pearls yet. They show up here as agents work." else {
                    val asking = graph.board.state.value.board?.askingPearls.orEmpty()
                    val layout = withContext(Dispatchers.Default) { SpaceLayout.build(got.value, asking) }
                    // Flying out from the middle is for the first look, not for every visit.
                    graph.space = PearlSpace(SpaceController(layout, playsEntrance = !graph.hasSeenPearls), got.value.roots)
                    graph.hasSeenPearls = true
                }
            }
            if (graph.space == null) delay(5.seconds)
        }
    }
    Box(Modifier.fillMaxSize().background(Flow.ground)) {
        if (space == null || cantDraw) {
            Column(Modifier.align(Alignment.Center).padding(16.dp), Arrangement.spacedBy(16.dp), Alignment.CenterHorizontally) {
                Note(if (cantDraw) "This phone can’t draw the pearls." else problem ?: "Reading your pearls…", Modifier.testTag("pearls.note"))
                SecondaryButton("Done", onBack)
            }
        } else {
            World(space.controller, onDone = onBack, onProblem = { cantDraw = true }) { p ->
                onOpen(route(p.pearl, space.roots[p.pearl.project].orEmpty(), graph.board.state.value.board))
            }
        }
    }
}

@Composable
private fun World(space: SpaceController, onDone: () -> Unit, onProblem: () -> Unit, onOpen: (PlacedPearl) -> Unit) {
    val isDark = Flow.colors.dark
    var hasDrawn by remember { mutableStateOf(false) }
    val stillness = !animationsOn()
    val world = remember { FocusRequester() }
    val density = LocalDensity.current
    val bars = WindowInsets.systemBars.union(WindowInsets.displayCutout)
    val top = with(density) { bars.getTop(this).toDp().value }
    val bottom = with(density) { bars.getBottom(this).toDp().value }

    BackHandler(space.canStepBack) { space.stepBack() }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val width = maxWidth.value
        val height = maxHeight.value
        val isNarrow = width < 680
        LaunchedEffect(width, height, top, bottom, density.fontScale, stillness) {
            space.reducesMotion = stillness
            space.fit(width, height, top + if (isNarrow) 132 else 76, bottom + 58, density.fontScale)
            space.enter()
        }
        AndroidView(
            { SpaceSurface(it, space, onDrawn = { hasDrawn = true }, onProblem) },
            Modifier.fillMaxSize().focusRequester(world).focusable().testTag("pearls.space").semantics { contentDescription = "Your pearls. “In view” lists them." }.pointerInput(space) { hands(space) },
            update = { it.isDark = isDark },
        )
        // Until there is a picture the surface is a hole in the page.
        AnimatedVisibility(!hasDrawn, enter = androidx.compose.animation.EnterTransition.None, exit = fadeOut(flowSpec())) { Box(Modifier.fillMaxSize().background(Flow.ground).testTag("pearls.cover")) }

        Names(space)
        val inside = Modifier.fillMaxSize().windowInsetsPadding(bars)
        Box(inside) {
            if (!(isNarrow && space.hasCard)) Legend(space, Modifier.align(Alignment.BottomStart).padding(16.dp))
        }
        // A phone has room for the card or the search.
        if (!(isNarrow && space.isSearching)) {
            val place = if (isNarrow) Modifier.padding(12.dp).fillMaxWidth() else Modifier.padding(top = 76.dp, end = 16.dp, bottom = 12.dp).width(336.dp)
            Box(inside, if (isNarrow) Alignment.BottomCenter else Alignment.TopEnd) {
                // The picture stays in sight above it.
                val most = if (isNarrow) height.dp * 0.56f else height.dp
                space.pearl?.let { PearlCard(space, space.layout.pearls[it], place.heightIn(max = most), onOpen) }
                space.project?.let { ProjectCard(space, space.layout.projects[it], place.heightIn(max = most)) }
            }
        }
        Column(Modifier.fillMaxWidth().windowInsetsPadding(bars.union(WindowInsets.ime)).padding(16.dp), Arrangement.spacedBy(8.dp)) {
            Controls(space, world, isNarrow, onDone)
            if (space.isListingHits) Hits(space) else if (space.showsList) InView(space)
        }
    }
}

/** One finger looks around, two move, and spread to fly closer. A tap goes to what is under it. */
private suspend fun PointerInputScope.hands(space: SpaceController) = awaitEachGesture {
    val down = awaitFirstDown()
    var fingers = 1
    var at = down.position
    var spread = 0f
    var first = 0f
    var isTap = true
    while (true) {
        val event = awaitPointerEvent()
        val on = event.changes.count { it.pressed }
        if (on == 0) break
        val center = event.calculateCentroid(useCurrent = true).takeIf { it != Offset.Unspecified } ?: at
        val size = event.calculateCentroidSize(useCurrent = true)
        if (on != fingers) {
            // Another finger moves the middle, not the camera.
            fingers = on
            isTap = false
            first = maxOf(size, 1f)
            spread = size
        } else if (isTap && (center - down.position).getDistance() < viewConfiguration.touchSlop) {
            continue
        } else {
            isTap = false
            val dx = (center.x - at.x) / density
            val dy = (center.y - at.y) / density
            if (fingers == 1) space.look(dx * 1.25f, dy * 1.25f) else space.move((size - spread) / first * 46, -dx * 0.14f, dy * 0.14f)
            spread = size
        }
        at = center
        event.changes.forEach { it.consume() }
    }
    if (isTap) space.tap(down.position.x / density, down.position.y / density)
}

// Names over the picture

@Composable
private fun Names(space: SpaceController) = Box(Modifier.fillMaxSize()) {
    space.youSpot()?.let { spot ->
        Name(spot, CircleShape, Flow.surface, Flow.borderStrong, "You, centre of your projects", space::goHome) {
            Box(Modifier.size(11.dp).border(1.2.dp, Flow.ink.copy(alpha = 0.6f), CircleShape), Alignment.Center) { Box(Modifier.size(4.5.dp).background(Flow.ink, CircleShape)) }
            Text("You", style = Type.title, color = Flow.ink)
        }
    }
    space.projectLabels().forEach { l ->
        key("project", l.project.index) {
            val p = l.project
            Name(l.spot, CircleShape, if (l.isSelected) Flow.surfaceElevated else Flow.panelGround, if (l.isSelected) Flow.coral else Flow.borderStrong, "${p.name}, ${p.live} active pearls", { space.goToProject(p.index) }) {
                Text(SpaceController.short(p.name), style = if (l.isCompact) Type.micro else Type.label, fontWeight = FontWeight.SemiBold, color = Flow.ink, maxLines = 1)
                if (!l.isCompact && p.live > 0) Text("${p.live} live", style = Type.micro, color = Flow.muted, maxLines = 1)
                if (p.needsYou > 0) {
                    PearlMark(PearlShape.NEEDS_YOU, 10.dp)
                    Text("${p.needsYou}", style = Type.micro, fontWeight = FontWeight.SemiBold, color = Flow.amber)
                }
            }
        }
    }
    space.pearlLabels().forEach { l ->
        key("pearl", l.pearl.index) {
            val p = l.pearl
            Name(l.spot, RoundedCornerShape(6.dp), if (l.isSelected) Flow.surfaceElevated else Flow.panelGround, if (l.isSelected) Flow.coral else Flow.border, "${p.pearl.title}, ${p.shape.label}, ${p.pearl.project}", { space.goToPearl(p.index) }, Modifier.widthIn(max = SpaceController.WIDEST.dp)) {
                PearlMark(p.shape, 10.dp)
                Text(p.pearl.title, style = if (l.isSelected) Type.label else Type.caption, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** Its middle is at [spot], whatever its size. */
@Composable
private fun Name(spot: Spot, shape: Shape, ground: Color, border: Color, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, content: @Composable RowScope.() -> Unit) = Row(
    Modifier
        .layout { m, c ->
            val it = m.measure(c.copy(minWidth = 0, minHeight = 0))
            layout(it.width, it.height) { it.place((spot.x.dp.toPx() - it.width / 2f).roundToInt(), (spot.y.dp.toPx() - it.height / 2f).roundToInt()) }
        }
        .then(modifier)
        .clearAndSetSemantics { contentDescription = label; onClick { onClick(); true } }
        .clip(shape).background(ground).border(1.dp, border, shape)
        .clickable(onClick = onClick)
        .padding(horizontal = 9.dp, vertical = 5.dp),
    Arrangement.spacedBy(6.dp),
    Alignment.CenterVertically,
    content = content,
)

/** The same shapes as in the picture: a ringed one asks, a full one is in progress, a parted one is open, a flat one is finished. */
@Composable
internal fun PearlMark(shape: PearlShape, size: Dp) {
    val color = markColor(shape)
    androidx.compose.foundation.Canvas(Modifier.size(size)) {
        val u = this.size.width / 12
        when (shape) {
            PearlShape.NEEDS_YOU -> {
                drawCircle(color.copy(alpha = 0.65f), 4.9f * u, style = Stroke(1.3f * u))
                drawCircle(color, 2.8f * u)
            }
            PearlShape.IN_PROGRESS -> drawCircle(color, 4.3f * u)
            PearlShape.OPEN -> {
                drawCircle(color, 3.4f * u, style = Stroke(1.6f * u))
                drawLine(color, Offset(3f * u, 6 * u), Offset(9f * u, 6 * u), 1.3f * u)
            }
            PearlShape.CLOSED -> drawRoundRect(color, Offset(2 * u, 3.6f * u), Size(8 * u, 4.8f * u), CornerRadius(2.4f * u))
        }
    }
}

@Composable
private fun markColor(shape: PearlShape) = when (shape) {
    PearlShape.NEEDS_YOU -> Flow.amber
    PearlShape.IN_PROGRESS -> Flow.online
    PearlShape.OPEN -> Flow.muted
    PearlShape.CLOSED -> Flow.faint
}

// Controls

private val box = RoundedCornerShape(10.dp)

@Composable
private fun Controls(space: SpaceController, world: FocusRequester, isNarrow: Boolean, onDone: () -> Unit) {
    val done = @Composable { ToolButton("Done", Icons.Default.Close, onClick = onDone, modifier = Modifier.testTag("pearls.done")) }
    val ways = @Composable {
        ToolButton("Home", Icons.Default.Home, { space.goHome() }, Modifier.testTag("pearls.home"))
        ToolButton("In view", Icons.AutoMirrored.Filled.List, { space.showList(!space.showsList) }, Modifier.testTag("pearls.list"), isOn = space.showsList)
    }
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        SearchField(space, world, if (isNarrow) Modifier.weight(1f) else Modifier.width(268.dp))
        if (!isNarrow) {
            Spacer(Modifier.weight(1f))
            Filter(space)
            ways()
        }
        done()
    }
    if (isNarrow) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Filter(space)
            Spacer(Modifier.weight(1f))
            ways()
        }
    }
}

@Composable
private fun SearchField(space: SpaceController, world: FocusRequester, modifier: Modifier) {
    val touches = remember { MutableInteractionSource() }
    // A touch opens it, not focus: with a keyboard attached Android hands that back to the field right away.
    LaunchedEffect(space) { touches.interactions.collect { if (it is PressInteraction.Release) space.openSearch() } }
    // What was found has the room the keyboard is in.
    LaunchedEffect(space.isSearching) { if (!space.isSearching) world.requestFocus() }
    Row(modifier.heightIn(min = Flow.touch).clip(box).background(Flow.panelGround).border(1.dp, Flow.borderStrong, box).padding(start = 12.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Icon(Icons.Default.Search, null, Modifier.size(18.dp), tint = Flow.muted)
        BasicTextField(
            space.query, space::search,
            Modifier.weight(1f).testTag("pearls.search"),
            textStyle = Type.callout.copy(color = Flow.ink),
            singleLine = true,
            keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { space.goToBestHit() }),
            interactionSource = touches,
            cursorBrush = SolidColor(Flow.coral),
            decorationBox = { inner ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (space.query.isEmpty()) Text("Find a pearl or project…", style = Type.callout, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    inner()
                }
            },
        )
        if (space.query.isNotEmpty()) IconButton(space::closeSearch) { Icon(Icons.Default.Cancel, "Clear search", Modifier.size(18.dp), tint = Flow.faint) }
    }
}

@Composable
private fun ToolButton(text: String, icon: ImageVector, onClick: () -> Unit, modifier: Modifier = Modifier, isOn: Boolean = false) = Row(
    modifier.heightIn(min = Flow.touch).clip(box).background(if (isOn) Flow.surfaceElevated else Flow.panelGround).border(1.dp, if (isOn) Flow.borderFocused else Flow.borderStrong, box).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 12.dp),
    Arrangement.spacedBy(6.dp),
    Alignment.CenterVertically,
) {
    Icon(icon, null, Modifier.size(16.dp), tint = Flow.ink)
    Text(text, style = Type.label, color = Flow.ink, maxLines = 1)
}

@Composable
private fun Filter(space: SpaceController) = Row(Modifier.clip(box).background(Flow.panelGround).border(1.dp, Flow.borderStrong, box).padding(2.dp)) {
    for ((name, closed) in listOf("All" to true, "Live" to false)) {
        val isOn = space.showsClosed == closed
        Box(
            Modifier.testTag("pearls.filter.$name").clip(RoundedCornerShape(8.dp)).background(if (isOn) Flow.surfaceElevated else Color.Transparent).selectable(isOn, role = Role.Tab) { space.showClosed(closed) }.heightIn(min = Flow.touch - 4.dp).padding(horizontal = 12.dp),
            Alignment.Center,
        ) { Text(name, style = Type.label, fontWeight = if (isOn) FontWeight.SemiBold else FontWeight.Normal, color = if (isOn) Flow.ink else Flow.muted) }
    }
}

@Composable
private fun Legend(space: SpaceController, modifier: Modifier) = Row(modifier.clip(CircleShape).background(Flow.panelGround).border(1.dp, Flow.border, CircleShape).padding(horizontal = 12.dp, vertical = 7.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    for (shape in PearlShape.entries) {
        if (shape == PearlShape.NEEDS_YOU && space.layout.needsYou == 0 || shape == PearlShape.CLOSED && !space.showsClosed) continue
        Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
            PearlMark(shape, 10.dp)
            Text(shape.label, style = Type.micro, color = Flow.muted, maxLines = 1)
        }
    }
}

// Lists

@Composable
private fun Panel(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) =
    Column(modifier.widthIn(max = 344.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Flow.surface).border(1.dp, Flow.borderStrong, RoundedCornerShape(12.dp)), content = content)

@Composable
private fun Hits(space: SpaceController) = Panel(Modifier.testTag("pearls.hits")) {
    when {
        space.query.isBlank() -> Text("Type a pearl title or project name to fly straight there.", Modifier.padding(12.dp), style = Type.caption, color = Flow.muted)
        space.hits.isEmpty() && space.projectHits.isEmpty() -> Text("Nothing matches “${space.query.trim()}”.", Modifier.padding(12.dp), style = Type.callout, color = Flow.muted)
        else -> LazyColumn(Modifier.heightIn(max = 380.dp), contentPadding = PaddingValues(vertical = 6.dp)) {
            if (space.projectHits.isNotEmpty()) item { Heading("Projects") }
            items(space.projectHits) { p -> ProjectRow(p, "${p.live} live") { space.goToProject(p.index) } }
            if (space.hits.isNotEmpty()) {
                val n = space.hits.size
                item { Heading("$n${if (n == SpaceLayout.HITS) "+" else ""} matching ${if (n == 1) "pearl" else "pearls"}") }
            }
            items(space.hits) { p -> PearlRow(p, "${p.pearl.project} · ${p.shape.label} · ${p.pearl.created}") { space.goToPearl(p.index) } }
        }
    }
}

private fun counted(n: Int, what: String) = "$n $what${if (n == 1) "" else "s"}"

/** What is in the picture, for whoever can't see it or can't hit it. */
@Composable
private fun InView(space: SpaceController) = Panel(Modifier.testTag("pearls.inview")) {
    val projects = space.projectsInView()
    val pearls = space.pearlsInView()
    Row(Modifier.padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        SectionHeader("In view · ${counted(projects.size, "project")} · ${counted(pearls.size, "pearl")}", Modifier.weight(1f))
        IconButton({ space.showList(false) }) { Icon(Icons.Default.Close, "Close in view list", Modifier.size(18.dp), tint = Flow.muted) }
    }
    Hairline()
    LazyColumn(Modifier.heightIn(max = 360.dp), contentPadding = PaddingValues(vertical = 6.dp)) {
        items(projects.take(12)) { p -> ProjectRow(p, "${p.live} live / ${p.total}") { space.goToProject(p.index) } }
        if (projects.isNotEmpty() && pearls.isNotEmpty()) item { Hairline(Modifier.padding(vertical = 4.dp)) }
        items(pearls) { p -> PearlRow(p, "${p.pearl.project} · ${p.shape.label}") { space.goToPearl(p.index) } }
    }
}

@Composable
private fun Heading(text: String) = SectionHeader(text, Modifier.padding(horizontal = 12.dp, vertical = 6.dp))

@Composable
private fun ProjectRow(p: ProjectSphere, about: String, onClick: () -> Unit) = Row(Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onClick).heightIn(min = Flow.touch).padding(horizontal = 12.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
    Icon(Icons.Default.Adjust, null, Modifier.size(14.dp), tint = Flow.muted)
    Text(p.name, Modifier.weight(1f), style = Type.callout, fontWeight = FontWeight.Medium, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
    Text(about, style = Type.micro, color = Flow.muted, maxLines = 1)
}

@Composable
private fun PearlRow(p: PlacedPearl, about: String?, arrow: Boolean = false, onClick: () -> Unit) = Row(Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onClick).heightIn(min = Flow.touch).padding(horizontal = 12.dp, vertical = 4.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
    PearlMark(p.shape, 12.dp)
    Column(Modifier.weight(1f), Arrangement.spacedBy(1.dp)) {
        Text(p.pearl.title, style = Type.callout, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (about != null) Text(about, style = Type.micro, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
    if (arrow) Icon(Icons.AutoMirrored.Filled.ArrowForward, null, Modifier.size(14.dp), tint = Flow.faint)
}

// Cards

/** The top line and the button stay; what is between them scrolls when there is too much. */
@Composable
private fun Card(modifier: Modifier, head: @Composable RowScope.() -> Unit, closeLabel: String, onClose: () -> Unit, foot: (@Composable () -> Unit)? = null, body: @Composable ColumnScope.() -> Unit) {
    val shape = RoundedCornerShape(16.dp)
    // A finger on it is not one on the camera behind it.
    Column(modifier.clip(shape).background(Flow.surface).border(1.dp, Flow.borderStrong, shape).pointerInput(Unit) { awaitEachGesture { awaitFirstDown(requireUnconsumed = false) } }) {
        Row(Modifier.padding(start = 16.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
            Row(Modifier.weight(1f), Arrangement.spacedBy(6.dp), Alignment.CenterVertically, head)
            IconButton(onClose) { Icon(Icons.Default.Close, closeLabel, Modifier.size(18.dp), tint = Flow.muted) }
        }
        Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 16.dp), Arrangement.spacedBy(12.dp), content = body)
        if (foot != null) Box(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 16.dp)) { foot() }
    }
}

@Composable
private fun PearlCard(space: SpaceController, p: PlacedPearl, modifier: Modifier, onOpen: (PlacedPearl) -> Unit) = key(p.index) {
    val project = space.layout.projects[p.project]
    val relations = remember(p) { space.layout.relations(p.index) }
    Card(
        modifier.testTag("pearls.card"),
        head = {
            PearlMark(p.shape, 13.dp)
            Text(p.shape.label, style = Type.label, fontWeight = FontWeight.SemiBold, color = markColor(if (p.shape == PearlShape.CLOSED) PearlShape.OPEN else p.shape))
            Text("· ${p.pearl.kind.replaceFirstChar(Char::uppercase)}", style = Type.caption, color = Flow.muted)
            if (p.pearl.priority <= 1) Text("P${p.pearl.priority}", Modifier.clip(CircleShape).background(Flow.surfaceElevated).padding(horizontal = 7.dp, vertical = 2.dp), style = Type.micro, fontWeight = FontWeight.SemiBold, color = if (p.pearl.priority == 0) Flow.ink else Flow.muted)
        },
        "Close details", space::closeCard,
        foot = { PrimaryButton("Open", { onOpen(p) }, Modifier.fillMaxWidth().testTag("pearls.open").semantics { contentDescription = "Open ${p.pearl.title}" }) },
    ) {
        Text(WorkName.of(p.pearl.title), Modifier.semantics { heading() }, style = Type.title.copy(fontSize = Type.body.fontSize, lineHeight = Type.body.lineHeight), color = Flow.ink)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Tag(listOfNotNull(p.pearl.project, project.parent?.let { "in ${space.layout.projects[it].name}" }).joinToString(" · "), Modifier.weight(1f, fill = false)) { space.goToProject(p.project) }
            Text(p.pearl.created, style = Type.micro, color = Flow.faint)
        }
        relations.forEach { group ->
            Rows("${group.title} · ${group.items.size}", group.items.take(5)) { r ->
                PearlRow(r, r.pearl.project.takeIf { it != p.pearl.project }, arrow = true) { space.goToPearl(r.index) }
            }
        }
    }
}

@Composable
private fun ProjectCard(space: SpaceController, p: ProjectSphere, modifier: Modifier) = key(p.index) {
    val newest = remember(p) { space.layout.newest(p.index) }
    val parent = p.parent?.let { space.layout.projects[it] }
    Card(
        modifier.testTag("pearls.project"),
        head = {
            Icon(Icons.Default.Adjust, null, Modifier.size(14.dp), tint = Flow.muted)
            if (parent == null) Text("Top-level project", style = Type.caption, color = Flow.muted)
            else Text("Part of ${parent.name}", Modifier.clickable(role = Role.Button) { space.goToProject(parent.index) }.padding(vertical = 8.dp), style = Type.label, color = Flow.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        },
        "Close project details", space::closeCard,
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(p.name, Modifier.weight(1f, fill = false).semantics { heading() }, style = Type.title.copy(fontSize = Type.body.fontSize, lineHeight = Type.body.lineHeight), color = Flow.ink)
            if (p.needsYou > 0) {
                Row(Modifier.clip(CircleShape).background(Flow.amberWash).padding(horizontal = 8.dp, vertical = 3.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
                    PearlMark(PearlShape.NEEDS_YOU, 10.dp)
                    Text("${p.needsYou} needs you", style = Type.micro, fontWeight = FontWeight.SemiBold, color = Flow.amber)
                }
            }
        }
        FlowRow(Modifier.fillMaxWidth().clip(box).background(Flow.ground).border(1.dp, Flow.border, box).padding(horizontal = 12.dp, vertical = 8.dp), Arrangement.spacedBy(16.dp), Arrangement.spacedBy(8.dp)) {
            for ((n, name, color) in listOf(Triple(p.live, "Live", Flow.ink), Triple(p.inProgress, "In progress", Flow.online), Triple(p.open, "Open", Flow.muted), Triple(p.closed, "Finished", Flow.muted))) {
                Column(Modifier.semantics(mergeDescendants = true) {}) {
                    Text("$n", style = Type.title, color = color)
                    Text(name, style = Type.micro, color = Flow.muted)
                }
            }
        }
        if (p.children.isNotEmpty()) {
            SectionHeader("Includes ${counted(p.children.size, "project")}")
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                p.children.take(4).forEach { c -> space.layout.projects[c].let { Tag(it.name) { space.goToProject(it.index) } } }
            }
        }
        if (newest.isNotEmpty()) Rows("Newest", newest) { r -> PearlRow(r, r.changed) { space.goToPearl(r.index) } }
    }
}

@Composable
private fun Rows(title: String, items: List<PlacedPearl>, row: @Composable (PlacedPearl) -> Unit) = Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
    SectionHeader(title)
    Column(Modifier.clip(box).background(Flow.ground).border(1.dp, Flow.border, box)) {
        items.forEachIndexed { i, p ->
            if (i > 0) Hairline()
            row(p)
        }
    }
}

@Composable
private fun Tag(text: String, modifier: Modifier = Modifier, onClick: () -> Unit) =
    Text(text, modifier.clip(CircleShape).background(Flow.surfaceElevated).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 10.dp, vertical = 5.dp), style = Type.label, color = Flow.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
