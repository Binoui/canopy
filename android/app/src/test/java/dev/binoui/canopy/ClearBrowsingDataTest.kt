package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ClearBrowsingDataTest {
    private class FakeBrowsingDataStore(
        private val deferCookies: Boolean = false,
    ) : BrowsingDataStore {
        val calls = mutableListOf<String>()
        var pendingCookieCallback: (() -> Unit)? = null

        override fun clearCookies(onComplete: () -> Unit) {
            calls.add("cookies")
            if (deferCookies) {
                pendingCookieCallback = onComplete
            } else {
                onComplete()
            }
        }

        override fun clearSiteStorage() {
            calls.add("siteStorage")
        }

        override fun clearCache() {
            calls.add("cache")
        }
    }

    @Test
    fun emptySelectionDoesNotDispatchOrNotify() {
        val store = FakeBrowsingDataStore()
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var notice: String? = null

        val selection = ClearBrowsingDataSelection(cookies = false, siteStorage = false, cache = false)
        assertTrue(selection.isEmpty)
        assertEquals("", selection.summary())
        assertFalse(dispatcher.clear(selection) { notice = it })
        assertTrue(store.calls.isEmpty())
        assertNull(notice)
    }

    @Test
    fun cookiesOnlyDispatchesCookiesAndWaitsForCallback() {
        val store = FakeBrowsingDataStore(deferCookies = true)
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var notice: String? = null

        val selection = ClearBrowsingDataSelection(cookies = true, siteStorage = false, cache = false)
        assertTrue(dispatcher.clear(selection) { notice = it })
        assertEquals(listOf("cookies"), store.calls)
        assertNull(notice)

        store.pendingCookieCallback?.invoke()
        assertEquals("Cleared cookies.", notice)
    }

    @Test
    fun siteStorageOnlyDispatchesSiteStorage() {
        val store = FakeBrowsingDataStore()
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var notice: String? = null

        val selection = ClearBrowsingDataSelection(cookies = false, siteStorage = true, cache = false)
        assertTrue(dispatcher.clear(selection) { notice = it })
        assertEquals(listOf("siteStorage"), store.calls)
        assertEquals("Cleared site storage.", notice)
    }

    @Test
    fun cacheOnlyDispatchesCache() {
        val store = FakeBrowsingDataStore()
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var notice: String? = null

        val selection = ClearBrowsingDataSelection(cookies = false, siteStorage = false, cache = true)
        assertTrue(dispatcher.clear(selection) { notice = it })
        assertEquals(listOf("cache"), store.calls)
        assertEquals("Cleared cache.", notice)
    }

    @Test
    fun allCategoriesDispatchAndFormatOxfordCommaSummary() {
        val store = FakeBrowsingDataStore()
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var notice: String? = null

        val selection = ClearBrowsingDataSelection(cookies = true, siteStorage = true, cache = true)
        assertFalse(selection.isEmpty)
        assertTrue(dispatcher.clear(selection) { notice = it })
        assertEquals(listOf("siteStorage", "cache", "cookies"), store.calls)
        assertEquals("Cleared cookies, site storage, and cache.", notice)
    }

    @Test
    fun twoCategoryCombinationsFormatSummaryWithAnd() {
        assertEquals(
            "Cleared cookies and site storage.",
            clearedBrowsingDataNotice(ClearBrowsingDataSelection(cookies = true, siteStorage = true, cache = false)),
        )
        assertEquals(
            "Cleared cookies and cache.",
            clearedBrowsingDataNotice(ClearBrowsingDataSelection(cookies = true, siteStorage = false, cache = true)),
        )
        assertEquals(
            "Cleared site storage and cache.",
            clearedBrowsingDataNotice(ClearBrowsingDataSelection(cookies = false, siteStorage = true, cache = true)),
        )
    }
}
