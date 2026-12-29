package ai.smoo.smoothflow.app.flow

import ai.smoo.smoothflow.app.store.FlowSettings
import ai.smoo.smoothflow.app.store.FlowSettingsRepository
import ai.smoo.smoothflow.app.store.MemoryText
import ai.smoo.smoothflow.app.store.PairingRepository
import ai.smoo.smoothflow.app.store.SavedText
import ai.smoo.smoothflow.app.store.TailnetMac
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The connection's decisions, against a Mac simulated here. Covers what iOS PairingTests does. */
@OptIn(ExperimentalCoroutinesApi::class)
class FlowClientTest {
    private val address = "https://studio.tail1.ts.net:8447"
    private val daemonSecret = ByteArray(32) { (it + 3).toByte() }
    private val link = PairingLink(pairingId = "1a2b3c4d", daemonDevice = "daemon-a", daemonPublicKey = FlowE2E.publicKey(daemonSecret), code = ByteArray(16) { 5 }, label = "studio", direct = address)

    private class Wire(val url: String) : FlowSocket {
        val arriving = Channel<SocketEvent>(Channel.UNLIMITED)
        val sent = mutableListOf<JsonObject>()
        override val events = arriving.receiveAsFlow()
        override fun send(text: String) = sent.add(Json.parseToJsonElement(text).jsonObject)
        fun say(frame: JsonObject) { arriving.trySend(SocketEvent.Frame(frame.toString())) }
        fun open() { arriving.trySend(SocketEvent.Connected) }
    }

    /** The Mac's side of one sealed connection. */
    private class Mac(private val pairingKey: ByteArray, private val wire: Wire) {
        private var key = ByteArray(0)
        private var n = 0L
        fun openSession() {
            val phoneSalt = FlowE2E.unb64(wire.sent.last { it.str("type") == "flow.e2e.open" }.str("salt")!!)!!
            val salt = ByteArray(16) { 9 }
            key = FlowE2E.deriveSessionKey(pairingKey, phoneSalt, salt)
            wire.say(buildJsonObject { put("channel", "flow"); put("v", 1); put("type", "flow.e2e.open"); put("salt", FlowE2E.b64(salt)) })
        }
        fun say(text: String) {
            n += 1
            wire.say(buildJsonObject { put("channel", "flow"); put("v", 1); put("n", n); put("ct", FlowE2E.b64(FlowE2E.seal(key, FlowE2E.DIR_DAEMON_TO_PHONE, n, text.toByteArray()))) })
        }
        fun heard(): List<JsonObject> = wire.sent.filter { it.containsKey("ct") && it.str("type") != "flow.pair" }.map {
            Json.parseToJsonElement(String(FlowE2E.open(key, FlowE2E.DIR_PHONE_TO_DAEMON, it.num("n")!!.toLong(), FlowE2E.unb64(it.str("ct")!!)!!))).jsonObject
        }
    }

    private class Fixture(scope: TestScope, saved: SavedText, start: FlowSettings) {
        val wires = mutableListOf<Wire>()
        val store = FlowStore()
        val settings = FlowSettingsRepository(MemoryText(start.encode()), start, scope.backgroundScope)
        val pairings = PairingRepository(saved)
        var resets = 0
        val forgotten = mutableListOf<String>()
        var canForget = true
        val client = FlowClient(store, settings, pairings, scope.backgroundScope, "Pixel", { Wire(it).also(wires::add) }, { resets++ }, {
            check(canForget) { "locked" }
            forgotten += it
        })
    }

    private val paired = FlowPairing("daemon-a", "studio", "01".repeat(32), "", 0, address, "phone-old")
    private fun saved(vararg p: FlowPairing) = MemoryText(Json.encodeToString(ListSerializer(FlowPairing.serializer()), p.toList()))
    private fun TestScope.fixture(saved: SavedText = MemoryText(), start: FlowSettings = FlowSettings(deviceId = "phone-new")) = Fixture(this, saved, start)
    private val toMac = FlowSettings(deviceId = "phone-old", tailnetMac = TailnetMac("daemon-a", address))

    private fun TestScope.sealed(f: Fixture): Mac {
        f.client.reconnect()
        runCurrent()
        val wire = f.wires.last()
        wire.open()
        runCurrent()
        return Mac(paired.key, wire).also { it.openSession(); runCurrent() }
    }

