package ai.smoo.smoothflow.app

import ai.smoo.smoothflow.app.flow.FlowAttention
import ai.smoo.smoothflow.app.flow.FlowPairing
import ai.smoo.smoothflow.app.flow.FlowSession
import ai.smoo.smoothflow.app.flow.FlowState
import ai.smoo.smoothflow.app.flow.FlowStoreState
import ai.smoo.smoothflow.app.board.WorkName
import ai.smoo.smoothflow.app.store.FlowSettings
import ai.smoo.smoothflow.app.store.FlowSettingsRepository
import ai.smoo.smoothflow.app.store.MemoryText
import ai.smoo.smoothflow.app.store.PairingRepository
import ai.smoo.smoothflow.app.store.SavedText
import ai.smoo.smoothflow.app.store.TailnetMac
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What the phone remembers, and when it speaks up. */
@OptIn(ExperimentalCoroutinesApi::class)
class StoreTest {
    @Test
    fun `settings get a device once and survive a new start`() = runTest {
        val text = MemoryText()
        val first = FlowSettingsRepository(text, FlowSettings(mockUrl = "ws://x/ws"), backgroundScope)
        first.ready()
        val id = first.value.deviceId
        assertTrue(id.startsWith("phone-"))
        first.update { it.copy(tailnetMac = TailnetMac("d", "https://a.ts.net")) }
        val again = FlowSettingsRepository(text, FlowSettings(mockUrl = "ws://x/ws"), backgroundScope)
        again.ready()
        assertEquals(id, again.value.deviceId)
        assertEquals("d", again.value.tailnetMac?.device)
        assertEquals("ws://x/ws", again.value.mockUrl)
    }

    @Test
    fun `older, newer and broken settings`() {
        assertEquals("phone-1", FlowSettings.decode("""{"deviceId":"phone-1","someday":true}""")?.deviceId)
        assertNull(FlowSettings.decode("nonsense"))
        assertNull(FlowSettings.decode(null))
    }

    @Test
    fun `settings that can't be read are not written over`() = runTest {
        var written = 0
        val unreadable = object : SavedText {
            override suspend fun read(): String? = error("locked")
            override suspend fun write(text: String) { written++ }
        }
        FlowSettingsRepository(unreadable, FlowSettings(), backgroundScope).ready()
        runCurrent()
        assertEquals(0, written)
    }

    @Test
    fun `pairings round-trip, rotate in place and go`() = runTest {
        val text = MemoryText()
        val repo = PairingRepository(text)
        fun p(d: String, key: String) = FlowPairing(d, d.uppercase(), key.repeat(32), "")
        repo.upsert(p("a", "01"))
        repo.upsert(p("b", "02"))
        repo.upsert(p("a", "03"))
        assertEquals(2, repo.load().size)
        assertEquals("03".repeat(32), repo.pairingFor("a")?.keyHex)
        assertNull(repo.pairingFor(null))
        repo.remove("a")
        assertEquals(listOf("b"), PairingRepository(text).load().map { it.daemonDevice })
        assertEquals("a broken file is none", emptyList<FlowPairing>(), PairingRepository(MemoryText("{")).load())
    }

    @Test
    fun `alerts only what starts to need the person`() {
        fun state(vararg s: Pair<String, FlowState>) = FlowStoreState(sessions = s.associate { (id, st) ->
            id to FlowSession(id = id, title = id, state = st, attention = if (st == FlowState.NEEDS_YOU) FlowAttention("question", "Which one?") else null)
        })
        val before = state("a" to FlowState.WORKING, "b" to FlowState.NEEDS_YOU)
        val now = state("a" to FlowState.NEEDS_YOU, "b" to FlowState.NEEDS_YOU, "new" to FlowState.NEEDS_YOU)
        assertEquals("not again for b, and not for what was there on arrival", listOf(Alert("a", "a needs you", "Which one?")), Alert.between(before, now))
        assertTrue(Alert.between(now, before).isEmpty())
    }

    @Test
    fun `a title starts with the work`() {
        assertEquals("Fix the login", WorkName.of("SMOODEV-12: Fix the login"))
        assertEquals("fix-the-login", WorkName.of("SMOODEV-12-fix-the-login"))
        assertEquals("nothing but a key stays", "SMOODEV-12", WorkName.of("SMOODEV-12"))
        assertEquals("SMOODEV-12: ", WorkName.split("SMOODEV-12: Fix the login").key)
    }
}
