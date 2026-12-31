package dev.binoui.canopy

import android.app.UiModeManager
import androidx.compose.ui.graphics.Color
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.CaptureId
import uniffi.canopy_android.CaptureKind
import uniffi.canopy_android.CertificateProblem
import uniffi.canopy_android.DocumentKey
import uniffi.canopy_android.Failure
import uniffi.canopy_android.FailureReason
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.PageId
import uniffi.canopy_android.SavedCaptureSummary
import uniffi.canopy_android.Showing
import uniffi.canopy_android.SiteIdentity
import uniffi.canopy_android.Status
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.ThemeMode
import uniffi.canopy_android.ViewKey

class PageControlsTest {
    @Test
    fun theAddressNeverUsesUnparsedTextAsAHost() {
        val url = "https://other.example@api.example.com:8443/[page]#bank.example"
        assertEquals("api.example.com:8443", shownHost(url, SiteIdentity("api.example.com:8443", true)))
        assertEquals("Unknown site", shownHost("https://[bad]/bank.example", null))
        assertEquals("about:blank", shownHost("about:blank", null))
    }

    @Test
    fun themeModeResolvesDarkAndNightModeConstants() {
        assertTrue(Appearance.dark(ThemeMode.DARK, systemNight = false))
        assertTrue(Appearance.dark(ThemeMode.DARK, systemNight = true))
        assertFalse(Appearance.dark(ThemeMode.LIGHT, systemNight = true))
        assertFalse(Appearance.dark(ThemeMode.LIGHT, systemNight = false))
        assertTrue(Appearance.dark(ThemeMode.SYSTEM, systemNight = true))
        assertFalse(Appearance.dark(ThemeMode.SYSTEM, systemNight = false))

        assertEquals(UiModeManager.MODE_NIGHT_AUTO, Appearance.nightMode(ThemeMode.SYSTEM))
        assertEquals(UiModeManager.MODE_NIGHT_NO, Appearance.nightMode(ThemeMode.LIGHT))
        assertEquals(UiModeManager.MODE_NIGHT_YES, Appearance.nightMode(ThemeMode.DARK))
    }

    @Test
    fun siteIconGetsABackingInTheThemeItWouldVanishIn() {
        for (mode in ThemeMode.entries) for (systemDark in listOf(false, true)) {
            val dark = Appearance.dark(mode, systemNight = systemDark)
            val about = "mode=$mode systemDark=$systemDark"
            assertEquals(about, dark, Appearance.siteIconNeedsBacking(dark, IconInk.DARK))
            assertEquals(about, !dark, Appearance.siteIconNeedsBacking(dark, IconInk.WHITE))
            assertFalse(about, Appearance.siteIconNeedsBacking(dark, IconInk.OTHER))
        }
    }

    @Test
    fun iconInkTellsDarkAndWhiteDrawingsFromTheRest() {
        val clear = List(8) { Color.Transparent }
        assertEquals(IconInk.DARK, iconInk(clear + List(5) { Color.Black } + List(3) { Color.White }))
        assertEquals(IconInk.WHITE, iconInk(clear + List(8) { Color.White }))
        assertEquals("a logo on a white square", IconInk.OTHER, iconInk(List(8) { Color.White } + Color.Red))
        assertEquals("yellow shows on white", IconInk.OTHER, iconInk(List(8) { Color.Yellow }))
        assertEquals("nothing drawn", IconInk.OTHER, iconInk(clear))
    }

    @Test
    fun desktopUserAgentStripsAndroidWebViewAndMobileTokens() {
        val mobileUa =
            "Mozilla/5.0 (Linux; Android 14; Pixel 8 Build/AP2A.240805.005; wv) " +
                "AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/128.0.6613.127 Mobile Safari/537.36"

        val desktop = Appearance.desktopUserAgent(mobileUa)

        assertTrue(desktop.contains("(X11; Linux x86_64)"))
        assertFalse(desktop.contains("Android"))
        assertFalse(desktop.contains("; wv"))
        assertFalse(desktop.contains(" Mobile"))
        assertTrue(desktop.contains("Chrome/128.0.6613.127"))
        assertTrue(desktop.contains("Safari/537.36"))

        val fallback = Appearance.desktopUserAgent("   ")
        assertTrue(fallback.contains("(X11; Linux x86_64)"))
    }

    @Test
    fun describeFailureCoversNetworkAndAllCertificateProblems() {
        val url = "https://example.org/"
        assertEquals("You’re offline", describeFailure(Failure(url, FailureReason.Offline)).title)
        assertEquals("Site not found", describeFailure(Failure(url, FailureReason.HostNotFound)).title)
        assertEquals("Can’t reach this site", describeFailure(Failure(url, FailureReason.CannotConnect)).title)
        assertEquals("Connection timed out", describeFailure(Failure(url, FailureReason.TimedOut)).title)
        assertEquals("Too many redirects", describeFailure(Failure(url, FailureReason.TooManyRedirects)).title)
        assertEquals("Blocked unsafe page", describeFailure(Failure(url, FailureReason.Unsafe)).title)
        assertEquals(
            FailureDisplay("Could not load", "ERR_QUIC_PROTOCOL_ERROR"),
            describeFailure(Failure(url, FailureReason.Other("ERR_QUIC_PROTOCOL_ERROR"))),
        )
        assertEquals("Could not load", describeFailure(Failure(url, FailureReason.Unknown)).title)

        val certDetails = CertificateProblem.entries.map { problem ->
            val display = describeFailure(Failure(url, FailureReason.Certificate(problem)))
            assertEquals("Connection isn’t private", display.title)
            assertTrue(display.detail.isNotBlank())
            display.detail
        }
        assertEquals(CertificateProblem.entries.size, certDetails.toSet().size)
    }