    @Test
    fun `a phone that lost its settings goes back to its Mac`() = runTest {
        val f = fixture(saved(paired))
        f.client.reconnect()
        runCurrent()
        assertEquals(TailnetMac("daemon-a", address), f.settings.value.tailnetMac)
        assertEquals("the Mac knows it by that name", "phone-old", f.settings.value.deviceId)
        assertEquals("wss://studio.tail1.ts.net:8447/api/flow/phone?device=phone-old", f.wires.single().url)
    }

    @Test
    fun `keys that can't be read are not forgotten`() = runTest {
        val locked = object : SavedText {
            var isLocked = true
            val inner = saved(paired)
            override suspend fun read() = if (isLocked) error("locked") else inner.read()
            override suspend fun write(text: String) = inner.write(text)
        }
        val f = fixture(locked)
        f.client.reconnect()
        runCurrent()
        assertTrue(f.store.value.connection is FlowConnection.Offline)
        assertTrue(f.wires.isEmpty())
        locked.isLocked = false
        f.client.reconnect()
        runCurrent()
        assertEquals("daemon-a", f.settings.value.tailnetMac?.device)
    }

    @Test
    fun `without a Mac it says to scan`() = runTest {
        val f = fixture(saved(paired.copy(address = null)))
        f.client.reconnect()
        runCurrent()
        assertEquals(FlowConnection.Offline("Scan the code on your Mac: Settings, Phones."), f.store.value.connection)
        assertNull(f.settings.value.tailnetMac)
    }

    @Test
    fun `everything to a paired Mac is sealed, in order`() = runTest {
        val f = fixture(saved(paired), toMac)
        val mac = sealed(f)
        assertTrue(f.client.pairing.value.encrypted)
        assertEquals("flow.hello", mac.heard().single().str("type"))
        mac.say("""{"channel":"flow","type":"flow.hello","daemon":{"version":"1","machine_label":"studio"},"sessions":[{"id":"a","title":"t","state":"idle"}]}""")
        runCurrent()
        assertEquals("studio", f.store.value.daemon?.machineLabel)
        f.client.steer("a", "  go on ")
        f.client.input("a", "ls".toByteArray())
        f.client.input("a", ByteArray(0))
        runCurrent()
        assertEquals(listOf("flow.hello", "flow.send", "flow.input"), mac.heard().map { it.str("type") })
        assertTrue("no plain frame ever", f.wires.single().sent.all { it.containsKey("ct") || it.str("type") == "flow.e2e.open" })
    }

    @Test
    fun `a Mac this phone has no key for is never sent anything`() = runTest {
        val f = fixture(MemoryText(), toMac)
        f.client.reconnect()
        runCurrent()
        f.wires.single().open()
        f.client.steer("a", "secret")
        runCurrent()
        assertTrue(f.wires.single().sent.isEmpty())
        assertNull(f.settings.value.tailnetMac)
        assertTrue(f.store.value.connection is FlowConnection.Offline)
    }

    @Test
    fun `pairs from a link and then speaks sealed`() = runTest {
        val f = fixture()
        f.client.beginPairing(link)
        runCurrent()
        assertTrue(f.client.pairing.value.isPairing)
        val wire = f.wires.single()
        wire.open()
        runCurrent()
        val request = wire.sent.single()
        assertEquals("flow.pair", request.str("type"))
        val key = FlowE2E.derivePairingKey(FlowE2E.sharedSecret(daemonSecret, FlowE2E.unb64url(request.str("pk")!!)!!), link.code, link.pairingId)
        val ok = """{"type":"flow.pair.ok","device":"daemon-a","label":"studio","protocol":1}"""
        wire.say(buildJsonObject { put("channel", "flow"); put("v", 1); put("type", "flow.pair"); put("n", 1); put("ct", FlowE2E.b64(FlowE2E.seal(key, FlowE2E.DIR_DAEMON_TO_PHONE, 1, ok.toByteArray()))) })
        runCurrent()
        assertFalse(f.client.pairing.value.isPairing)
        assertEquals(TailnetMac("daemon-a", address), f.settings.value.tailnetMac)
        val mac = Mac(key, wire)
        mac.openSession()
        runCurrent()
        assertTrue(f.client.pairing.value.encrypted)
        assertEquals(listOf("flow.hello"), mac.heard().map { it.str("type") })
        val kept = f.pairings.load().single()
        assertEquals(address, kept.address)
        assertEquals("phone-new", kept.phoneDevice)
        assertFalse("a pairing in a log shows no key", kept.toString().contains(kept.keyHex))

        // Forgotten on the same page: it no longer says that they are paired.
        assertTrue(f.client.pairing.value.message!!.startsWith("Paired with"))
        f.client.unpair("daemon-a")
        runCurrent()
        assertFalse(f.client.pairing.value.message.orEmpty().startsWith("Paired with"))
    }

