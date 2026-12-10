package dev.binoui.canopy

import android.app.Activity
import android.os.Build
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import java.io.ByteArrayInputStream
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VaultAuthGateTest {
    private class FakeVaultAuthenticator : VaultAuthenticator {
        val requests = mutableListOf<VaultAuthAction>()
        var nextOutcome: VaultAuthOutcome? = VaultAuthOutcome.Authenticated
        val pendingCallbacks = mutableListOf<(VaultAuthOutcome) -> Unit>()
        var cancelCalls = 0

        override fun authenticate(action: VaultAuthAction, onOutcome: (VaultAuthOutcome) -> Unit) {
            requests.add(action)
            val immediate = nextOutcome
            if (immediate != null) {
                onOutcome(immediate)
            } else {
                pendingCallbacks.add(onOutcome)
            }
        }

        override fun cancel() {
            cancelCalls++
        }
    }

    @Test
    fun authenticatedOutcomeUnlocksWithinMonotonicGraceWindowAndRelocksAfterTimeout() {
        var elapsedMs = 1_000L
        val auth = FakeVaultAuthenticator()
        val gate = VaultAuthGate(auth, clockMs = { elapsedMs }, unlockWindowMs = 30_000L)

        var revealed = false
        var copied = false
        var exported = false

        gate.authorize(VaultAuthAction.RevealPassword) { outcome ->
            if (outcome is VaultAuthOutcome.Authenticated) revealed = true
        }
        val gen = gate.generation()
        assertTrue(revealed)
        assertTrue(gate.isUnlocked())
        assertTrue(gate.isAuthorized(gen))
        assertEquals(listOf(VaultAuthAction.RevealPassword), auth.requests)

        elapsedMs += 29_999L
        gate.authorize(VaultAuthAction.CopyPassword) { outcome ->
            if (outcome is VaultAuthOutcome.Authenticated) copied = true
        }
        assertTrue(copied)
        assertTrue(gate.isAuthorized(gen))
        assertEquals(1, auth.requests.size)

        elapsedMs += 1L
        assertFalse(gate.isUnlocked())
        assertFalse(gate.isAuthorized(gen))
        gate.authorize(VaultAuthAction.ExportCsv) { outcome ->
            if (outcome is VaultAuthOutcome.Authenticated) exported = true
        }
        assertTrue(exported)
        assertEquals(listOf(VaultAuthAction.RevealPassword, VaultAuthAction.ExportCsv), auth.requests)
    }

    @Test
    fun requireFreshAuthPromptsEvenWithinActiveGraceWindow() {
        var elapsedMs = 5_000L
        val auth = FakeVaultAuthenticator()
        val gate = VaultAuthGate(auth, clockMs = { elapsedMs }, unlockWindowMs = 30_000L)

        gate.authorize(VaultAuthAction.RevealPassword) {}
        assertTrue(gate.isUnlocked())
        assertEquals(1, auth.requests.size)

        elapsedMs += 1_000L
        auth.nextOutcome = VaultAuthOutcome.Cancelled
        var exportOutcome: VaultAuthOutcome? = null
        gate.authorize(VaultAuthAction.ExportCsv, requireFreshAuth = true) { exportOutcome = it }

        assertEquals(VaultAuthOutcome.Cancelled, exportOutcome)
        assertFalse(gate.isUnlocked())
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
    fun staleCallbackAfterLockCannotUnlockOrFireActionAndDoesNotClobberNewRequest() {
        var elapsedMs = 10_000L
        val auth = FakeVaultAuthenticator()
        auth.nextOutcome = null
        val gate = VaultAuthGate(auth, clockMs = { elapsedMs })

        var staleFired = false
        gate.authorize(VaultAuthAction.RevealPassword) { staleFired = true }
        assertEquals(1, auth.pendingCallbacks.size)
        val firstGeneration = gate.generation()

        gate.lock()
        assertFalse(gate.isUnlocked())
        assertFalse(gate.isAuthorized(firstGeneration))
        assertTrue(gate.generation() > firstGeneration)
        assertEquals(1, auth.cancelCalls)

        var secondOutcome: VaultAuthOutcome? = null
        gate.authorize(VaultAuthAction.CopyPassword) { secondOutcome = it }
        assertEquals(2, auth.pendingCallbacks.size)

        auth.pendingCallbacks[0].invoke(VaultAuthOutcome.Authenticated)
        assertFalse(staleFired)
        assertFalse(gate.isUnlocked())
        assertNull(secondOutcome)

        auth.pendingCallbacks[1].invoke(VaultAuthOutcome.Authenticated)
        assertEquals(VaultAuthOutcome.Authenticated, secondOutcome)
        assertTrue(gate.isUnlocked())
        assertTrue(gate.isAuthorized(gate.generation()))
        assertFalse(gate.isAuthorized(firstGeneration))
    }

    @Test
    fun lockAndBackgroundClearUnlockStateUnlessPromptInFlight() {
        var elapsedMs = 10_000L
        val auth = FakeVaultAuthenticator()
        val gate = VaultAuthGate(auth, clockMs = { elapsedMs })

        gate.authorize(VaultAuthAction.CopyPassword) {}
        val unlockedGeneration = gate.generation()
        assertTrue(gate.isUnlocked())
        assertTrue(gate.isAuthorized(unlockedGeneration))

        gate.onBackground()
        assertFalse(gate.isUnlocked())
        assertFalse(gate.isAuthorized(unlockedGeneration))

        auth.nextOutcome = null
        var finalOutcome: VaultAuthOutcome? = null
        gate.authorize(VaultAuthAction.ExportCsv) { finalOutcome = it }
        assertFalse(gate.isUnlocked())

        var duplicateOutcome: VaultAuthOutcome? = null
        gate.authorize(VaultAuthAction.RevealPassword) { duplicateOutcome = it }
        assertEquals(VaultAuthOutcome.Cancelled, duplicateOutcome)
        assertEquals(2, auth.requests.size)

        gate.onBackground()
        auth.pendingCallbacks.single().invoke(VaultAuthOutcome.Authenticated)
        assertEquals(VaultAuthOutcome.Authenticated, finalOutcome)
        assertTrue(gate.isUnlocked())

        gate.lock()
        assertFalse(gate.isUnlocked())
    }

    @Test
    fun apiLevelPromptModesRouteApi26Api28AndApi30Distinctly() {
        assertEquals(VaultAuthPromptMode.Api26ConfirmCredential, vaultPromptMode(Build.VERSION_CODES.O))
        assertEquals(VaultAuthPromptMode.Api26ConfirmCredential, vaultPromptMode(Build.VERSION_CODES.O_MR1))
        assertEquals(VaultAuthPromptMode.Api28BiometricOrCredential, vaultPromptMode(Build.VERSION_CODES.P))
        assertEquals(VaultAuthPromptMode.Api28BiometricOrCredential, vaultPromptMode(Build.VERSION_CODES.Q))
        assertEquals(VaultAuthPromptMode.Api30StrongOrCredential, vaultPromptMode(Build.VERSION_CODES.R))
        assertEquals(VaultAuthPromptMode.Api30StrongOrCredential, vaultPromptMode(36))

        assertEquals(VaultAuthOutcome.Authenticated, mapConfirmCredentialResult(Activity.RESULT_OK))
        assertEquals(VaultAuthOutcome.Cancelled, mapConfirmCredentialResult(Activity.RESULT_CANCELED))
        assertTrue(mapConfirmCredentialResult(Activity.RESULT_FIRST_USER) is VaultAuthOutcome.Error)
    }

    @Test
    fun api30FallsBackToDeviceCredentialWhenBiometricHardwareOrUpdateFails() {
        val strongOrCredential = BiometricManager.Authenticators.BIOMETRIC_STRONG or
            BiometricManager.Authenticators.DEVICE_CREDENTIAL

        assertEquals(
            Api30AuthResolution.Ready(strongOrCredential),
            resolveApi30Authenticators(
                strongOrCredentialStatus = BiometricManager.BIOMETRIC_SUCCESS,
                deviceCredentialStatus = { error("should not query fallback") },
                isDeviceSecure = true,
            ),
        )

        for (biometricError in listOf(
            BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE,
            BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE,
            BiometricManager.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED,
        )) {
            assertEquals(
                Api30AuthResolution.Ready(BiometricManager.Authenticators.DEVICE_CREDENTIAL),
                resolveApi30Authenticators(
                    strongOrCredentialStatus = biometricError,
                    deviceCredentialStatus = { BiometricManager.BIOMETRIC_SUCCESS },
                    isDeviceSecure = true,
                ),
            )
        }

        assertEquals(
            Api30AuthResolution.Failed(VaultAuthOutcome.NoDeviceSecurity),
            resolveApi30Authenticators(
                strongOrCredentialStatus = BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED,
                deviceCredentialStatus = { error("should not query fallback when unsecured") },
                isDeviceSecure = false,
            ),
        )

        assertEquals(
            Api30AuthResolution.Failed(VaultAuthOutcome.NoDeviceSecurity),
            resolveApi30Authenticators(
                strongOrCredentialStatus = BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE,
                deviceCredentialStatus = { BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED },
                isDeviceSecure = false,
            ),
        )

        val unavailable = resolveApi30Authenticators(
            strongOrCredentialStatus = BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE,
            deviceCredentialStatus = { BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE },
            isDeviceSecure = true,
        )
        assertTrue(unavailable is Api30AuthResolution.Failed && unavailable.outcome is VaultAuthOutcome.Error)
    }

    @Test
    fun biometricErrorMappingAndNoticesHandleAllCases() {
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

        assertNull(vaultAuthNotice(VaultAuthOutcome.Authenticated))
        assertNull(vaultAuthNotice(VaultAuthOutcome.Cancelled))
        val noSecurityNotice = vaultAuthNotice(VaultAuthOutcome.NoDeviceSecurity)
        assertTrue(noSecurityNotice != null && noSecurityNotice.contains("screen lock"))
        assertEquals("Sensor busy", vaultAuthNotice(VaultAuthOutcome.Error("Sensor busy")))
        assertEquals("Authentication failed.", vaultAuthNotice(VaultAuthOutcome.Error("")))
    }

    @Test
    fun editRequiresVaultAuthWhenOriginChangesWithoutReplacementPassword() {
        assertFalse(editRequiresVaultAuth("https://example.com", "https://example.com", ""))
        assertFalse(editRequiresVaultAuth("https://example.com", "  https://example.com  ", ""))
        assertFalse(editRequiresVaultAuth("http://localhost:8080", "http://localhost:8080", ""))

        assertTrue(editRequiresVaultAuth("https://example.com", "https://example.com:0", ""))
        assertTrue(editRequiresVaultAuth("http://localhost:8080", "http://LOCALHOST:8080", ""))
        assertTrue(editRequiresVaultAuth("http://localhost:8080", "LOCALHOST:8080", ""))
        assertTrue(editRequiresVaultAuth("https://example.com", "HTTPS://EXAMPLE.COM:443/login", ""))
        assertTrue(editRequiresVaultAuth("https://example.com", "example.com/account", ""))
        assertTrue(editRequiresVaultAuth("https://example.com", "https://evil.example", ""))
        assertTrue(editRequiresVaultAuth("https://example.com", "http://example.com", ""))
        assertTrue(editRequiresVaultAuth("https://example.com", "https://example.com:8443", ""))
        assertTrue(editRequiresVaultAuth("https://example.com", "not a valid url", ""))

        assertFalse(editRequiresVaultAuth("https://example.com", "https://evil.example", "new-secret"))
        assertFalse(editRequiresVaultAuth("https://example.com", "https://example.com:0", " "))
    }

    @Test
    fun deleteEmptyExportDocumentOnlyDeletesConfirmedZeroByteFiles() {
        assertTrue(isDocumentStreamEmpty { ByteArrayInputStream(ByteArray(0)) })
        assertFalse(isDocumentStreamEmpty { ByteArrayInputStream(byteArrayOf(0)) })
        assertFalse(isDocumentStreamEmpty { ByteArrayInputStream("existing,csv".toByteArray()) })
        assertFalse(isDocumentStreamEmpty { null })
        assertFalse(isDocumentStreamEmpty { throw IOException("unreadable") })

        var deleteCalls = 0
        var fallbackCalls = 0
        assertFalse(
            deleteEmptyExportDocument(
                isEmptyDocument = { isDocumentStreamEmpty { ByteArrayInputStream("data".toByteArray()) } },
                deleteDocument = {
                    deleteCalls++
                    true
                },
                fallbackDelete = { fallbackCalls++ },
            ),
        )
        assertEquals(0, deleteCalls)
        assertEquals(0, fallbackCalls)

        assertFalse(
            deleteEmptyExportDocument(
                isEmptyDocument = { isDocumentStreamEmpty { null } },
                deleteDocument = {
                    deleteCalls++
                    true
                },
                fallbackDelete = { fallbackCalls++ },
            ),
        )
        assertEquals(0, deleteCalls)
        assertEquals(0, fallbackCalls)

        assertTrue(
            deleteEmptyExportDocument(
                isEmptyDocument = { isDocumentStreamEmpty { ByteArrayInputStream(ByteArray(0)) } },
                deleteDocument = {
                    deleteCalls++
                    false
                },
                fallbackDelete = { fallbackCalls++ },
            ),
        )
        assertEquals(1, deleteCalls)
        assertEquals(1, fallbackCalls)
    }
}
