package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.SyncAccount
import uniffi.canopy_android.SyncDevice
import uniffi.canopy_android.SyncDeviceKind
import uniffi.canopy_android.SyncNotice
import uniffi.canopy_android.SyncPasswordReason
import uniffi.canopy_android.SyncState
import uniffi.canopy_android.SyncStatus

class SyncUiTest {
    private val sampleAccount = SyncAccount(
        server = "https://sync.canopy.test",
        host = "sync.canopy.test",
        email = "alice@canopy.test",
        thisDevice = "dev-1",
        devices = listOf(
            SyncDevice("dev-1", "Pixel 8", SyncDeviceKind.PHONE, 1_700_000_000_000L, retired = false, current = true),
            SyncDevice("dev-2", "Padman", SyncDeviceKind.DESKTOP, 1_700_000_050_000L, retired = false, current = false),
        ),
        hasRecoveryKey = false,
        usedBytes = 4096uL,
        quotaBytes = 10_485_760uL,
    )

    @Test
    fun summaryLineReflectsEachSyncState() {
        assertEquals("Not signed in", syncSummaryLine(SyncStatus(SyncState.Off, null, null)))
        assertEquals("Connecting…", syncSummaryLine(SyncStatus(SyncState.Working, null, null)))
        assertEquals("Up to date · alice@canopy.test", syncSummaryLine(SyncStatus(SyncState.UpToDate(1L), sampleAccount, null)))
        assertEquals(
            "Offline · 3 pending · alice@canopy.test",
            syncSummaryLine(SyncStatus(SyncState.Offline(1L, 3u), sampleAccount, null)),
        )
        assertEquals(
            "Unlock required",
            syncSummaryLine(SyncStatus(SyncState.NeedsPassword(SyncPasswordReason.KEYRING_UNAVAILABLE), sampleAccount, null)),
        )
        assertEquals(
            "Sign in as a new device",
            syncSummaryLine(SyncStatus(SyncState.NeedsPassword(SyncPasswordReason.COPIED_PROFILE), null, null)),
        )
        assertEquals("Update required", syncSummaryLine(SyncStatus(SyncState.NeedsUpdate, sampleAccount, null)))
        assertEquals(
            "Clock ahead on Padman",
            syncSummaryLine(SyncStatus(SyncState.ClockAhead("dev-2", "Padman", 120_000L), sampleAccount, null)),
        )
        assertEquals("Removed from sync", syncSummaryLine(SyncStatus(SyncState.Removed, null, null)))
        assertEquals("Bad password", syncSummaryLine(SyncStatus(SyncState.Failed("Bad password"), null, null)))
    }

    @Test
    fun noticesDescribeTextAndDismissibility() {
        val unsaved = describeSyncNotice(SyncNotice.CredentialsNotSaved("keystore locked"))
        assertTrue(unsaved.dismissible)
        assertTrue(unsaved.text.contains("keystore locked"))

        val signedOut = describeSyncNotice(SyncNotice.SignedOut)
        assertFalse(signedOut.dismissible)
        assertTrue(signedOut.text.contains("local trees are kept"))

        val conflict = describeSyncNotice(SyncNotice.MoveUndone("Padman", 1u))
        assertFalse(conflict.dismissible)
        assertTrue(conflict.text.contains("Padman"))
    }

    @Test
    fun formatsQuotaBytesAndRelativeTime() {
        assertEquals("512 B", formatSyncBytes(512L))
        assertEquals("1.5 KB", formatSyncBytes(1536L))
        assertEquals("10.0 MB", formatSyncBytes(10L * 1024L * 1024L))

        val now = 1_700_000_000_000L
        assertEquals("just now", formatRelativeTime(now - 10_000L, now))
        assertEquals("5m ago", formatRelativeTime(now - 5 * 60_000L, now))
        assertEquals("2h ago", formatRelativeTime(now - 2 * 3_600_000L, now))
        assertEquals("3d ago", formatRelativeTime(now - 3 * 86_400_000L, now))
    }
}
