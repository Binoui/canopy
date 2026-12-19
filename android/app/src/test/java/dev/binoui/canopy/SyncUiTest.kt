package dev.binoui.canopy

import com.google.zxing.BinaryBitmap
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.SyncAccount
import uniffi.canopy_android.SyncCodeAction
import uniffi.canopy_android.SyncCodePreview
import uniffi.canopy_android.SyncDevice
import uniffi.canopy_android.SyncDeviceKind
import uniffi.canopy_android.SyncNotice
import uniffi.canopy_android.SyncPasswordReason
import uniffi.canopy_android.SyncRequest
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

    private class FakeFlagSecureTarget(var secured: Boolean = false) : FlagSecureTarget {
        var addCalls = 0
        var clearCalls = 0

        override fun hasFlagSecure(): Boolean = secured

        override fun addFlagSecure() {
            addCalls++
            secured = true
        }

        override fun clearFlagSecure() {
            clearCalls++
            secured = false
        }
    }

    private class FakeSyncClipboardPlatform : SecretClipboardPlatform {
        var label: String? = null
        var text: String? = null
        var owner: String? = null
        var clearCalls = 0
        var lastDelayMs: Long? = null
        var pendingAction: (() -> Unit)? = null

        override fun setSensitiveText(label: String, text: String, ownerToken: String) {
            this.label = label
            this.text = text
            this.owner = ownerToken
        }

        override fun currentOwnerToken(): String? = owner

        override fun clear() {
            clearCalls++
            label = null
            text = null
            owner = null
        }

        override fun schedule(delayMs: Long, action: () -> Unit): () -> Unit {
            lastDelayMs = delayMs
            pendingAction = action
            return { pendingAction = null }
        }
    }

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
    fun reconnectProtectsBoundProfilesEvenWhenTheLastFormWasEmailSignIn() {
        for (email in listOf(null, sampleAccount.email)) {
            val retry = SyncStatus(SyncState.Reconnect(sampleAccount.server, email, "Offline"), null, null)
            assertEquals("Reconnect this device", syncSummaryLine(retry))
            assertTrue(syncWindowNeedsFlagSecure(retry, SyncAuthMode.Email.SignIn))
        }
    }

    @Test
    fun registrationRequiresConfirmationAndAcceptsAnOptionalInvite() {
        val server = "https://sync.example.org"
        assertNull(createSyncRequest(server, "code", "invite", saved = false))
        assertEquals(
            SyncRequest.CreateWithCode(server, "code", "invite"),
            createSyncRequest(" $server ", "code", " invite ", saved = true),
        )
        assertEquals(
            SyncRequest.CreateWithCode(server, "code", null),
            createSyncRequest(server, "code", "  ", saved = true),
        )
    }

    @Test
    fun codeAccountsShowTheServerAndProtectSetupAndUnlock() {
        val account = sampleAccount.copy(email = null)
        val connected = SyncStatus(SyncState.UpToDate(1L), account, null)
        assertEquals("Up to date · sync.canopy.test", syncSummaryLine(connected))
        assertEquals("Syncing… · sync.canopy.test", syncSummaryLine(connected.copy(state = SyncState.Working)))
        assertEquals("Offline · sync.canopy.test", syncSummaryLine(connected.copy(state = SyncState.Offline(1L, 0u))))
        val off = SyncStatus(SyncState.Off, null, null)
        assertTrue(syncWindowNeedsFlagSecure(off, SyncAuthMode.Code.Create))
        assertTrue(syncWindowNeedsFlagSecure(off, SyncAuthMode.Code.Join))
        assertFalse(syncWindowNeedsFlagSecure(connected, SyncAuthMode.Code.Create, signedIn = true))
        val locked = connected.copy(state = SyncState.NeedsPassword(SyncPasswordReason.KEYRING_UNAVAILABLE))
        assertTrue(syncWindowNeedsFlagSecure(locked, SyncAuthMode.Email.SignIn))
    }

    @Test
    fun pairingQrPreservesTheServerPathAndCode() {
        val text = "CANOPY-SYNC-1\nhttps://example.test/one\n" +
            "CS1-000G40R4-0M30E209-185GR38E-1W8124GK-2GAHC5RR-34D1P70X-3RFJ0892-4CG0MGFJ"
        val qr = checkNotNull(pairingMatrix(text))
        val scale = 5
        val width = qr.width * scale
        val pixels = IntArray(width * width) { i ->
            if (qr[i % width / scale, i / width / scale]) 0 else 0xffffff
        }
        val bitmap = BinaryBitmap(HybridBinarizer(RGBLuminanceSource(width, width, pixels)))
        assertEquals(text, QRCodeReader().decode(bitmap).text)
        assertNull(pairingMatrix("a".repeat(4096)))
    }

    @Test
    fun confirmedScanUsesTheScannedServerAndUnlocksOnlyBoundDevices() {
        val pairing = SyncCodePreview.Pairing("https://example.test/group", "saved")
        val join = SyncRequest.JoinWithCode(pairing.server, pairing.code)
        assertEquals(join, pairing.request(SyncState.Off))
        assertEquals(join, pairing.request(SyncState.Reconnect(pairing.server, null, null)))
        assertEquals(join, pairing.request(SyncState.NeedsPassword(SyncPasswordReason.COPIED_PROFILE)))
        assertEquals(
            SyncRequest.UnlockWithCode(pairing.code),
            pairing.request(SyncState.NeedsPassword(SyncPasswordReason.PASSWORD_CHANGED)),
        )
    }

    @Test
    fun rotationProtectsTheDialogAndRequiresSavingTheReplacement() {
        val status = SyncStatus(SyncState.UpToDate(1L), sampleAccount.copy(email = null), null)
        for (action in SyncCodeAction.entries) {
            assertTrue(syncWindowNeedsFlagSecure(status, SyncAuthMode.Email.SignIn, true, SyncDialog.Code(action)))
        }
        val replacement = SyncCodePreview.Replacement("new")
        assertNull(replacement.request("old", saved = false))
        assertEquals(SyncRequest.RotateCode("old", "new"), replacement.request("old", saved = true))
        val notice = describeSyncNotice(SyncNotice.PasswordChanged, codeAccount = true)
        assertTrue(notice.text.contains("code changed"))
        assertTrue(notice.text.contains("other devices"))
        assertFalse(notice.text.contains("password"))
    }

    @Test
    fun noticesDescribeTextAndDismissibility() {
        val unsaved = describeSyncNotice(SyncNotice.CredentialsNotSaved("keystore locked"))
        assertTrue(unsaved.dismissible)
        assertTrue(unsaved.text.contains("keystore locked"))

        val signedOut = describeSyncNotice(SyncNotice.SignedOut)
        assertFalse(signedOut.dismissible)
        assertTrue(signedOut.text.contains("local trees are kept"))

        val passwordChanged = describeSyncNotice(SyncNotice.PasswordChanged)
        assertTrue(passwordChanged.dismissible)
        assertTrue(passwordChanged.text.contains("password changed"))

        val secretKey = "ABCD-EFGH-JKLM-NPQR-STVW-XYZ0-1234-5678"
        val recovery = describeSyncNotice(SyncNotice.RecoveryKey(secretKey))
        assertTrue(recovery.dismissible)
        assertTrue(recovery.text.contains("not be shown again"))
        assertFalse(recovery.text.contains(secretKey))

        val conflict = describeSyncNotice(SyncNotice.MoveUndone("Padman", 1u))
        assertFalse(conflict.dismissible)
        assertTrue(conflict.text.contains("Padman"))
    }

    @Test
    fun passwordReasonMessagesExplainPasswordChangedAndAccountReset() {
        val changed = describePasswordReason(SyncPasswordReason.PASSWORD_CHANGED)
        assertTrue(changed.contains("changed"))
        assertTrue(changed.contains("recovery key"))

        val reset = describePasswordReason(SyncPasswordReason.ACCOUNT_RESET)
        assertTrue(reset.contains("reset"))
        assertTrue(reset.contains("recovery key"))

        val keyring = describePasswordReason(SyncPasswordReason.KEYRING_UNAVAILABLE)
        assertTrue(keyring.contains("Keystore"))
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

    @Test
    fun validatesRenameDeviceChangePasswordAndMakeRecoveryKeyForms() {
        assertTrue(validateRenameDevice("   ") is SyncFormValidation.Invalid)
        assertEquals(
            SyncFormValidation.Valid(SyncRequest.RenameDevice("Work Pixel")),
            validateRenameDevice("  Work Pixel  "),
        )

        assertTrue(validateChangePassword("", "next", "next") is SyncFormValidation.Invalid)
        assertTrue(validateChangePassword("old", "", "") is SyncFormValidation.Invalid)
        val mismatch = validateChangePassword("old", "next-1", "next-2")
        assertTrue(mismatch is SyncFormValidation.Invalid)
        assertTrue((mismatch as SyncFormValidation.Invalid).message.contains("do not match"))
        assertEquals(
            SyncFormValidation.Valid(SyncRequest.ChangePassword(current = "old", newPassword = "next")),
            validateChangePassword("old", "next", "next"),
        )

        assertTrue(validateMakeRecoveryKey("") is SyncFormValidation.Invalid)
        assertEquals(
            SyncFormValidation.Valid(SyncRequest.MakeRecoveryKey(password = "secret")),
            validateMakeRecoveryKey("secret"),
        )
    }

    @Test
    fun validatesRecoverAndResetAccountForms() {
        assertTrue(validateRecover("", "a@b.c", "KEY", "pw", "pw") is SyncFormValidation.Invalid)
        assertTrue(validateRecover("sync.example.org", "a@b.c", "KEY", "pw", "pw") is SyncFormValidation.Invalid)
        assertTrue(validateRecover("https://s", " ", "KEY", "pw", "pw") is SyncFormValidation.Invalid)
        assertTrue(validateRecover("https://s", "a@b.c", "  ", "pw", "pw") is SyncFormValidation.Invalid)
        assertTrue(validateRecover("https://s", "a@b.c", "KEY", "", "") is SyncFormValidation.Invalid)
        assertTrue(validateRecover("https://s", "a@b.c", "KEY", "pw1", "pw2") is SyncFormValidation.Invalid)
        assertEquals(
            SyncFormValidation.Valid(
                SyncRequest.Recover(
                    server = "https://sync.canopy.test",
                    email = "alice@canopy.test",
                    recoveryKey = "ABCD-EFGH",
                    newPassword = "new-password",
                ),
            ),
            validateRecover(
                server = " https://sync.canopy.test ",
                email = " alice@canopy.test ",
                recoveryKey = " ABCD-EFGH ",
                newPassword = "new-password",
                confirm = "new-password",
            ),
        )

        assertTrue(validateResetAccount("https://s", "a@b.c", " ", "pw", "pw") is SyncFormValidation.Invalid)
        assertTrue(validateResetAccount("https://s", "a@b.c", "CODE", "pw1", "pw2") is SyncFormValidation.Invalid)
        assertEquals(
            SyncFormValidation.Valid(
                SyncRequest.ResetAccount(
                    server = "https://sync.canopy.test",
                    email = "alice@canopy.test",
                    code = "ADMIN-CODE",
                    newPassword = "fresh-password",
                ),
            ),
            validateResetAccount(
                server = " https://sync.canopy.test ",
                email = " alice@canopy.test ",
                code = " ADMIN-CODE ",
                newPassword = "fresh-password",
                confirm = "fresh-password",
            ),
        )
    }

    @Test
    fun flagSecureActivatesOnlyWhileRecoveryKeyNoticeIsVisibleAndRestoresCleanly() {
        val withKey = SyncStatus(
            state = SyncState.UpToDate(1L),
            account = sampleAccount.copy(hasRecoveryKey = true),
            notice = SyncNotice.RecoveryKey("ABCD-EFGH-JKLM-NPQR-STVW-XYZ0-1234-5678"),
        )
        val dismissed = withKey.copy(notice = null)
        val passwordNotice = withKey.copy(notice = SyncNotice.PasswordChanged)

        assertTrue(syncWindowNeedsFlagSecure(withKey, SyncAuthMode.Email.SignIn, signedIn = true))
        assertFalse(syncWindowNeedsFlagSecure(dismissed, SyncAuthMode.Email.SignIn, signedIn = true))
        assertFalse(syncWindowNeedsFlagSecure(passwordNotice, SyncAuthMode.Email.SignIn, signedIn = true))
        assertTrue(syncWindowNeedsFlagSecure(SyncStatus(SyncState.Off, null, null), SyncAuthMode.Email.Recover, signedIn = false))
        assertTrue(syncWindowNeedsFlagSecure(SyncStatus(SyncState.Off, null, null), SyncAuthMode.Email.ResetAccount, signedIn = false))
        assertFalse(syncWindowNeedsFlagSecure(SyncStatus(SyncState.Off, null, null), SyncAuthMode.Email.SignIn, signedIn = false))
        assertFalse(syncWindowNeedsFlagSecure(dismissed, SyncAuthMode.Email.Recover, signedIn = true))

        val sheetWindow = FakeFlagSecureTarget(secured = false)
        val activityWindow = FakeFlagSecureTarget(secured = false)
        val alreadySecuredWindow = FakeFlagSecureTarget(secured = true)

        val release = acquireFlagSecure(listOf(sheetWindow, activityWindow, alreadySecuredWindow))

        assertTrue(sheetWindow.secured)
        assertTrue(activityWindow.secured)
        assertTrue(alreadySecuredWindow.secured)
        assertEquals(1, sheetWindow.addCalls)
        assertEquals(1, activityWindow.addCalls)
        assertEquals(0, alreadySecuredWindow.addCalls)

        release()

        assertFalse(sheetWindow.secured)
        assertFalse(activityWindow.secured)
        assertTrue(alreadySecuredWindow.secured)
        assertEquals(1, sheetWindow.clearCalls)
        assertEquals(1, activityWindow.clearCalls)
        assertEquals(0, alreadySecuredWindow.clearCalls)
    }

    @Test
    fun recoveryKeyCopiesThroughSecretClipboardWithAutoClear() {
        val platform = FakeSyncClipboardPlatform()
        var foreground = true
        val clipboard = SecretClipboard(
            platform = platform,
            isForeground = { foreground },
            nextToken = { "recovery-tok-1" },
        )
        val notice = SyncNotice.RecoveryKey("ABCD-EFGH-JKLM-NPQR-STVW-XYZ0-1234-5678")

        clipboard.copy(notice.key)

        assertEquals(SecretClipboard.CLIP_LABEL, platform.label)
        assertEquals(notice.key, platform.text)
        assertEquals("recovery-tok-1", platform.owner)
        assertEquals(SecretClipboard.DEFAULT_CLEAR_DELAY_MS, platform.lastDelayMs)

        foreground = false
        platform.pendingAction?.invoke()
        assertEquals(0, platform.clearCalls)
        assertEquals(notice.key, platform.text)

        foreground = true
        clipboard.onForeground()
        assertEquals(1, platform.clearCalls)
        assertNull(platform.text)
    }
}
