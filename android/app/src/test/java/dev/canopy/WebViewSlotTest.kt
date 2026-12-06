package dev.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.DocumentKey
import uniffi.canopy_android.EngineHistory
import uniffi.canopy_android.Observation
import uniffi.canopy_android.Operation
import uniffi.canopy_android.PageId
import uniffi.canopy_android.ViewKey

class WebViewSlotTest {
    private val key = ViewKey(1uL)
    private val url = "https://example.org/"
    private val child = "https://example.org/child"

    @Test
    fun loadUrlRunsBeforeTheAcknowledgementAndTheDriverReceivesItBeforeCallbacks() {
        val events = mutableListOf<Any>()
        val engine = FakeEngine()
        val slot = WebViewSlot(key, engine, { events.add(it) })
        engine.onLoad = {
            events.add(it)
            slot.observe(7uL, Observation.Started(it))
        }

        slot.issue(2uL, Operation.LoadUrl(url))

        assertEquals(
            listOf(url, BrowserInput.Issued(key, 2uL, true), BrowserInput.Observe(key, 7uL, Observation.Started(url))),
            events,
        )
    }

    @Test
    fun traversalIsRefusedWhenHistoryMoved() {
        val expected = EngineHistory(listOf(url, child), 1)
        val engine = FakeEngine(current = EngineHistory(listOf(url, child, "${child}ren"), 2))
        val inputs = mutableListOf<BrowserInput>()
        val slot = WebViewSlot(key, engine, { inputs.add(it) })

        slot.issue(2uL, Operation.Traverse(expected, 0))

        assertEquals(listOf(BrowserInput.Issued(key, 2uL, false)), inputs)
        assertTrue(engine.traversals.isEmpty())
    }

    @Test
    fun aRetiredViewDropsLateCallbacks() {
        val inputs = mutableListOf<BrowserInput>()
        val slot = WebViewSlot(key, FakeEngine(), { inputs.add(it) })

        slot.retire()
        slot.observe(7uL, Observation.Title(url, "Late title"))

        assertTrue(inputs.isEmpty())
    }

    @Test
    fun aLinkReplyKeepsTheOriginalGenerationOrDropsTheOffer() {
        val inputs = mutableListOf<BrowserInput>()
        val slot = WebViewSlot(key, FakeEngine(), { inputs.add(it) })
        val from = DocumentKey(key, PageId("page"), 1uL)

        slot.offerLink(from, from.copy(generation = 2uL), child, "Child")
        slot.offerLink(from, null, child, "Child")
        assertTrue(inputs.isEmpty())

        slot.offerLink(from, from, child, "Child")
        assertEquals(listOf(BrowserInput.OfferLink(from, child, "Child")), inputs)
    }

    @Test
    fun backCarriesTheViewsCurrentHistoryIncludingTheEmptyList() {
        val inputs = mutableListOf<BrowserInput>()
        val blank = EngineHistory(emptyList(), -1)
        val current = EngineHistory(listOf(url, child), 1)

        WebViewSlot(key, FakeEngine(blank), { inputs.add(it) }).back()
        WebViewSlot(key, FakeEngine(current), { inputs.add(it) }).back()

        assertEquals(listOf(BrowserInput.Back(key, blank), BrowserInput.Back(key, current)), inputs)
    }

    private class FakeEngine(private val current: EngineHistory = EngineHistory(emptyList(), -1)) : PageEngine {
        var onLoad: (String) -> Unit = {}
        val traversals = mutableListOf<Int>()

        override fun history() = current
        override fun loadUrl(url: String) = onLoad(url)
        override fun canGoBackOrForward(step: Int) = true
        override fun goBackOrForward(step: Int) {
            traversals.add(step)
        }
    }
}
