package ai.smoo.smoothflow.app.ui

import ai.smoo.smoothflow.app.FlowGraph
import ai.smoo.smoothflow.app.board.Outcome
import ai.smoo.smoothflow.app.board.Seat
import ai.smoo.smoothflow.app.board.Start
import ai.smoo.smoothflow.app.board.Team
import ai.smoo.smoothflow.app.board.Teams
import ai.smoo.smoothflow.app.board.harnessTitle
import ai.smoo.smoothflow.app.flow.FlowClientRules
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.RadioButtonUnchecked
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val HOME = "~"
private const val DRAFT = "start"

private sealed interface Spot {
    data class There(val root: String) : Spot
    data object New : Spot
    data object Clone : Spot
    data object Shell : Spot
}

/** Start something new: say what, and an agent is on it. Where, and who, are filled in already. */
@Composable
fun StartSheet(graph: FlowGraph, root: String?, onStarted: (HomeRoute) -> Unit, onDismiss: () -> Unit) {
    val boardState by graph.board.state.collectAsStateWithLifecycle()
    val state by graph.store.state.collectAsStateWithLifecycle()
    val board = boardState.board
    // The most recent folder first: it is the likely one.
    val folders = remember(board) { board?.folders(withUnused = true).orEmpty() }
    // A Mac from before this can only start a session in a folder it has.
    val isOld = board?.usual == null

    var spot by remember { mutableStateOf<Spot?>(null) }
    var lastFolder by remember { mutableStateOf<String?>(null) }
    val folder = lastFolder ?: root ?: folders.firstOrNull()?.root ?: HOME
    val chosen = spot ?: Spot.There(folder)
    var name by remember { mutableStateOf("") }
    var repository by remember { mutableStateOf("") }
    // Said by the person; until then it depends on the place.
    var trust by remember { mutableStateOf<Boolean?>(null) }
    var team by remember { mutableStateOf<Team?>(null) }
    var teams by remember { mutableStateOf<Teams?>(null) }
    var isChoosing by remember { mutableStateOf(false) }
    var isBusy by remember { mutableStateOf(false) }
    var refusal by remember { mutableStateOf<String?>(null) }
    // Kept outside the sheet, so a slip of the thumb doesn't lose it.
    val said = graph.board.drafts[DRAFT].orEmpty()
    val suggested = remember(said) { Start.suggestedFolder(said) }
    val scroll = rememberScrollState()
    var peopleAt by remember { mutableIntStateOf(0) }
    val focus = remember { FocusRequester() }

    val start = Start(
        said,
        when (chosen) {
            is Spot.There -> Start.Place.There(chosen.root)
            Spot.Shell -> Start.Place.There(folder)
            Spot.New -> Start.Place.New(name.ifEmpty { suggested })
            Spot.Clone -> Start.Place.Clone(repository)
        },
        team,
        // Nothing is in a folder that is only being made; a clone is somebody's code.
        trust ?: (chosen == Spot.New),
    )

    fun title(of: String) = if (of == HOME) "Home folder" else folders.firstOrNull { it.root == of }?.name ?: of.substringAfterLast('/')
    val action = when {
        isBusy -> if (chosen == Spot.Clone) "Cloning…" else "Starting…"
        chosen == Spot.Shell -> "Open a terminal in ${title(folder)}"
        start.folderName == null -> "Start"
        chosen is Spot.There -> "Start in ${title(chosen.root)}"
        else -> "Start in ${start.folderName}"
    }

    fun choose(next: Spot) {
        if (next == chosen) return
        // Trust was given for the place that was picked then.
        trust = null
        refusal = null
        spot = next
    }

    fun go() {
        refusal = null
        val there = folder.takeIf { it != HOME }
        if (chosen == Spot.Shell) {
            graph.client.newShell(there)
            return onDismiss()
        }
        if (!start.isReady || isBusy) return
        if (isOld) {
            graph.client.newSession(start.said, team?.lead?.on, there)
            graph.board.drafts.remove(DRAFT)
            return onDismiss()
        }
        isBusy = true
        graph.doing.launch {
            when (val result = graph.board.begin(start)) {
                is Outcome.Done -> {
                    graph.board.drafts.remove(DRAFT)
                    onDismiss()
                    val (_, id, at, agent) = result.value
                    if (id != null && at != null) onStarted(HomeRoute.OfProject(at, id)) else if (agent != null) onStarted(HomeRoute.OfAgent(agent))
                }
                is Outcome.Failed -> refusal = result.text
            }
            isBusy = false
        }
    }

    LaunchedEffect(isChoosing) {
        if (isChoosing && teams == null && !isOld) (graph.board.teams(board?.repos?.firstOrNull()?.root) as? Outcome.Done)?.let { teams = it.value }
    }
    FlowSheet({ if (!isBusy) onDismiss() }) {
        // The sheet is a window of its own, with its own keyboard.
        val focusManager = LocalFocusManager.current
        // The choices open below the edge, and the templates come a little later.
        LaunchedEffect(isChoosing, teams != null) {
            if (!isChoosing) return@LaunchedEffect
            focusManager.clearFocus()
            delay(250)
            scroll.animateScrollTo(peopleAt)
        }
        LaunchedEffect(isBusy) { if (isBusy) focusManager.clearFocus() }
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            QuietButton("Cancel", onDismiss, Modifier.widthIn(min = 88.dp).testTag("start.cancel"), enabled = !isBusy)
            Text("Start", Modifier.weight(1f).semantics { heading() }, style = Type.title, color = Flow.ink, textAlign = TextAlign.Center)
            Spacer(Modifier.width(88.dp))
        }
        Column(Modifier.weight(1f).verticalScroll(scroll).testTag("start.page").padding(vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(20.dp)) {
            if (chosen != Spot.Shell) {
                // Where the field is, for a sheet puts its content in later.
                LaunchedEffect(Unit) { focus.requestFocus() }
                Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    SectionHeader("What do you want to work on?")
                    FlowField(
                        said, { graph.board.drafts[DRAFT] = it }, "Describe it in your own words", style = Type.body, minLines = 2, maxLines = 10,
                        keyboard = KeyboardOptions(KeyboardCapitalization.Sentences, autoCorrectEnabled = true), field = Modifier.focusRequester(focus).testTag("start.said"),
                    )
                    Text("Starts right away. Splits into tasks only if the job needs it.", style = Type.caption, color = Flow.muted)
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                SectionHeader(state.daemon?.machineLabel?.let { "Where on $it" } ?: "Where", Modifier.padding(horizontal = 16.dp))
                Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    // The one it was opened from is there even when it isn't on the board.
                    val known = folders.map { it.root }
                    (listOfNotNull(root?.takeIf { it !in known }) + known + HOME).forEach { r ->
                        ChoiceChip(title(r), chosen == Spot.There(r) || (chosen == Spot.Shell && folder == r), {
                            lastFolder = r
                            if (chosen != Spot.Shell) choose(Spot.There(r))
                        }, Modifier.testTag("start.folder.${if (r == HOME) "home" else title(r)}"))
                    }
                }
                Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (!isOld) {
                        ChoiceChip("New folder", chosen == Spot.New, { choose(Spot.New) }, Modifier.testTag("start.new"), Icons.Default.Add)
                        ChoiceChip("Clone repo", chosen == Spot.Clone, { choose(Spot.Clone) }, Modifier.testTag("start.clone"), Icons.Default.ArrowDownward)
                    }
                    ChoiceChip("Terminal", chosen == Spot.Shell, { choose(if (chosen == Spot.Shell) Spot.There(folder) else Spot.Shell) }, Modifier.testTag("start.shell"), Icons.Default.Terminal)
                }
                Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (chosen == Spot.New) {
                        FlowField(name, { name = it }, suggested.ifEmpty { "Folder name" }, style = Type.monoBody, singleLine = true, keyboard = plain, field = Modifier.testTag("start.new.name"))
                        val parent = board?.newIn
                        val made = start.folderName
                        if (parent != null && made != null) Text("Makes ${FlowClientRules.abbreviate(parent, state.home)}/$made with an empty Git repository.", Modifier.testTag("start.new.makes"), style = Type.caption, color = Flow.muted)
                    }
                    if (chosen == Spot.Clone) {
                        FlowField(repository, { repository = it }, "owner/repo or its address", style = Type.monoBody, singleLine = true, keyboard = plain.copy(keyboardType = KeyboardType.Uri), field = Modifier.testTag("start.clone.from"))
                    }
                    if (!isOld && chosen != Spot.Shell) {
                        Trust(start.trust, if (chosen == Spot.New) "It is new, so the agent has no reason to stop and ask." else "The agent starts without asking. Files in it can then run code on your Mac.") { trust = it }
                    }
                }
            }
            if (chosen != Spot.Shell) {
                Column(Modifier.onGloballyPositioned { peopleAt = it.positionInParent().y.toInt() }.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    SectionHeader("Who works on it")
                    FlowCard {
                        val usual = harnessTitle(board?.usual ?: state.defaultKind)
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(team?.summary ?: "Auto · $usual", Modifier.testTag("start.who"), style = Type.title, color = Flow.ink)
                                Text(if (team?.helpers?.isNotEmpty() == true) "The first one leads and gives the others work." else "One agent. It asks you before it gets help.", style = Type.caption, color = Flow.muted)
                            }
                            SecondaryButton(if (isChoosing) "Close" else "Change", { isChoosing = !isChoosing }, Modifier.testTag("start.change"))
                        }
                        if (isChoosing) {
                            Spacer(Modifier.height(8.dp))
                            val pick = { t: Team? -> team = t; isChoosing = false }
                            Choice("auto", "Auto", usual, team == null) { pick(null) }
                            val harnesses = board?.harnesses?.ifEmpty { null } ?: state.harnesses.filter { it.installed }.map { it.name }
                            harnesses.forEach { h -> Team(Seat("lead", h)).let { t -> Choice(h, harnessTitle(h), "One agent, set up as on your Mac", team == t) { pick(t) } } }
                            // One agent without a model of its own is a harness, picked above.
                            teams?.templates.orEmpty().filter { it.missing.isEmpty() && it.team.helpers.isNotEmpty() }.forEach { t -> Choice(t.name, t.title, "${t.about} ${t.team.summary}.", team == t.team) { pick(t.team) } }
                        }
                    }
                }
            }
        }
        Hairline()
        Column(Modifier.background(Flow.panelGround).imePadding().padding(horizontal = 16.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            refusal?.let { InlineError(it, tag = "start.refusal") { refusal = null } }
            PrimaryButton(action, ::go, Modifier.fillMaxWidth().testTag("start.go"), enabled = !isBusy && (chosen == Spot.Shell || start.isReady))
        }
    }
}

