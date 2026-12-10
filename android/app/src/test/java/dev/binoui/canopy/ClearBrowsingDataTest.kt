package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ClearBrowsingDataTest {
    private class FakeBrowsingDataStore(
        private val deferCookies: Boolean = false,
        private val cookiesError: Throwable? = null,
        private val siteStorageError: Throwable? = null,
        private val cacheError: Throwable? = null,
    ) : BrowsingDataStore {
        val calls = mutableListOf<String>()
        var pendingCookieCallback: (() -> Unit)? = null

        override fun clearCookies(onComplete: () -> Unit) {
            calls.add("cookies")
            cookiesError?.let { throw it }
            if (deferCookies) {
                pendingCookieCallback = onComplete
            } else {
                onComplete()
            }
        }

        override fun clearSiteStorage() {
            calls.add("siteStorage")
            siteStorageError?.let { throw it }
        }

        override fun clearCache() {
            calls.add("cache")
            cacheError?.let { throw it }
        }
    }

    @Test
    fun emptySelectionDoesNotDispatchOrNotify() {
        val store = FakeBrowsingDataStore()
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var outcome: ClearBrowsingDataOutcome? = null

        val selection = ClearBrowsingDataSelection(cookies = false, siteStorage = false, cache = false)
        assertTrue(selection.isEmpty)
        assertEquals("", selection.summary())
        assertFalse(dispatcher.clear(selection) { outcome = it })
        assertTrue(store.calls.isEmpty())
        assertNull(outcome)
    }

    @Test
    fun cookiesOnlyDispatchesCookiesAndWaitsForCallback() {
        val store = FakeBrowsingDataStore(deferCookies = true)
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var outcome: ClearBrowsingDataOutcome? = null

        val selection = ClearBrowsingDataSelection(cookies = true, siteStorage = false, cache = false)
        assertTrue(dispatcher.clear(selection) { outcome = it })
        assertEquals(listOf("cookies"), store.calls)
        assertNull(outcome)

        store.pendingCookieCallback?.invoke()
        assertEquals(
            ClearBrowsingDataOutcome(cleared = listOf(BrowsingDataCategory.Cookies), failed = emptyList()),
            outcome,
        )
        assertEquals("Cleared cookies.", clearedBrowsingDataNotice(outcome!!))
    }

    @Test
    fun siteStorageOnlyDispatchesSiteStorage() {
        val store = FakeBrowsingDataStore()
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var outcome: ClearBrowsingDataOutcome? = null

        val selection = ClearBrowsingDataSelection(cookies = false, siteStorage = true, cache = false)
        assertTrue(dispatcher.clear(selection) { outcome = it })
        assertEquals(listOf("siteStorage"), store.calls)
        assertEquals("Cleared site storage.", clearedBrowsingDataNotice(outcome!!))
    }

    @Test
    fun cacheOnlyDispatchesCache() {
        val store = FakeBrowsingDataStore()
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var outcome: ClearBrowsingDataOutcome? = null

        val selection = ClearBrowsingDataSelection(cookies = false, siteStorage = false, cache = true)
        assertTrue(dispatcher.clear(selection) { outcome = it })
        assertEquals(listOf("cache"), store.calls)
        assertEquals("Cleared cache.", clearedBrowsingDataNotice(outcome!!))
    }

    @Test
    fun allCategoriesDispatchAndFormatOxfordCommaSummary() {
        val store = FakeBrowsingDataStore()
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var outcome: ClearBrowsingDataOutcome? = null

        val selection = ClearBrowsingDataSelection(cookies = true, siteStorage = true, cache = true)
        assertFalse(selection.isEmpty)
        assertTrue(dispatcher.clear(selection) { outcome = it })
        assertEquals(listOf("siteStorage", "cache", "cookies"), store.calls)
        assertFalse(outcome!!.hasFailures)
        assertEquals("Cleared cookies, site storage, and cache.", clearedBrowsingDataNotice(outcome))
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

    @Test
    fun siteStorageFailureDoesNotAbortCacheOrCookies() {
        val store = FakeBrowsingDataStore(siteStorageError = IllegalStateException("WebView updating"))
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var outcome: ClearBrowsingDataOutcome? = null

        val selection = ClearBrowsingDataSelection(cookies = true, siteStorage = true, cache = true)
        assertTrue(dispatcher.clear(selection) { outcome = it })
        assertEquals(listOf("siteStorage", "cache", "cookies"), store.calls)
        assertEquals(
            ClearBrowsingDataOutcome(
                cleared = listOf(BrowsingDataCategory.Cookies, BrowsingDataCategory.Cache),
                failed = listOf(BrowsingDataCategory.SiteStorage),
            ),
            outcome,
        )
        assertTrue(outcome!!.hasFailures)
        assertEquals(
            "Cleared cookies and cache. Could not clear site storage.",
            clearedBrowsingDataNotice(outcome),
        )
    }

    @Test
    fun synchronousCookiesFailureReportsPartialResultImmediately() {
        val store = FakeBrowsingDataStore(cookiesError = UnsatisfiedLinkError("WebView provider unavailable"))
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var outcome: ClearBrowsingDataOutcome? = null

        val selection = ClearBrowsingDataSelection(cookies = true, siteStorage = true, cache = true)
        assertTrue(dispatcher.clear(selection) { outcome = it })
        assertEquals(listOf("siteStorage", "cache", "cookies"), store.calls)
        assertEquals(
            ClearBrowsingDataOutcome(
                cleared = listOf(BrowsingDataCategory.SiteStorage, BrowsingDataCategory.Cache),
                failed = listOf(BrowsingDataCategory.Cookies),
            ),
            outcome,
        )
        assertEquals(
            "Cleared site storage and cache. Could not clear cookies.",
            clearedBrowsingDataNotice(outcome!!),
        )
    }

    @Test
    fun allCategoriesFailingReportsOnlyFailures() {
        val store = FakeBrowsingDataStore(
            cookiesError = RuntimeException("cookies failed"),
            siteStorageError = RuntimeException("storage failed"),
            cacheError = RuntimeException("cache failed"),
        )
        val dispatcher = ClearBrowsingDataDispatcher(store)
        var outcome: ClearBrowsingDataOutcome? = null

        val selection = ClearBrowsingDataSelection(cookies = true, siteStorage = true, cache = true)
        assertTrue(dispatcher.clear(selection) { outcome = it })
        assertEquals(
            ClearBrowsingDataOutcome(
                cleared = emptyList(),
                failed = listOf(
                    BrowsingDataCategory.Cookies,
                    BrowsingDataCategory.SiteStorage,
                    BrowsingDataCategory.Cache,
                ),
            ),
            outcome,
        )
        assertEquals("Could not clear cookies, site storage, and cache.", clearedBrowsingDataNotice(outcome!!))
    }
}
