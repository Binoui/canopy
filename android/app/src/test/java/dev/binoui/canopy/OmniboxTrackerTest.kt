package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.Omnibox
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.OmniboxQuery

class OmniboxTrackerTest {
    private fun omnibox(query: OmniboxQuery, pick: OmniboxPick? = null) = Omnibox(
        query = query,
        sections = emptyList(),
        defaultPick = pick,
        bookmarkCount = 0u,
        inputHint = null,
    )

    @Test
    fun supersededGenerationsDropLateResponsesAndErrors() {
        val tracker = OmniboxTracker()
        val queryA = OmniboxQuery("a", AddressScope.ThisTree)
        val queryB = OmniboxQuery("ab", AddressScope.ThisTree)
        val queryA2 = OmniboxQuery("a", AddressScope.ThisTree)

        val gen1 = tracker.nextGeneration()
        val gen2 = tracker.nextGeneration()
        val gen3 = tracker.nextGeneration()

        assertFalse(tracker.isCurrent(gen1))
        assertFalse(tracker.isCurrent(gen2))
        assertTrue(tracker.isCurrent(gen3))
        assertFalse(tracker.shouldSurfaceError(gen1))
        assertFalse(tracker.shouldSurfaceError(gen2))
        assertTrue(tracker.shouldSurfaceError(gen3))

        assertFalse(tracker.publish(gen1, queryA, omnibox(queryA)))
        assertFalse(tracker.publish(gen2, queryB, omnibox(queryB)))
        assertNull(tracker.state.value)

        val currentResult = omnibox(queryA2, OmniboxPick.Navigate("https://a.example/", AddressScope.ThisTree))
        assertTrue(tracker.publish(gen3, queryA2, currentResult))
        assertEquals(PublishedOmnibox(gen3, queryA2, currentResult), tracker.state.value)
    }

    @Test
    fun clearInvalidatesInFlightReadsAndPublishedSnapshot() {
        val tracker = OmniboxTracker()
        val query = OmniboxQuery("rust", AddressScope.NewTree)
        val gen = tracker.nextGeneration()

        tracker.clear()

        assertFalse(tracker.isCurrent(gen))
        assertFalse(tracker.shouldSurfaceError(gen))
        assertFalse(tracker.publish(gen, query, omnibox(query)))
        assertNull(tracker.state.value)
        assertNull(tracker.resolveSubmit(query))
    }

    @Test
    fun resolveSubmitUsesDefaultPickOnlyWhenPublishedSnapshotMatchesCurrentQuery() {
        val tracker = OmniboxTracker()
        val query = OmniboxQuery("example.org", AddressScope.NewTree)
        val pick = OmniboxPick.Navigate("https://example.org/", AddressScope.NewTree)
        val otherQuery = OmniboxQuery("example.org", AddressScope.ThisTree)

        assertNull(tracker.resolveSubmit(query))

        val gen1 = tracker.nextGeneration()
        assertTrue(tracker.publish(gen1, query, omnibox(query, pick)))
        assertEquals(pick, tracker.resolveSubmit(query))
        assertNull(tracker.resolveSubmit(otherQuery))

        tracker.nextGeneration()
        assertNull(tracker.resolveSubmit(query))
    }

    @Test
    fun omniboxQueryTextStartsEmptyForUneditedPrefilledUrlAndUsesTypedTextOnceEdited() {
        assertEquals("", omniboxQueryText("https://example.org/", edited = false, currentText = "https://example.org/"))
        assertEquals("rust", omniboxQueryText("https://example.org/", edited = true, currentText = "rust"))
        assertEquals("", omniboxQueryText("https://example.org/", edited = true, currentText = ""))
        assertEquals("canopy", omniboxQueryText("", edited = false, currentText = "canopy"))
    }
}
