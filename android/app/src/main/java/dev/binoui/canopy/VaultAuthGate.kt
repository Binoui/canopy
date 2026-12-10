package dev.binoui.canopy

import android.app.KeyguardManager
import android.os.Build
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity

internal const val VAULT_UNLOCK_WINDOW_MS = 30_000L

internal enum class VaultAuthAction(
    val title: String,
    val subtitle: String,
) {
    RevealPassword(
        title = "Verify your identity",
        subtitle = "Unlock to reveal this password",
    ),
    CopyPassword(
        title = "Verify your identity",
        subtitle = "Unlock to copy this password",
    ),
    ExportCsv(
        title = "Verify your identity",
        subtitle = "Unlock to export saved passwords",
    ),
}

internal sealed interface VaultAuthOutcome {
    data object Authenticated : VaultAuthOutcome
    data object Cancelled : VaultAuthOutcome
    data object NoDeviceSecurity : VaultAuthOutcome
    data class Error(val message: String) : VaultAuthOutcome
}

internal interface VaultAuthenticator {
    fun authenticate(
        action: VaultAuthAction,
        onOutcome: (VaultAuthOutcome) -> Unit,
    )
}

internal enum class VaultAuthPromptMode {
    Api30StrongOrCredential,
    LegacyDeviceCredential,
}

internal fun vaultPromptMode(sdkInt: Int): VaultAuthPromptMode =
    if (sdkInt >= Build.VERSION_CODES.R) {
        VaultAuthPromptMode.Api30StrongOrCredential
    } else {
        VaultAuthPromptMode.LegacyDeviceCredential
    }

internal fun mapApi30CanAuthenticate(status: Int, isDeviceSecure: Boolean): VaultAuthOutcome? = when (status) {
    BiometricManager.BIOMETRIC_SUCCESS -> null
    BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> VaultAuthOutcome.NoDeviceSecurity
    else -> if (!isDeviceSecure) {
        VaultAuthOutcome.NoDeviceSecurity
    } else {
        VaultAuthOutcome.Error("Device authentication is currently unavailable.")
    }
}

internal fun mapBiometricAuthError(errorCode: Int, message: CharSequence?): VaultAuthOutcome = when (errorCode) {
    BiometricPrompt.ERROR_USER_CANCELED,
    BiometricPrompt.ERROR_NEGATIVE_BUTTON,
    BiometricPrompt.ERROR_CANCELED,
    -> VaultAuthOutcome.Cancelled
    BiometricPrompt.ERROR_NO_DEVICE_CREDENTIAL,
    BiometricPrompt.ERROR_NO_BIOMETRICS,
    -> VaultAuthOutcome.NoDeviceSecurity
    else -> VaultAuthOutcome.Error(message?.toString().orEmpty().ifBlank { "Authentication failed." })
}

internal fun vaultAuthNotice(outcome: VaultAuthOutcome): String? = when (outcome) {
    VaultAuthOutcome.Authenticated,
    VaultAuthOutcome.Cancelled,
    -> null
    VaultAuthOutcome.NoDeviceSecurity ->
        "Set up a screen lock in Android Settings to view, copy, or export passwords."
    is VaultAuthOutcome.Error ->
        outcome.message.ifBlank { "Authentication failed." }
}

internal class VaultAuthGate(
    private val authenticator: VaultAuthenticator,
    private val clockMs: () -> Long = System::currentTimeMillis,
    private val unlockWindowMs: Long = VAULT_UNLOCK_WINDOW_MS,
) {
    private var unlockedUntilMs: Long? = null
    private var inFlight = false

    fun isUnlocked(): Boolean = unlockedUntilMs?.let { clockMs() < it } == true

    fun lock() {
        unlockedUntilMs = null
    }

    fun onBackground() {
        // ConfirmDeviceCredential on API 26-29 backgrounds the activity while prompting.
        if (!inFlight) {
            lock()
        }
    }

    fun authorize(action: VaultAuthAction, onResult: (VaultAuthOutcome) -> Unit) {
        if (isUnlocked()) {
            onResult(VaultAuthOutcome.Authenticated)
            return
        }
        if (inFlight) {
            onResult(VaultAuthOutcome.Cancelled)
            return
        }
        inFlight = true
        authenticator.authenticate(action) { outcome ->
            inFlight = false
            if (outcome is VaultAuthOutcome.Authenticated) {
                unlockedUntilMs = clockMs() + unlockWindowMs
            } else {
                unlockedUntilMs = null
            }
            onResult(outcome)
        }
    }
}

internal class AndroidVaultAuthenticator(
    private val activityProvider: () -> FragmentActivity?,
) : VaultAuthenticator {
    override fun authenticate(action: VaultAuthAction, onOutcome: (VaultAuthOutcome) -> Unit) {
        val activity = activityProvider()
        if (activity == null || activity.isFinishing || activity.isDestroyed) {
            onOutcome(VaultAuthOutcome.Error("Authentication is unavailable right now."))
            return
        }
        val keyguard = activity.getSystemService(KeyguardManager::class.java)
        val isDeviceSecure = keyguard?.isDeviceSecure == true

        val promptInfo = when (vaultPromptMode(Build.VERSION.SDK_INT)) {
            VaultAuthPromptMode.Api30StrongOrCredential -> {
                val authenticators = BiometricManager.Authenticators.BIOMETRIC_STRONG or
                    BiometricManager.Authenticators.DEVICE_CREDENTIAL
                val status = BiometricManager.from(activity).canAuthenticate(authenticators)
                mapApi30CanAuthenticate(status, isDeviceSecure)?.let { failure ->
                    onOutcome(failure)
                    return
                }
                BiometricPrompt.PromptInfo.Builder()
                    .setTitle(action.title)
                    .setSubtitle(action.subtitle)
                    .setAllowedAuthenticators(authenticators)
                    .build()
            }
            VaultAuthPromptMode.LegacyDeviceCredential -> {
                if (!isDeviceSecure) {
                    onOutcome(VaultAuthOutcome.NoDeviceSecurity)
                    return
                }
                @Suppress("DEPRECATION")
                BiometricPrompt.PromptInfo.Builder()
                    .setTitle(action.title)
                    .setSubtitle(action.subtitle)
                    .setDeviceCredentialAllowed(true)
                    .build()
            }
        }

        var completed = false
        fun finish(outcome: VaultAuthOutcome) {
            if (completed) return
            completed = true
            onOutcome(outcome)
        }

        try {
            val prompt = BiometricPrompt(
                activity,
                ContextCompat.getMainExecutor(activity),
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        finish(VaultAuthOutcome.Authenticated)
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        finish(mapBiometricAuthError(errorCode, errString))
                    }
                },
            )
            prompt.authenticate(promptInfo)
        } catch (error: Exception) {
            finish(VaultAuthOutcome.Error(error.message ?: "Authentication failed."))
        }
    }
}
