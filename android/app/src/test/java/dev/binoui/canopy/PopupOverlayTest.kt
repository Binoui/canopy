package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.canopy_android.PopupFirst
import uniffi.canopy_android.PopupOpener
import uniffi.canopy_android.PopupPlan

class PopupOverlayTest {
    private val fakePlan: (PopupOpener, PopupFirst) -> PopupPlan = { opener, first ->
        when (opener) {
            PopupOpener.Script -> PopupPlan.OVERLAY
            is PopupOpener.Link -> when (first) {
                PopupFirst.NotYet -> PopupPlan.WAIT
                PopupFirst.TimedOut -> PopupPlan.OVERLAY
                is PopupFirst.Address -> when {
                    first.url == "about:blank" -> PopupPlan.WAIT
                    first.url.startsWith("mailto:") -> PopupPlan.OUTSIDE
                    first.url.startsWith("javascript:") -> PopupPlan.REFUSE
                    opener.href == null || opener.href == first.url -> PopupPlan.CHILD
                    else -> PopupPlan.OVERLAY
                }
            }
        }
    }

    @Test
    fun popupClassifierDelegatesScriptAndLinkTransitions() {
        val script = PopupClassifier(PopupOpener.Script, fakePlan)
        assertEquals(PopupPlan.OVERLAY, script.start())

        val link = PopupClassifier(PopupOpener.Link("https://example.org/a"), fakePlan)
        assertEquals(PopupPlan.WAIT, link.start())
        assertEquals(PopupPlan.WAIT, link.address("about:blank"))
        assertEquals(PopupPlan.CHILD, link.address("https://example.org/a"))
        assertEquals(PopupPlan.OVERLAY, link.address("https://accounts.example.org/oauth"))
        assertEquals(PopupPlan.OUTSIDE, link.address("mailto:test@example.org"))
        assertEquals(PopupPlan.REFUSE, link.address("javascript:void(0)"))
        assertEquals(PopupPlan.OVERLAY, link.timedOut())
    }

    @Test
    fun formatPopupOriginReturnsCanonicalOriginOrNeutralLabel() {
        assertEquals("New window", formatPopupOrigin(null))
        assertEquals("New window", formatPopupOrigin(""))
        assertEquals("New window", formatPopupOrigin("   "))
        assertEquals("New window", formatPopupOrigin("about:blank"))
        assertEquals("New window", formatPopupOrigin("javascript:alert(1)"))
        assertEquals("New window", formatPopupOrigin("file:///etc/hosts"))
        assertEquals("New window", formatPopupOrigin("not a url"))

        assertEquals("https://example.org", formatPopupOrigin("https://user:secret@Example.ORG:443/path?token=1#frag"))
        assertEquals("http://example.org", formatPopupOrigin("http://example.org:80/login"))
        assertEquals("https://example.org:8443", formatPopupOrigin("https://example.org:8443/oauth?code=abc"))
        assertEquals("http://localhost:8080", formatPopupOrigin("http://localhost:8080/callback"))
    }
}
