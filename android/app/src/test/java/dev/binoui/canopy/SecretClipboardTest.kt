package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SecretClipboardTest {
    private class FakeClipboardPlatform : SecretClipboardPlatform {
        data class Scheduled(val delayMs: Long, val action: () -> Unit, var cancelled: Boolean = false)

        var currentLabel: String? = null
        var currentText: String? = null
        var currentOwner: String? = null
        var clearCount: Int = 0
        val scheduled = mutableListOf<Scheduled>()

        override fun setSensitiveText(label: String, text: String, ownerToken: String) {
            currentLabel = label
            currentText = text
            currentOwner = ownerToken
        }

        override fun currentOwnerToken(): String? = currentOwner

        override fun clear() {
            clearCount++
            currentLabel = null
            currentText = null
            currentOwner = null
        }

        override fun schedule(delayMs: Long, action: () -> Unit): () -> Unit {
            val item = Scheduled(delayMs, action)
            scheduled.add(item)
            return { item.cancelled = true }
        }

        fun replaceWithUserClip(text: String) {
            currentLabel = "user"
            currentText = text
            currentOwner = null
        }

        fun fireLastScheduled() {
            val item = scheduled.last()
            if (!item.cancelled) item.action()
        }
    }

    @Test
    fun closingAProfileCancelsTheTimerAndClearsOnlyItsOwnSecret() {
        val platform = FakeClipboardPlatform()
        val clipboard = SecretClipboard(platform, isForeground = { true })
        clipboard.copy("secret")
        clipboard.close()
        assertTrue(platform.scheduled.last().cancelled)
        assertNull(platform.currentText)

        clipboard.copy("secret")
        platform.replaceWithUserClip("keep")
        clipboard.close()
        assertEquals("keep", platform.currentText)
    }

    @Test
    fun copySetsSensitiveClipAndClearsAfterDelayWhileForeground() {
        val platform = FakeClipboardPlatform()
        var foreground = true
        val clipboard = SecretClipboard(
            platform = platform,
            isForeground = { foreground },
            nextToken = { "tok-1" },
        )

        clipboard.copy("s3cr3t!")

        assertEquals(SecretClipboard.CLIP_LABEL, platform.currentLabel)
        assertEquals("s3cr3t!", platform.currentText)
        assertEquals("tok-1", platform.currentOwner)
        assertEquals(1, platform.scheduled.size)
        assertEquals(SecretClipboard.DEFAULT_CLEAR_DELAY_MS, platform.scheduled[0].delayMs)

        platform.fireLastScheduled()

        assertEquals(1, platform.clearCount)
        assertNull(platform.currentText)
        assertNull(platform.currentOwner)
    }

    @Test
    fun timerDoesNotClobberClipReplacedByUser() {
        val platform = FakeClipboardPlatform()
        val clipboard = SecretClipboard(
            platform = platform,
            isForeground = { true },
            nextToken = { "tok-1" },
        )

        clipboard.copy("first-secret")
        platform.replaceWithUserClip("user copied something else")
        platform.fireLastScheduled()

        assertEquals(0, platform.clearCount)
        assertEquals("user copied something else", platform.currentText)
    }

    @Test
    fun backgroundTimerDefersClearUntilForegroundIfStillOwned() {
        val platform = FakeClipboardPlatform()
        var foreground = false
        val clipboard = SecretClipboard(
            platform = platform,
            isForeground = { foreground },
            nextToken = { "tok-bg" },
        )

        clipboard.copy("bg-secret")
        platform.fireLastScheduled()

        assertEquals(0, platform.clearCount)
        assertEquals("bg-secret", platform.currentText)

        foreground = true
        clipboard.onForeground()

        assertEquals(1, platform.clearCount)
        assertNull(platform.currentText)
    }

    @Test
    fun backgroundDeferredClearRespectsUserReplacementBeforeForeground() {
        val platform = FakeClipboardPlatform()
        var foreground = false
        val clipboard = SecretClipboard(
            platform = platform,
            isForeground = { foreground },
            nextToken = { "tok-bg-2" },
        )

        clipboard.copy("bg-secret")
        platform.fireLastScheduled()
        platform.replaceWithUserClip("new text from another app")

        foreground = true
        clipboard.onForeground()

        assertEquals(0, platform.clearCount)
        assertEquals("new text from another app", platform.currentText)
    }

    @Test
    fun secondCopyCancelsFirstTimerAndReplacesOwnerToken() {
        val platform = FakeClipboardPlatform()
        var seq = 0
        val clipboard = SecretClipboard(
            platform = platform,
            isForeground = { true },
            nextToken = { "tok-${++seq}" },
        )

        clipboard.copy("secret-1")
        clipboard.copy("secret-2")

        assertEquals(2, platform.scheduled.size)
        assertTrue(platform.scheduled[0].cancelled)
        assertFalse(platform.scheduled[1].cancelled)
        assertEquals("secret-2", platform.currentText)
        assertEquals("tok-2", platform.currentOwner)

        platform.scheduled[0].action()
        assertEquals(0, platform.clearCount)
        assertEquals("secret-2", platform.currentText)

        platform.fireLastScheduled()
        assertEquals(1, platform.clearCount)
        assertNull(platform.currentText)
    }
}
