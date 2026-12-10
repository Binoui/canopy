package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MediaPlaybackTest {
    @Test
    fun nonMediaWebViewPausesOnBackgroundAndResumesOnForeground() {
        val tracker = WebViewPauseTracker()
        assertTrue(tracker.paused)

        assertEquals(WebViewPauseAction.NONE, tracker.setForeground(true))
        assertEquals(WebViewPauseAction.RESUME, tracker.setVisible(true))
        assertFalse(tracker.paused)

        assertEquals(WebViewPauseAction.PAUSE, tracker.setForeground(false))
        assertTrue(tracker.paused)

        assertEquals(WebViewPauseAction.RESUME, tracker.setForeground(true))
        assertFalse(tracker.paused)
    }

    @Test
    fun activeMediaKeepsWebViewRunningWhenBackgroundedAndPausesWhenMediaStops() {
        val tracker = WebViewPauseTracker()
        tracker.setForeground(true)
        tracker.setVisible(true)
        assertFalse(tracker.paused)

        assertEquals(WebViewPauseAction.NONE, tracker.setMediaPlaying(true))
        assertEquals(WebViewPauseAction.NONE, tracker.setForeground(false))
        assertFalse(tracker.paused)

        assertEquals(WebViewPauseAction.NONE, tracker.setForeground(true))
        assertEquals(WebViewPauseAction.NONE, tracker.setForeground(false))
        assertFalse(tracker.paused)

        assertEquals(WebViewPauseAction.PAUSE, tracker.setMediaPlaying(false))
        assertTrue(tracker.paused)
    }

    @Test
    fun hidingViewOrNavigatingResetsBackgroundPlayback() {
        val tracker = WebViewPauseTracker()
        tracker.setForeground(true)
        tracker.setVisible(true)
        tracker.setMediaPlaying(true)
        tracker.setForeground(false)
        assertFalse(tracker.paused)

        assertEquals(WebViewPauseAction.PAUSE, tracker.onNewDocument())
        assertTrue(tracker.paused)

        tracker.setForeground(true)
        tracker.setMediaPlaying(true)
        assertFalse(tracker.paused)
        assertEquals(WebViewPauseAction.PAUSE, tracker.setVisible(false))
        assertTrue(tracker.paused)
    }

    @Test
    fun parsesMediaBridgeMessagesStrictly() {
        assertEquals(true, parseMediaPlaybackMessage("1"))
        assertEquals(false, parseMediaPlaybackMessage("0"))
        assertEquals(true, parseMediaPlaybackMessage(" 1 \n"))
        assertNull(parseMediaPlaybackMessage(null))
        assertNull(parseMediaPlaybackMessage(""))
        assertNull(parseMediaPlaybackMessage("true"))
    }
}
