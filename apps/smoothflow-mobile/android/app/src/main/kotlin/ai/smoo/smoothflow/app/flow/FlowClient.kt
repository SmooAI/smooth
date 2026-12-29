package ai.smoo.smoothflow.app.flow

import ai.smoo.smoothflow.app.store.FlowSettingsRepository
import ai.smoo.smoothflow.app.store.PairingRepository
import ai.smoo.smoothflow.app.store.TailnetMac
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

/** There is no connection to ask on, or it went away while waiting. The app says that in its own place. */
class NotConnected : Exception("not connected")

/** Where pairing stands, for the screens. */
data class PairingState(
    /** The name of the Mac a pairing is waiting on ("" when it didn't say); null when none is. */
    val waitingFor: String? = null,
    /** One line about the last attempt. */
    val message: String? = null,
    /** The pairing in use for the current Mac. */
    val current: FlowPairing? = null,
    /** True while frames to it are sealed. */
    val encrypted: Boolean = false,
) {
    val isPairing: Boolean get() = waitingFor != null
}

/**
 * Owns the connection and pumps its frames into the store. One per process; the screens call its
 * verbs. It talks to the paired Mac at the Mac's own address, or, in dev mode, to the mock.
 *
 * Once this phone is paired with a Mac ([beginPairing], from a scanned or pasted
 * `smoothflow://pair?…` link), every frame both ways is sealed. [FlowE2EState] holds those
 * decisions and [PairingRepository] the keys. The mock speaks the same protocol.
 *
 * [scope] must run one thing at a time: everything here is touched from it alone.
 */