    @Test
    fun `a link from outside does nothing until the person says so, and then once`() = runTest {
        val f = fixture(saved(paired), toMac)
        sealed(f)
        val outside = OutsidePairing(f.client::beginPairing)
        val evil = link.copy(daemonDevice = "daemon-b", direct = "https://evil.example.test")
        val nothing = {
            runCurrent()
            assertEquals("no other Mac is dialled", 1, f.wires.size)
            assertFalse(f.client.pairing.value.isPairing)
            assertEquals(toMac.tailnetMac, f.settings.value.tailnetMac)
            assertEquals(FlowConnection.Connected, f.store.value.connection)
        }
        outside.arrived(evil)
        nothing()
        assertEquals(evil, outside.link.value)
        outside.drop()
        nothing()
        assertNull(outside.link.value)
        assertFalse("it was cancelled", outside.connect(evil))
        nothing()
        // Another link came between reading and tapping.
        outside.arrived(evil)
        outside.arrived(link)
        assertFalse(outside.connect(evil))
        nothing()
        assertEquals(link, outside.link.value)
        assertTrue(outside.connect(link))
        assertFalse("a second tap", outside.connect(link))
        runCurrent()
        assertEquals(2, f.wires.size)
        assertTrue(f.client.pairing.value.isPairing)
        assertNull(outside.link.value)
    }

    @Test
    fun `a link from outside shows who it says and where it really goes`() {
        fun at(address: String?) = OutsidePairing.host(link.copy(direct = address))
        assertEquals("studio", OutsidePairing.name(link))
        assertEquals("studio.tail1.ts.net:8447", at(address))
        assertEquals("evil.example.test", at("https://studio.tail1.ts.net@evil.example.test/studio.tail1.ts.net"))
        assertNull(at(null))
        assertNull(at("http://studio.tail1.ts.net"))
        val long = at("https://studio.tail1.ts.net.${"a".repeat(60)}.evil.example.test")!!
        assertEquals("the end says whose it is", 61, long.length)
        assertTrue(long.startsWith("…") && long.endsWith("a.evil.example.test"))
        assertEquals("a Mac", OutsidePairing.name(link.copy(label = "\u202e\n ")))
        assertEquals(40, OutsidePairing.name(link.copy(label = "x".repeat(500))).length)
    }

    @Test
    fun `an unanswered pairing ends after half a minute`() = runTest {
        val f = fixture()
        f.client.beginPairing(link)
        runCurrent()
        advanceTimeBy(31_000)
        runCurrent()
        assertFalse(f.client.pairing.value.isPairing)
        assertEquals("No answer from studio. Is Tailscale on, there and on this phone?", f.client.pairing.value.message)
        assertNull(f.settings.value.tailnetMac)
    }

    @Test
    fun `a link without an address is no use`() = runTest {
        val f = fixture()
        f.client.beginPairing(link.copy(direct = null))
        runCurrent()
        assertTrue(f.client.pairing.value.message!!.startsWith("That code doesn't say where your Mac is."))
        assertTrue(f.wires.isEmpty())
    }

    @Test
    fun `a revoked phone forgets the Mac and says so`() = runTest {
        val f = fixture(saved(paired), toMac)
        sealed(f)
        f.wires.single().say(buildJsonObject { put("channel", "flow"); put("type", "flow.error"); put("code", "e2e_revoked"); put("message", "gone") })
        runCurrent()
        assertTrue(f.pairings.load().isEmpty())
        assertNull(f.settings.value.tailnetMac)
        assertEquals(FlowConnection.Offline("studio no longer trusts this phone. Scan its code again."), f.store.value.connection)
        assertFalse(f.client.pairing.value.encrypted)
    }

