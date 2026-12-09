package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RequestBlockingTest {
    private data class RecordedCall(
        val topUrl: String,
        val url: String,
        val method: String,
        val secFetchDest: String?,
        val accept: String?,
    )

    @Test
    fun blocksMatchingSubresourcesAndAllowsOthers() {
        val calls = mutableListOf<RecordedCall>()
        val blocking = RequestBlocking { topUrl, url, method, secFetchDest, accept ->
            calls.add(RecordedCall(topUrl, url, method, secFetchDest, accept))
            url.contains("ads.test")
        }
        blocking.pageCommitted("https://news.test/article")

        val blocked = blocking.interceptWith(
            isForMainFrame = false,
            url = "https://ads.test/banner.js",
            method = "GET",
            headers = mapOf("sec-fetch-dest" to "script", "ACCEPT" to "*/*"),
            blockedResponse = { "BLOCKED" },
        )
        assertEquals("BLOCKED", blocked)
        assertEquals(
            RecordedCall(
                topUrl = "https://news.test/article",
                url = "https://ads.test/banner.js",
                method = "GET",
                secFetchDest = "script",
                accept = "*/*",
            ),
            calls.single(),
        )

        val allowed = blocking.interceptWith(
            isForMainFrame = false,
            url = "https://news.test/app.js",
            method = "GET",
            headers = mapOf("Sec-Fetch-Dest" to "script"),
            blockedResponse = { "BLOCKED" },
        )
        assertNull(allowed)
    }

    @Test
    fun mainFrameNavigationIsNeverBlockedAndUpdatesProvisionalOrigin() {
        var calls = 0
        val blocking = RequestBlocking { _, _, _, _, _ ->
            calls++
            true
        }

        val mainResponse = blocking.interceptWith(
            isForMainFrame = true,
            url = "https://ads.test/landing",
            method = "GET",
            headers = emptyMap(),
            blockedResponse = { "BLOCKED" },
        )
        assertNull(mainResponse)
        assertEquals(0, calls)
        assertEquals("https://ads.test/landing", blocking.effectiveTopUrl())

        val subresource = blocking.interceptWith(
            isForMainFrame = false,
            url = "https://ads.test/tracker.js",
            method = "GET",
            headers = emptyMap(),
            blockedResponse = { "BLOCKED" },
        )
        assertEquals("BLOCKED", subresource)
        assertEquals(1, calls)
    }

    @Test
    fun provisionalOriginTakesPrecedenceAndFailedProvisionalFallsBackToCommitted() {
        val seenTopUrls = mutableListOf<String>()
        val blocking = RequestBlocking { topUrl, _, _, _, _ ->
            seenTopUrls.add(topUrl)
            topUrl.startsWith("https://blocked-site.test")
        }

        blocking.navigationStarted(1L, "https://blocked-site.test/home", sameDocument = false)
        blocking.navigationCompleted(
            navigationId = 1L,
            url = "https://blocked-site.test/home",
            committed = true,
            errorPage = false,
            sameDocument = false,
        )
        assertEquals("https://blocked-site.test/home", blocking.effectiveTopUrl())

        blocking.navigationStarted(2L, "https://excepted.test/story", sameDocument = false)
        blocking.navigationRedirected(2L, "https://excepted.test/story-final")
        assertEquals("https://excepted.test/story-final", blocking.effectiveTopUrl())
        assertNull(
            blocking.interceptWith(
                isForMainFrame = false,
                url = "https://tracker.test/pixel.png",
                method = "GET",
                headers = null,
                blockedResponse = { "BLOCKED" },
            ),
        )
        assertEquals("https://excepted.test/story-final", seenTopUrls.last())

        blocking.navigationCompleted(
            navigationId = 2L,
            url = "https://excepted.test/story-final",
            committed = false,
            errorPage = false,
            sameDocument = false,
        )
        assertEquals("https://blocked-site.test/home", blocking.effectiveTopUrl())
        assertEquals(
            "BLOCKED",
            blocking.interceptWith(
                isForMainFrame = false,
                url = "https://tracker.test/pixel.png",
                method = "GET",
                headers = null,
                blockedResponse = { "BLOCKED" },
            ),
        )
        assertEquals("https://blocked-site.test/home", seenTopUrls.last())
    }

    @Test
    fun classicFailedProvisionalFallsBackToCommitted() {
        val blocking = RequestBlocking { topUrl, _, _, _, _ ->
            topUrl == "https://committed.test/"
        }
        blocking.pageCommitted("https://committed.test/")
        blocking.seed("https://other.test/")
        blocking.pageStarted("https://other.test/")
        assertEquals("https://other.test/", blocking.effectiveTopUrl())

        blocking.pageEnded()
        assertEquals("https://committed.test/", blocking.effectiveTopUrl())
        assertEquals(
            "BLOCKED",
            blocking.interceptWith(
                isForMainFrame = false,
                url = "https://ads.test/x.js",
                method = "GET",
                headers = null,
                blockedResponse = { "BLOCKED" },
            ),
        )
    }

    @Test
    fun overlappingProvisionalNavigationsFailOpenUntilResolved() {
        val blocking = RequestBlocking { _, _, _, _, _ -> true }
        blocking.navigationStarted(1L, "https://a.test/", sameDocument = false)
        blocking.navigationStarted(2L, "https://b.test/", sameDocument = false)

        assertNull(blocking.effectiveTopUrl())
        assertNull(
            blocking.interceptWith(
                isForMainFrame = false,
                url = "https://ads.test/a.js",
                method = "GET",
                headers = null,
                blockedResponse = { "BLOCKED" },
            ),
        )

        blocking.navigationCompleted(1L, "https://a.test/", committed = false, errorPage = false, sameDocument = false)
        assertEquals("https://b.test/", blocking.effectiveTopUrl())
    }

    @Test
    fun headerIgnoreCaseMatchesRegardlessOfCase() {
        val headers = mapOf("SeC-FeTcH-DeSt" to "image", "accept" to "image/webp,*/*")
        assertEquals("image", headerIgnoreCase(headers, "Sec-Fetch-Dest"))
        assertEquals("image/webp,*/*", headerIgnoreCase(headers, "Accept"))
        assertNull(headerIgnoreCase(headers, "X-Missing"))
        assertNull(headerIgnoreCase(null, "Accept"))
    }
}