private val plain = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false)

@Composable
private fun Trust(isOn: Boolean, about: String, onChange: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().testTag("start.trust").toggleable(isOn, role = Role.Switch, onValueChange = onChange).heightIn(min = Flow.touch).padding(vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text("Trust this folder", style = Type.callout, color = Flow.ink)
            Text(about, style = Type.caption, color = Flow.muted)
        }
        Switch(isOn, null, colors = SwitchDefaults.colors(checkedTrackColor = Flow.online, checkedThumbColor = androidx.compose.ui.graphics.Color.White, uncheckedTrackColor = Flow.surfaceElevated, uncheckedBorderColor = Flow.borderStrong, uncheckedThumbColor = Flow.muted))
    }
}

@Composable
private fun Choice(id: String, name: String, about: String, isOn: Boolean, onPick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().testTag("start.who.$id").clickable(role = Role.RadioButton, onClick = onPick).semantics { selected = isOn }.heightIn(min = Flow.touch).padding(vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(if (isOn) Icons.Default.CheckCircle else Icons.Default.RadioButtonUnchecked, null, Modifier.size(20.dp), tint = if (isOn) Flow.ink else Flow.faint)
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(name, style = Type.callout, color = Flow.ink)
            Text(about, style = Type.caption, color = Flow.muted)
        }
    }
}