    @Test
    fun `forgetting the Mac stops dialling it`() = runTest {
        val f = fixture(saved(paired), toMac)
        sealed(f)
        f.client.unpair("daemon-a")
        runCurrent()
        assertNull(f.settings.value.tailnetMac)
        assertTrue(f.store.value.connection is FlowConnection.Offline)
        f.client.wake()
        runCurrent()
        assertEquals(1, f.wires.size)
    }

    @Test
    fun `forgetting a Mac forgets what else is kept for it`() = runTest {
        val f = fixture(saved(paired, paired.copy(daemonDevice = "daemon-b")), toMac)
        sealed(f)
        f.client.say("Paired with other.")
        f.client.unpair("daemon-b")
        runCurrent()
        assertEquals(listOf("daemon-b"), f.forgotten)
        assertNull(f.client.pairing.value.message)
        assertEquals("the one in use stays", toMac.tailnetMac, f.settings.value.tailnetMac)
        assertEquals(1, f.wires.size)
        // And the pairing goes also when the rest can't be read.
        f.canForget = false
        f.client.unpair("daemon-a")
        runCurrent()
        assertTrue(f.pairings.load().isEmpty())
        assertNull(f.settings.value.tailnetMac)
    }

    @Test
    fun `the board answers, refuses, and is not waited for after a drop`() = runTest {
        val f = fixture(saved(paired), toMac)
        assertNotNull(runCatching { f.client.askBoard("", JsonNull) }.exceptionOrNull() as? NotConnected)
        val mac = sealed(f)
        fun lastRef() = mac.heard().last { it.str("type") == "flow.board" }.num("seq")!!.toInt()
        val good = backgroundScope.async { f.client.askBoard("card", JsonPrimitive("x")) }
        runCurrent()
        mac.say("""{"channel":"flow","type":"flow.board","ref":${lastRef()},"status":200,"data":{"ok":1}}""")
        assertEquals(1.0, good.await().jsonObject.num("ok"))
        val bad = backgroundScope.async { runCatching { f.client.askBoard("card", JsonNull) }.exceptionOrNull() }
        runCurrent()
        mac.say("""{"channel":"flow","type":"flow.board","ref":${lastRef()},"status":404,"data":{"error":"No such task."}}""")
        assertEquals(Refusal("No such task."), bad.await())
        val lost = backgroundScope.async { runCatching { f.client.askBoard("card", JsonNull) }.exceptionOrNull() }
        runCurrent()
        f.wires.single().arriving.trySend(SocketEvent.Disconnected("gone"))
        assertTrue(lost.await() is NotConnected)
        assertEquals(FlowConnection.Offline("gone"), f.store.value.connection)
    }

    @Test
    fun `an old Mac that never answers the board is said to be old`() = runTest {
        val f = fixture(saved(paired), toMac)
        sealed(f)
        val asked = backgroundScope.async { runCatching { f.client.askBoard("", JsonNull) }.exceptionOrNull() }
        advanceTimeBy(36_000)
        assertTrue(asked.await() is Refusal)
    }

    @Test
    fun `a piece of a photo may take minutes, and then the connection is to blame`() = runTest {
        val f = fixture(saved(paired), toMac)
        sealed(f)
        val asked = backgroundScope.async { runCatching { f.client.askBoard("attach", JsonNull) }.exceptionOrNull() }
        advanceTimeBy(179_000)
        assertFalse(asked.isCompleted)
        advanceTimeBy(2_000)
        assertTrue(asked.await() is NotConnected)
        val clone = FlowClient.limit("start", buildJsonObject { put("clone", "x") })
        assertEquals(310L, clone.first.inWholeSeconds)
        assertEquals(Refusal(FlowClient.TOO_OLD), clone.second)
    }

    @Test
    fun `looking again dials right away, but not while pairing`() = runTest {
        val f = fixture(saved(paired), toMac)
        f.client.reconnect()
        runCurrent()
        f.wires.single().arriving.trySend(SocketEvent.Disconnected("gone"))
        runCurrent()
        f.client.wake()
        runCurrent()
        assertEquals(2, f.wires.size)
        f.client.wake()
        runCurrent()
        assertEquals("already connecting", 2, f.wires.size)
        assertEquals(2, f.resets)
    }
}
