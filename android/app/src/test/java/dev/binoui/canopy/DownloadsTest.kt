package dev.binoui.canopy

import android.os.Build
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.Decision
import uniffi.canopy_android.PageId

class DownloadsTest {
    private val fakeDecide: (String, Boolean) -> Decision = { url, _ ->
        when {
            url.startsWith("https://") || url.startsWith("http://") -> Decision.PROCEED
            else -> Decision.REFUSE
        }
    }

    @Test
    fun sanitizeDownloadNameStripsTraversalSeparatorsDotsAndControlChars() {
        assertEquals("passwd", sanitizeDownloadName("../../etc/passwd"))
        assertEquals("secret.txt", sanitizeDownloadName("..\\..\\secret.txt"))
        assertEquals("hidden.pdf", sanitizeDownloadName("  ..hidden\r\n.pdf "))
        assertEquals("download", sanitizeDownloadName("..."))
        assertEquals("download", sanitizeDownloadName(""))
        assertEquals("download", sanitizeDownloadName("foo/bar/"))

        val longName = "a".repeat(200) + ".pdf"
        val sanitized = sanitizeDownloadName(longName)
        assertEquals(120, sanitized.length)
        assertTrue(sanitized.endsWith(".pdf"))
    }

    @Test
    fun planDownloadRejectsUnsupportedSchemesAndHeaderBreaks() {
        val page = PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV")
        for (badUrl in listOf(
            "blob:https://example.org/1234",
            "data:image/png;base64,AAAA",
            "javascript:alert(1)",
            "",
            "https://example.org/file.pdf\r\nX-Injected: 1",
        )) {
            val plan = planDownload(
                order = DownloadOrder(page, badUrl, "Canopy", null, null, -1L),
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                decide = fakeDecide,
                guessFileName = { _, _, _ -> "file.bin" },
            )
            assertTrue("Expected refuse for $badUrl", plan is DownloadPlan.Refuse)
        }

        val badUa = planDownload(
            order = DownloadOrder(page, "https://example.org/a.pdf", "Bad\nUA", null, null, -1L),
            sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
            decide = fakeDecide,
            guessFileName = { _, _, _ -> "a.pdf" },
        )
        assertTrue(badUa is DownloadPlan.Refuse)
    }

    @Test
    fun planDownloadSelectsPublicDownloadsByApiLevelAndSanitizesFilename() {
        val page = PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV")
        val order = DownloadOrder(
            page = page,
            url = "https://example.org/files/report",
            userAgent = "Canopy/1.0",
            contentDisposition = "attachment; filename=\"../../report.pdf\"",
            mimeType = "application/pdf",
            contentLength = 1024L,
        )

        val api28 = planDownload(
            order = order,
            sdkInt = Build.VERSION_CODES.P,
            decide = fakeDecide,
            guessFileName = { _, _, _ -> "../../report.pdf" },
        ) as DownloadPlan.Enqueue
        assertFalse(api28.publicDownloads)
        assertEquals("report.pdf", api28.fileName)
        assertEquals("application/pdf", api28.mimeType)

        val api29 = planDownload(
            order = order,
            sdkInt = Build.VERSION_CODES.Q,
            decide = fakeDecide,
            guessFileName = { _, _, _ -> "../../report.pdf" },
        ) as DownloadPlan.Enqueue
        assertFalse(api29.publicDownloads)
        assertEquals("report.pdf", api29.fileName)

        val api30 = planDownload(
            order = order,
            sdkInt = Build.VERSION_CODES.R,
            decide = fakeDecide,
            guessFileName = { _, _, _ -> "../../report.pdf" },
        ) as DownloadPlan.Enqueue
        assertTrue(api30.publicDownloads)
        assertEquals("report.pdf", api30.fileName)

        val api36 = planDownload(
            order = order,
            sdkInt = 36,
            decide = fakeDecide,
            guessFileName = { _, _, _ -> "../../report.pdf" },
        ) as DownloadPlan.Enqueue
        assertTrue(api36.publicDownloads)
    }

    @Test
    fun activeDownloadTrackerTracksOrdersAndRemovesInFlightDownloads() {
        val page = PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV")
        val tracker = ActiveDownloadTracker()
        assertTrue(tracker.active.value.isEmpty())

        val older = ActiveDownload(1L, page, "first.pdf", "https://example.org/first.pdf", 1000L)
        val newer = ActiveDownload(2L, page, "second.pdf", "https://example.org/second.pdf", 2000L)
        tracker.track(older)
        tracker.track(newer)

        assertEquals(listOf(newer, older), tracker.active.value)
        assertEquals(newer, tracker.take(2L))
        assertNull(tracker.take(2L))
        assertEquals(listOf(older), tracker.active.value)
        assertEquals(older, tracker.take(1L))
        assertTrue(tracker.active.value.isEmpty())
    }

