package dev.binoui.canopy

import android.os.Build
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
        assertTrue(api29.publicDownloads)
        assertEquals("report.pdf", api29.fileName)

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
}