@Suppress("TooManyFunctions")
class FlowClient(
    val store: FlowStore,
    private val settings: FlowSettingsRepository,
    private val pairings: PairingRepository,
    private val scope: CoroutineScope,
    deviceLabel: String,
    private val dialer: (String) -> FlowSocket = { MacSocket(it) },
    /** Another Mac, or none: what the board knew isn't true any more. */
    private val onReset: () -> Unit = {},
    /** What else is kept for a Mac that is forgotten. */
    private val onForget: suspend (daemonDevice: String) -> Unit = {},
) {
    private val label = deviceLabel.ifBlank { "Android" }
    private var pump: Job? = null
    private var pairingTimeout: Job? = null
    private var socket: FlowSocket? = null
    private val e2e = FlowE2EState(label)

    /** The Mac at its own address that the live socket goes to; null = the mock. */
    private var tailnet: TailnetMac? = null

    /** The link whose Mac is being dialled for the first time. */
    private var linkToSend: PairingLink? = null

    /** Terminals on screen: which sessions stream `flow.output`, and where it goes. */
    private val terminals = TerminalAttachments()

    /**
     * Every outbound frame, in order: keystrokes, detach → attach → resize and the counter of the
     * encryption all depend on frames leaving in the order they were made.
     */
    private val outbox = Channel<FlowOutbound>(Channel.UNLIMITED)

    init {
        scope.launch {
            // Nothing readable ever goes to a Mac's own address.
            for (frame in outbox) e2e.outbound(frame.toJson(), sealedOnly = tailnet != null)?.let(::sendRaw)
        }
    }

    /** The Macs this phone has paired with. */
    val paired: StateFlow<List<FlowPairing>> = pairings.pairings
    private val _pairing = MutableStateFlow(PairingState())
    val pairing: StateFlow<PairingState> = _pairing.asStateFlow()

    private fun showPairing(change: (PairingState) -> PairingState = { it }) = _pairing.update {
        change(it).copy(waitingFor = (e2e.pending?.link ?: linkToSend)?.let { OutsidePairing.name(it, "your Mac") }, current = e2e.pairing, encrypted = e2e.isOpen)
    }

    /** Something to say on the Pair page. */
    fun say(message: String?) = _pairing.update { it.copy(message = message) }

    // Connection

    /** Tear down any live socket and dial whatever the settings now point at. */
    fun reconnect() {
        scope.launch { redial() }
    }

    /** Somebody is looking again: don't make them wait for the next dial. */
    fun wake() {
        scope.launch {
            val waiting = store.value.connection is FlowConnection.Offline && linkToSend == null && e2e.pending == null
            if (waiting && (settings.value.useMock || settings.value.tailnetMac != null)) redial()
        }
    }

    private suspend fun redial() {
        settings.ready()
        dial(settings.value.run { if (useMock) null else tailnetMac })
    }

    private fun dial(mac: TailnetMac?) {
        teardown()
        tailnet = mac
        store.reset()
        onReset()
        dropDiffRequests()
        e2e.close()
        showPairing()
        store.setConnection(FlowConnection.Connecting)

        val now = settings.value
        val url = when {
            mac != null -> mac.socket?.let { MacSocket.phoneUrl(it, now.deviceId) } ?: return offline("This Mac's address isn't valid. Pair it again.")
            now.useMock -> MacSocket.phoneUrl(now.mockUrl, now.deviceId) ?: return offline("Mock URL isn't valid. Fix it in Connect.")
            else -> {
                pump = scope.launch { findPairedMac() }
                return
            }
        }
        val dialled = dialer(url)
        socket = dialled
        pump = scope.launch {
            pairings.load()
            dialled.events.collect(::handle)
        }
    }

    private fun offline(why: String) = store.setConnection(FlowConnection.Offline(why))

    /** The settings name no Mac. If this phone is paired with one all the same, go back to it. */
    private suspend fun findPairedMac() {
        val known = pairings.read()
        val last = known?.lastOrNull { it.address != null }
        val address = last?.address ?: return offline(if (known == null) UNREADABLE else SCAN)
        settings.update { s ->
            // The Mac knows this phone by the name it had when they paired.
            s.copy(tailnetMac = TailnetMac(last.daemonDevice, address), deviceId = last.phoneDevice ?: s.deviceId)
        }
        reconnect()
    }

    private fun teardown() {
        pump?.cancel()
        pump = null
        socket = null
        dropBoardAsks()
    }

    private suspend fun handle(event: SocketEvent) {
        when (event) {
            SocketEvent.Connected -> connected()
            is SocketEvent.Disconnected -> {
                // The first dial to a new Mac is the pairing page's business until its time is up.
                store.setConnection(if (linkToSend == null) FlowConnection.Offline(event.reason) else FlowConnection.Connecting)
                // The socket re-dials by itself; `Connected` opens the channel and says hello again.
                e2e.close()
                showPairing()
                // Replies to what was asked on the dead socket never come.
                dropDiffRequests()
                dropBoardAsks()
            }
            is SocketEvent.Frame -> runCatching { Json.parseToJsonElement(event.text) as JsonObject }.getOrNull()?.let { onFrame(it) }
        }
    }

    private suspend fun connected() {
        val mac = tailnet
        val link = linkToSend
        when {
            mac == null -> {
                store.setConnection(FlowConnection.Connected)
                // The mock has one identity; a pairing made against it is keyed by the name it gave.
                openChannel(settings.value.mockDaemonDevice)
                send(FlowOutbound.Hello)
            }
            link != null -> {
                linkToSend = null
                sendPairing(link)
            }
            openChannel(mac.device) -> {
                store.setConnection(FlowConnection.Connected)
                send(FlowOutbound.Hello)
            }
            pairings.read() == null -> offline(UNREADABLE)
            else -> forgetTailnetMac("This phone isn't paired with that Mac any more. Scan its code again.")
        }
    }

    /** One inbound frame: a pairing reply, a control frame, sealed data, or (unpaired) a plain frame. */
    private suspend fun onFrame(frame: JsonObject) {
        when (val r = e2e.inbound(frame)) {
            is FlowE2EState.Inbound.Apply -> FlowFrames.decode(r.frame)?.let(::apply)
            is FlowE2EState.Inbound.SendRaw -> {
                r.frames.forEach(::sendRaw)
                showPairing()
            }
            is FlowE2EState.Inbound.Paired -> completePairing(r.pairing)
            is FlowE2EState.Inbound.PairFailed -> {
                pairingTimeout?.cancel()
                showPairing { it.copy(message = "Pairing failed — show a fresh QR on the Mac and scan again. (${r.message})") }
                if (tailnet != null) reconnect()
            }
            // The Mac no longer knows this pairing: forget it here too, and say so. Silently going
            // on without encryption is the one thing this must never do.
            is FlowE2EState.Inbound.Revoked -> {
                pairings.remove(r.pairing.daemonDevice)
                showPairing { it.copy(message = "${r.pairing.daemonLabel} no longer trusts this phone — pair it again. (${r.message})") }
                if (tailnet?.device == r.pairing.daemonDevice) forgetTailnetMac("${r.pairing.daemonLabel} no longer trusts this phone. Scan its code again.")
            }
            FlowE2EState.Inbound.Required -> say("This Mac only accepts encrypted frames — pair it first.")
            is FlowE2EState.Inbound.Dropped -> Unit
        }
    }

    private fun apply(f: FlowInbound) {
        when (f) {
            // Terminal bytes go straight to the terminal, in arrival order, never through the store.
            is FlowInbound.Output -> terminals.output(f.id, f.data)
            is FlowInbound.Board -> answerBoard(f.ref, runCatching { unwrapBoard(f.status, f.data) })
            is FlowInbound.Error -> onError(f)
            is FlowInbound.DiffChanged -> onDiffChanged(f.id)
            is FlowInbound.Diff -> onDiffReply(f)
            is FlowInbound.Hello -> {
                store.apply(f)
                // A hello follows every dial and every pairing: a Mac that just met this socket has
                // no attach from us, so ask again (detach first, so one that did keep it doesn't
                // stream twice).
                terminals.reattach().forEach(::send)
                openDiffs.forEach { requestDiff(it) }
            }
            else -> store.apply(f)
        }
    }

    /** Start the encrypted session for [device] if this phone is paired with it. True = encrypted. */
    private suspend fun openChannel(device: String?): Boolean {
        var known = pairings.pairingFor(device)
        val at = tailnet?.address
        val me = settings.value.deviceId
        if (known != null && at != null && (known.address != at || known.phoneDevice != me)) {
            known = known.copy(address = at, phoneDevice = me)
            pairings.upsert(known)
        }
        val open = e2e.openFor(known)
        showPairing()
        open?.let(::sendRaw)
        return open != null
    }

    /** The Mac at this address is no use without a pairing: stop dialling it. */
    private suspend fun forgetTailnetMac(why: String) {
        settings.update { it.copy(tailnetMac = null) }
        tailnet = null
        e2e.close()
        showPairing()
        offline(why)
        // Last: this may be running inside the pump.
        teardown()
    }

    // Pairing

    /** Pair with the Mac a scanned or pasted link names. In dev mode a link without an address is the mock's. */
    fun beginPairing(link: PairingLink) {
        scope.launch {
            settings.ready()
            say(null)
            val address = link.direct
            if (address != null) {
                linkToSend = link
                dial(TailnetMac(link.daemonDevice, address))
                giveUpPairing(link)
            } else if (settings.value.useMock && store.value.connection == FlowConnection.Connected) {
                sendPairing(link)
            } else {
                say("That code doesn't say where your Mac is. Update SmoothFlow on the Mac, turn on Tailscale, then scan a new code.")
            }
        }
    }

    private fun sendPairing(link: PairingLink) {
        try {
            sendRaw(e2e.begin(link))
            showPairing()
            giveUpPairing(link)
        } catch (e: FlowE2EException) {
            e2e.cancelPending()
            showPairing { it.copy(message = "Couldn't start pairing: ${e.message}") }
            if (tailnet != null) reconnect()
        }
    }

    /** Half a minute without an answer ends a pairing. */
    private fun giveUpPairing(link: PairingLink) {
        pairingTimeout?.cancel()
        pairingTimeout = scope.launch {
            delay(30.seconds)
            if (e2e.pending?.link != link && linkToSend != link) return@launch
            e2e.cancelPending()
            linkToSend = null
            val mac = OutsidePairing.name(link, "your Mac")
            if (tailnet == null) {
                showPairing { it.copy(message = "No answer from $mac — is it online and the QR still fresh?") }
            } else {
                showPairing { it.copy(message = "No answer from $mac. Is Tailscale on, there and on this phone?") }
                reconnect()
            }
        }
    }

    private suspend fun completePairing(pairing: FlowPairing) {
        pairingTimeout?.cancel()
        pairings.upsert(pairing)
        val at = tailnet
        if (at != null) {
            tailnet = at.copy(device = pairing.daemonDevice)
            settings.update { it.copy(tailnetMac = tailnet, useMock = false) }
            store.setConnection(FlowConnection.Connected)
        } else {
            settings.update { it.copy(mockDaemonDevice = pairing.daemonDevice) }
        }
        showPairing { it.copy(message = "Paired with ${pairing.daemonLabel}. Frames to it are now end-to-end encrypted.") }
        openChannel(pairing.daemonDevice)
        send(FlowOutbound.Hello)
    }

    /** Forget a Mac. The Mac keeps its side until it is forgotten there too. */
    fun unpair(daemonDevice: String) {
        scope.launch {
            try {
                onForget(daemonDevice)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Its pairing goes all the same; the page of the Mac's screen has a Forget of its own.
            }
            pairings.remove(daemonDevice)
            say(null) // It may still say that they are paired.
            if (settings.value.tailnetMac?.device == daemonDevice) {
                forgetTailnetMac(SCAN)
            } else if (e2e.pairing?.daemonDevice == daemonDevice) {
                reconnect()
            }
        }
    }

    /** Where the Mac's screen answers: the same Mac, with a ticket that is good once. */
    fun screenAddress(ticket: String): String {
        val now = settings.value
        val base = tailnet?.socket ?: now.mockUrl.takeIf { now.useMock }
        val address = base?.let { MacSocket.phoneUrl(it, now.deviceId) } ?: throw NotConnected()
        return "$address&screen=${java.net.URLEncoder.encode(ticket, "UTF-8")}"
    }

    // Asking the Mac (`flow.board`)

    private val boardAsks = HashMap<Int, CompletableDeferred<JsonElement>>()
    private val seq = AtomicInteger()

    /** What the Mac answers. Throws [Refusal] with its own words, or [NotConnected]. */
    suspend fun askBoard(what: String, with: JsonElement): JsonElement = withContext(scope.coroutineContext.minusKey(Job)) {
        if (store.value.connection != FlowConnection.Connected) throw NotConnected()
        val mine = seq.incrementAndGet()
        val answer = CompletableDeferred<JsonElement>()
        boardAsks[mine] = answer
        try {
            send(FlowOutbound.Board(what, with, mine))
            val (limit, tooLate) = limit(what, with)
            withTimeoutOrNull(limit) { answer.await() } ?: throw tooLate
        } finally {
            boardAsks -= mine
        }
    }

    /** Coming back to the app, its connection takes a moment to come back as well. */
    suspend fun <T : Any> reached(ask: suspend () -> T): T = withTimeoutOrNull(12.seconds) {
        var got: T? = null
        while (got == null) {
            try {
                got = ask()
            } catch (_: NotConnected) {
                delay(250.milliseconds)
            }
        }
        got
    } ?: throw NotConnected()

    /** Whichever comes first, the answer or the limit; the other finds nobody waiting. */
    private fun answerBoard(ref: Int, result: Result<JsonElement>): Boolean {
        val waiting = boardAsks.remove(ref) ?: return false
        result.fold(waiting::complete, waiting::completeExceptionally)
        return true
    }

    private fun dropBoardAsks() {
        val all = boardAsks.values.toList()
        boardAsks.clear()
        all.forEach { it.completeExceptionally(NotConnected()) }
    }

    // Verbs

    /** Sealed when paired (it waits until the session opens), else plain to the mock. In order. */
    fun send(frame: FlowOutbound) {
        outbox.trySend(frame)
    }

    private fun sendRaw(frame: JsonObject) {
        socket?.send(frame.toString())
    }

    /** `flow.attach{cols,rows}`: the Mac answers with a full redraw, then streams into [sink]. */
    fun attachTerminal(sessionId: String, cols: Int, rows: Int, sink: (ByteArray) -> Unit) = terminals.attach(sessionId, cols, rows, sink).forEach(::send)

    /** The grid changed: `flow.resize`. Nothing if the terminal isn't attached or the size is unchanged. */
    fun resizeTerminal(sessionId: String, cols: Int, rows: Int) = terminals.resize(sessionId, cols, rows).forEach(::send)

    /** The terminal went away: `flow.detach`, and its output stops being routed. */
    fun detachTerminal(sessionId: String) = terminals.detach(sessionId).forEach(::send)

    /** Raw terminal bytes (keys, pastes, terminal replies). */
    fun input(sessionId: String, data: ByteArray) {
        if (data.isNotEmpty()) send(FlowOutbound.Input(sessionId, data))
    }

    fun approve(session: FlowSession, decision: FlowDecision) {
        val requestId = session.attention?.requestId ?: return
        send(FlowOutbound.Approve(session.id, requestId, decision))
        store.clearAttention(session.id)
    }

    fun steer(sessionId: String, text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return
        store.appendLocalSteer(sessionId, trimmed)
        send(FlowOutbound.Send(sessionId, trimmed))
    }

    /**
     * [kind] is a name from the Mac's harness list; null picks the first installed one. [folder]:
     * where on the Mac it starts, null for the home folder.
     */
    fun newSession(prompt: String, kind: String? = null, folder: String? = null) {
        val trimmed = prompt.trim()
        if (trimmed.isEmpty()) return
        send(FlowOutbound.New(kind = kind ?: store.value.defaultKind, prompt = trimmed, worktree = folder))
    }

    /** A plain terminal, in the home folder unless told where. */
    fun newShell(folder: String? = null) = send(FlowOutbound.New(kind = "shell", prompt = null, worktree = folder))

    fun snapshot(sessionId: String) = send(FlowOutbound.Snapshot(sessionId))
    fun requestHandoff(sessionId: String) = send(FlowOutbound.Handoff(sessionId))
    fun markRead(sessionId: String) = send(FlowOutbound.MarkRead(sessionId))
    fun kill(sessionId: String, resume: Boolean) = send(FlowOutbound.Kill(sessionId, resume))

    // Diff

    private data class DiffRequest(val session: String, val page: Pair<DiffBase, String>? = null, val listing: DiffBase? = null)

    /**
     * seq → what asked, so `flow.error.ref` lands on the right screen. The engine only echoes a
     * seq on errors, so entries for requests that worked stay — one per tap, cleared with the
     * connection. Touched from the UI and the socket collector: concurrent.
     */
    private val diffRequests = ConcurrentHashMap<Int, DiffRequest>()

    /** Sessions whose Diff tab is on screen: they refresh on `flow.diff.changed`. */
    private val openDiffs: MutableSet<String> = ConcurrentHashMap.newKeySet()

    /**
     * `id|base` listings asked for and not yet answered — one in flight per pair. A hunk action
     * brings both `flow.diff.result` and `flow.diff.changed`, and a `stale` error refreshes too;
     * without this the same diff would be fetched twice.
     */
    private val diffInFlight: MutableSet<String> = ConcurrentHashMap.newKeySet()

    /** Listings to ask for again once the in-flight one lands (it may predate the change). */
    private val diffRefetch: MutableSet<String> = ConcurrentHashMap.newKeySet()

    private fun listingKey(id: String, base: DiffBase) = "$id|${base.wire}"

    private fun dropDiffRequests() {
        diffRequests.clear()
        diffInFlight.clear()
        diffRefetch.clear()
        store.endAllPages()
    }

    private fun nextDiffSeq(session: String, page: Pair<DiffBase, String>? = null, listing: DiffBase? = null): Int =
        seq.incrementAndGet().also { diffRequests[it] = DiffRequest(session, page, listing) }

    /** Replies carry no seq: a listing is matched by (id, base); a refresh asked for meanwhile goes out now. */
    private fun onDiffReply(f: FlowInbound.Diff) {
        store.apply(f)
        if (f.path != null) return
        val key = listingKey(f.id, f.base)
        diffInFlight -= key
        if (diffRefetch.remove(key) && f.base == store.value.diffBase(f.id)) requestDiff(f.id)
    }

    private fun onError(f: FlowInbound.Error) {
        if (f.error.ref?.let { answerBoard(it, Result.failure(Refusal(f.error.message))) } == true) return
        val req = f.error.ref?.let { diffRequests.remove(it) }
        if (req == null) {
            store.apply(f)
            return
        }
        store.setDiffNotice(req.session, DiffNotice(f.error.message, isError = true, code = f.error.code))
        req.page?.let { (base, path) -> store.endPage(req.session, base, path) }
        req.listing?.let { diffInFlight -= listingKey(req.session, it) }
        // The hunk changed under us: the spec says refresh.
        if (f.error.code == "stale") requestDiff(req.session)
    }

    private fun onDiffChanged(id: String) {
        if (id in openDiffs) {
            store.dropDiffs(id, store.value.diffBase(id))
            requestDiff(id)
        } else {
            // Nobody is looking: forget it, so the next open fetches fresh.
            store.dropDiffs(id, null)
        }
    }

    fun diffAppeared(sessionId: String) { openDiffs += sessionId }
    fun diffDisappeared(sessionId: String) { openDiffs -= sessionId }

    /** The full listing of the session's current base (or [base], which becomes the pick). */
    fun requestDiff(sessionId: String, base: DiffBase? = null) {
        base?.let { store.setDiffBase(sessionId, it) }
        val b = base ?: store.value.diffBase(sessionId)
        val key = listingKey(sessionId, b)
        if (!diffInFlight.add(key)) {
            diffRefetch += key
            return
        }
        send(FlowOutbound.Diff(sessionId, b, null, nextDiffSeq(sessionId, listing = b)))
    }

    /** One file's hunks — a noise file being shown, or a budget stub (paging by file). */
    fun requestDiffPage(sessionId: String, base: DiffBase, path: String) {
        if (!store.beginPage(sessionId, base, path)) return
        send(FlowOutbound.Diff(sessionId, base, path, nextDiffSeq(sessionId, base to path)))
    }

    fun revertHunk(sessionId: String, base: DiffBase, hunkId: String) {
        store.setDiffNotice(sessionId, null)
        send(FlowOutbound.DiffRevert(sessionId, base, hunkId, nextDiffSeq(sessionId)))
    }

    fun stageHunk(sessionId: String, hunkId: String, unstage: Boolean) {
        store.setDiffNotice(sessionId, null)
        val seq = nextDiffSeq(sessionId)
        send(if (unstage) FlowOutbound.DiffUnstage(sessionId, hunkId, seq) else FlowOutbound.DiffStage(sessionId, hunkId, seq))
    }

    /** Every pending comment in one `flow.diff.review` — one steer. Cleared on the engine's result; kept (and the `blocked` reason shown) when refused. */
    fun sendReview(sessionId: String, base: DiffBase) {
        val comments = store.value.comments(sessionId)
        if (comments.isEmpty()) return
        store.setDiffNotice(sessionId, null)
        send(FlowOutbound.DiffReview(sessionId, base, comments, nextDiffSeq(sessionId)))
    }

    companion object {
        const val TOO_OLD = "Your Mac doesn't answer about projects. Update Smooth on it."
        private const val SCAN = "Scan the code on your Mac: Settings, Phones."
        private const val UNREADABLE = "This phone can't read its pairings right now. Restart it, or scan the code on your Mac again."

        /**
         * How long an answer may take, and what it means when none came. A Mac from before
         * `flow.board` never answers; `th` itself has 30 s, and five minutes for a clone. A piece of
         * a photo is half a megabyte, which a phone with one bar needs minutes for.
         */
        fun limit(what: String, with: JsonElement): Pair<Duration, Exception> = when {
            what == "attach" -> 180.seconds to NotConnected()
            (with as? JsonObject)?.containsKey("clone") == true -> 310.seconds to Refusal(TOO_OLD)
            else -> 35.seconds to Refusal(TOO_OLD)
        }

        /** The answer to one `flow.board`, or what went wrong in the Mac's own words. */
        fun unwrapBoard(status: Int, data: JsonElement): JsonElement {
            if (status == 200) return data
            throw Refusal((data as? JsonObject)?.str("error") ?: "Your Mac couldn't do that ($status).")
        }
    }
}