    @Test
    fun formatDownloadSizeAndMimeInferenceCoverCommonCases() {
        assertEquals("0 B", formatDownloadSize(0uL))
        assertEquals("512 B", formatDownloadSize(512uL))
        assertEquals("1.5 KB", formatDownloadSize(1536uL))
        assertEquals("2.0 MB", formatDownloadSize(2uL * 1024uL * 1024uL))
        assertEquals("1.5 GB", formatDownloadSize(1_610_612_736uL))

        assertEquals("application/pdf", inferDownloadMimeType("report.PDF") { null })
        assertEquals("text/plain", inferDownloadMimeType("notes.txt") { null })
        assertEquals("application/x-custom", inferDownloadMimeType("archive.custom") { "application/x-custom" })
        assertEquals("*/*", inferDownloadMimeType("README") { null })
        assertEquals("*/*", inferDownloadMimeType("file.unknown") { null })
    }

    @Test
    fun downloadPathAvailabilityHandlesContentUrisAndFilesystemPaths() {
        var fileChecked = false
        var contentChecked = false

        assertTrue(
            isDownloadPathAvailable(
                path = "content://downloads/all_downloads/42",
                canReadContentUri = {
                    contentChecked = true
                    it == "content://downloads/all_downloads/42"
                },
                isRegularFile = {
                    fileChecked = true
                    false
                },
            ),
        )
        assertTrue(contentChecked)
        assertFalse(fileChecked)

        assertFalse(
            isDownloadPathAvailable(
                path = "content://downloads/all_downloads/99",
                canReadContentUri = { false },
                isRegularFile = { true },
            ),
        )

        contentChecked = false
        assertTrue(
            isDownloadPathAvailable(
                path = "/storage/emulated/0/Download/report.pdf",
                canReadContentUri = {
                    contentChecked = true
                    false
                },
                isRegularFile = { it == "/storage/emulated/0/Download/report.pdf" },
            ),
        )
        assertFalse(contentChecked)

        assertFalse(
            isDownloadPathAvailable(
                path = "   ",
                canReadContentUri = { true },
                isRegularFile = { true },
            ),
        )

        assertEquals(
            "content://downloads/all_downloads/7",
            resolveSavedPath(null, "content://downloads/all_downloads/7", "report.pdf"),
        )
        assertEquals(
            "content://downloads/all_downloads/8",
            resolveSavedPath("content://downloads/all_downloads/8", "content://downloads/all_downloads/7", "report.pdf"),
        )
        assertEquals(
            "report.pdf",
            resolveSavedPath(null, null, "report.pdf"),
        )
    }

    @Test
    fun activeDownloadTrackerCancelWaitsForSystemRemovalAndReconcilesRaces() {
        val page = PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV")
        val tracker = ActiveDownloadTracker()
        val first = ActiveDownload(10L, page, "a.pdf", "https://example.org/a.pdf", 1000L)
        tracker.track(first)

        var seenTrackedDuringRemove = false
        val failed = tracker.cancel(10L) {
            seenTrackedDuringRemove = tracker.find(10L) == first
            0
        }
        assertTrue(seenTrackedDuringRemove)
        assertEquals(CancelResult.FAILED, failed)
        assertEquals(listOf(first), tracker.active.value)

        val cancelled = tracker.cancel(10L) {
            assertEquals(first, tracker.find(10L))
            1
        }
        assertEquals(CancelResult.CANCELLED, cancelled)
        assertTrue(tracker.active.value.isEmpty())

        val second = ActiveDownload(20L, page, "b.pdf", "https://example.org/b.pdf", 2000L)
        tracker.track(second)
        val racedZero = tracker.cancel(20L) {
            assertEquals(second, tracker.take(20L))
            0
        }
        assertEquals(CancelResult.ALREADY_FINISHED, racedZero)
        assertTrue(tracker.active.value.isEmpty())

        val third = ActiveDownload(30L, page, "c.pdf", "https://example.org/c.pdf", 3000L)
        tracker.track(third)
        val racedOne = tracker.cancel(30L) {
            assertEquals(third, tracker.take(30L))
            1
        }
        assertEquals(CancelResult.ALREADY_FINISHED, racedOne)
        assertTrue(tracker.active.value.isEmpty())
    }

    @Test
    fun activeDownloadTrackerConcurrentTrackAndTakeNeverPublishesStaleRow() {
        val page = PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV")
        val tracker = ActiveDownloadTracker()
        val pool = Executors.newFixedThreadPool(4)
        val total = 200
        val latch = CountDownLatch(total * 2)
        try {
            for (i in 1..total) {
                val id = i.toLong()
                pool.execute {
                    try {
                        tracker.track(ActiveDownload(id, page, "f$id.bin", "https://example.org/$id", id))
                    } finally {
                        latch.countDown()
                    }
                }
                pool.execute {
                    try {
                        while (tracker.take(id) == null) {
                            Thread.yield()
                        }
                    } finally {
                        latch.countDown()
                    }
                }
            }
            assertTrue(latch.await(10, TimeUnit.SECONDS))
            assertTrue(tracker.active.value.isEmpty())
        } finally {
            pool.shutdownNow()
        }
    }
}
