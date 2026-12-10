package dev.binoui.canopy

import android.os.Build
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VaultAuthGateTest {
    private class FakeVaultAuthenticator : VaultAuthenticator {
        val requests = mutableListOf<VaultAuthAction>()
        var nextOutcome: VaultAuthOutcome? = VaultAuthOutcome.Authenticated
        var pendingCallback: ((VaultAuthOutcome) -> Unit)? = null

        override fun authenticate(action: VaultAuthAction, onOutcome: (VaultAuthOutcome) -> Unit) {
            requests.add(action)
            val immediate = nextOutcome
            if (immediate != null) {
                onOutcome(immediate)
            } else {
                pendingCallback = onOutcome
            }
        }
    }

    @Test
    fun authenticatedOutcomeUnlocksWithinGraceWindowAndRelocksAfterTimeout() {
        var nowMs = 1_000L
        val auth = FakeVaultAuthenticator()
        val gate = VaultAuthGate(auth, clockMs = { nowMs }, unlockWindowMs = 30_000L)

        var revealed = false
        var copied = false
        var exported = false

        gate.authorize(VaultAuthAction.RevealPassword) { outcome ->
            if (outcome is VaultAuthOutcome.Authenticated) revealed = true
        }
        assertTrue(revealed)
        assertTrue(gate.isUnlocked())
        assertEquals(listOf(VaultAuthAction.RevealPassword), auth.requests)

        nowMs += 29_999L
        gate.authorize(VaultAuthAction.CopyPassword) { outcome ->
            if (outcome is VaultAuthOutcome.Authenticated) copied = true
        }
        assertTrue(copied)
        assertEquals(1, auth.requests.size)

        nowMs += 1L
        assertFalse(gate.isUnlocked())
        gate.authorize(VaultAuthAction.ExportCsv) { outcome ->
            if (outcome is VaultAuthOutcome.Authenticated) exported = true
        }
        assertTrue(exported)
        assertEquals(listOf(VaultAuthAction.RevealPassword, VaultAuthAction.ExportCsv), auth.requests)
    }

    @Test
    fun cancelledErrorAndNoDeviceSecurityNeverAuthorizeAction() {
        val auth = FakeVaultAuthenticator()
        val gate = VaultAuthGate(auth, clockMs = { 5_000L })

        val failureOutcomes = listOf(
            VaultAuthOutcome.Cancelled,
            VaultAuthOutcome.NoDeviceSecurity,
            VaultAuthOutcome.Error("Too many attempts"),
        )
        for (expected in failureOutcomes) {
            auth.nextOutcome = expected
            var ranAction = false
            var observed: VaultAuthOutcome? = null
            gate.authorize(VaultAuthAction.RevealPassword) { outcome ->
                observed = outcome
                if (outcome is VaultAuthOutcome.Authenticated) ranAction = true
            }
            assertFalse(ranAction)
            assertFalse(gate.isUnlocked())
            assertEquals(expected, observed)
        }
    }

    @Test
    fun lockAndBackgroundClearUnlockStateUnlessPromptInFlight() {
        var nowMs = 10_000L
        val auth = FakeVaultAuthenticator()
        val gate = VaultAuthGate(auth, clockMs = { nowMs })

        gate.authorize(VaultAuthAction.CopyPassword) {}
        assertTrue(gate.isUnlocked())

        gate.onBackground()
        assertFalse(gate.isUnlocked())

        auth.nextOutcome = null
        var finalOutcome: VaultAuthOutcome? = null
        gate.authorize(VaultAuthAction.ExportCsv) { finalOutcome = it }
        assertFalse(gate.isUnlocked())

        var duplicateOutcome: VaultAuthOutcome? = null
        gate.authorize(VaultAuthAction.RevealPassword) { duplicateOutcome = it }
        assertEquals(VaultAuthOutcome.Cancelled, duplicateOutcome)
        assertEquals(2, auth.requests.size)

        gate.onBackground()
        auth.pendingCallback?.invoke(VaultAuthOutcome.Authenticated)
        assertEquals(VaultAuthOutcome.Authenticated, finalOutcome)
        assertTrue(gate.isUnlocked())

        gate.lock()
        assertFalse(gate.isUnlocked())
    }

    @Test
    fun apiLevelPromptModeAndErrorMappingHandleAllCases() {
        assertEquals(VaultAuthPromptMode.LegacyDeviceCredential, vaultPromptMode(Build.VERSION_CODES.O))
        assertEquals(VaultAuthPromptMode.LegacyDeviceCredential, vaultPromptMode(Build.VERSION_CODES.Q))
        assertEquals(VaultAuthPromptMode.Api30StrongOrCredential, vaultPromptMode(Build.VERSION_CODES.R))
        assertEquals(VaultAuthPromptMode.Api30StrongOrCredential, vaultPromptMode(36))

        assertNull(mapApi30CanAuthenticate(BiometricManager.BIOMETRIC_SUCCESS, isDeviceSecure = true))
        assertEquals(
            VaultAuthOutcome.NoDeviceSecurity,
            mapApi30CanAuthenticate(BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED, isDeviceSecure = false),
        )
        assertEquals(
            VaultAuthOutcome.NoDeviceSecurity,
            mapApi30CanAuthenticate(BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE, isDeviceSecure = false),
        )
        assertTrue(
            mapApi30CanAuthenticate(BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE, isDeviceSecure = true)
                is VaultAuthOutcome.Error,
        )

        assertEquals(
            VaultAuthOutcome.Cancelled,
            mapBiometricAuthError(BiometricPrompt.ERROR_USER_CANCELED, "Canceled"),
        )
        assertEquals(
            VaultAuthOutcome.Cancelled,
            mapBiometricAuthError(BiometricPrompt.ERROR_NEGATIVE_BUTTON, "Cancel"),
        )
        assertEquals(
            VaultAuthOutcome.NoDeviceSecurity,
            mapBiometricAuthError(BiometricPrompt.ERROR_NO_DEVICE_CREDENTIAL, "No lock screen"),
        )
        assertEquals(
            VaultAuthOutcome.Error("Locked out"),
            mapBiometricAuthError(BiometricPrompt.ERROR_LOCKOUT, "Locked out"),
        )
        assertEquals(
            VaultAuthOutcome.Error("Authentication failed."),
            mapBiometricAuthError(BiometricPrompt.ERROR_HW_UNAVAILABLE, ""),
        )
    }

    @Test
    fun vaultAuthNoticeReturnsClearGuidanceForNoDeviceSecurityAndErrors() {
        assertNull(vaultAuthNotice(VaultAuthOutcome.Authenticated))
        assertNull(vaultAuthNotice(VaultAuthOutcome.Cancelled))
        val noSecurityNotice = vaultAuthNotice(VaultAuthOutcome.NoDeviceSecurity)
        assertTrue(noSecurityNotice != null && noSecurityNotice.contains("screen lock"))
        assertEquals("Sensor busy", vaultAuthNotice(VaultAuthOutcome.Error("Sensor busy")))
        assertEquals("Authentication failed.", vaultAuthNotice(VaultAuthOutcome.Error("")))
    }
}