    @Test
    fun findSessionCoalescesRapidEditsAndDiscardsStaleResults() {
        val session = FindSession()
        assertNull(session.state())
        assertEquals(FindCommand.Clear, session.open())
        assertEquals(FindState("", 0, 0, false), session.state())

        assertEquals(FindCommand.Search("c"), session.updateQuery("c"))
        assertEquals(FindState("c", 0, 0, true), session.state())

        assertEquals(FindCommand.None, session.updateQuery("ca"))
        assertEquals(FindCommand.None, session.updateQuery("can"))
        assertEquals(FindState("can", 0, 0, true), session.state())

        assertEquals(FindCommand.None, session.onResult(0, 9, isDoneCounting = false))
        assertEquals(FindState("can", 0, 0, true), session.state())

        assertEquals(FindCommand.Search("can"), session.onResult(0, 14, isDoneCounting = true))
        assertEquals(FindState("can", 0, 0, true), session.state())

        assertEquals(FindCommand.None, session.onResult(0, 3, isDoneCounting = true))
        assertEquals(FindState("can", 1, 3, false), session.state())
        assertTrue(session.canStep())

        assertEquals(FindCommand.None, session.onResult(1, 3, isDoneCounting = true))
        assertEquals(FindState("can", 2, 3, false), session.state())

        assertEquals(FindCommand.Search("zzz"), session.updateQuery("zzz"))
        assertEquals(FindCommand.None, session.onResult(0, 0, isDoneCounting = true))
        assertEquals(FindState("zzz", 0, 0, false), session.state())
        assertFalse(session.canStep())

        assertEquals(FindCommand.Clear, session.close())
        assertNull(session.state())
        assertFalse(session.canStep())
        assertEquals(FindCommand.None, session.onResult(0, 5, isDoneCounting = true))
        assertNull(session.state())
    }

    @Test
    fun siteBlockingControlRequiresBothCommittedDocumentAndGlobalBlocking() {
        val view = ViewKey(1uL)
        val doc = DocumentKey(view, PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV"), 2uL)
        val base = Showing(
            view = view,
            document = doc,
            page = null,
            opening = null,
            address = "https://example.org/",
            tree = null,
            status = Status.Ready,
            next = null,
            pinned = false,
            canCloseBranch = false,
            pages = 1u,
            bookmarked = false,
            forward = null,
            desktop = false,
            siteBlocking = true,
            hasSavedText = false,
        )
        assertEquals(doc to true, siteBlockingControl(base))
        assertEquals(doc to false, siteBlockingControl(base.copy(siteBlocking = false)))
        assertNull(siteBlockingControl(base.copy(siteBlocking = null)))
        assertNull(siteBlockingControl(base.copy(document = null)))
    }

    @Test
    fun savedTextPageRequiresBothPageAndHasSavedText() {
        val view = ViewKey(1uL)
        val pageId = PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV")
        val badge = PageBadge(TabKind.WEB, pageId, "Example", "https://example.org/", "example.org")
        val base = Showing(
            view = view,
            document = DocumentKey(view, pageId, 1uL),
            page = badge,
            opening = null,
            address = "https://example.org/",
            tree = null,
            status = Status.Ready,
            next = null,
            pinned = false,
            canCloseBranch = false,
            pages = 1u,
            bookmarked = false,
            forward = null,
            desktop = false,
            siteBlocking = true,
            hasSavedText = true,
        )
        assertEquals(pageId, savedTextPage(base))
        assertNull(savedTextPage(base.copy(hasSavedText = false)))
        assertNull(savedTextPage(base.copy(page = null)))

        assertEquals(
            "Today at 10:15",
            savedCaptureChipLabel(SavedCaptureSummary(CaptureId(1L), CaptureKind.PAGE, "Today at 10:15", 1L)),
        )
        assertEquals(
            "Selection · Today at 10:20",
            savedCaptureChipLabel(SavedCaptureSummary(CaptureId(2L), CaptureKind.SELECTION, "Today at 10:20", 2L)),
        )
    }

    @Test
    fun aPageOnItsWayIsWhereTheReaderStandsUntilItFails() {
        val from = PageBadge(TabKind.WEB, PageId("01ARZ3NDEKTSV4RRFFQ69G5FAV"), "Example", "https://example.org/", "example.org")
        val to = PageId("01ARZ3NDEKTSV4RRFFQ69G5FAW")
        val url = "https://example.org/next"
        val base = Showing(
            view = ViewKey(1uL),
            document = null,
            page = from,
            opening = null,
            address = null,
            tree = null,
            status = Status.Ready,
            next = null,
            pinned = false,
            canCloseBranch = false,
            pages = 1u,
            bookmarked = false,
            forward = null,
            desktop = false,
            siteBlocking = null,
            hasSavedText = false,
        )
        assertEquals(from.id, base.here)
        assertTrue(base.standsAt(from.id))

        val opening = base.copy(opening = to, status = Status.Loading(url))
        assertEquals(to, opening.here)
        assertTrue(opening.standsAt(to))
        assertFalse(opening.standsAt(from.id))

        val failed = opening.copy(status = Status.Failed(Failure(url, FailureReason.CannotConnect)))
        assertEquals(to, failed.here)
        assertFalse(failed.standsAt(to))
        assertFalse((null as Showing?).standsAt(to))
    }
}
