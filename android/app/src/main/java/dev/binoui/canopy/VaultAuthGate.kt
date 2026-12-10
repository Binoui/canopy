package dev.binoui.canopy

import android.app.Activity
import android.app.KeyguardManager
import android.content.Intent
import android.os.Build
import android.os.SystemClock
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import java.util.UUID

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
    EditOrigin(
        title = "Verify your identity",
        subtitle = "Unlock to change this login's site",
    ),
    ImportCsv(
        title = "Verify your identity",
        subtitle = "Unlock to import saved passwords",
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

    fun cancel() {}
}

internal enum class VaultAuthPromptMode {
    Api26ConfirmCredential,
    Api28BiometricOrCredential,
    Api30StrongOrCredential,
}

internal fun vaultPromptMode(sdkInt: Int): VaultAuthPromptMode = when {
    sdkInt >= Build.VERSION_CODES.R -> VaultAuthPromptMode.Api30StrongOrCredential
    sdkInt >= Build.VERSION_CODES.P -> VaultAuthPromptMode.Api28BiometricOrCredential
    else -> VaultAuthPromptMode.Api26ConfirmCredential
}

internal sealed interface Api30AuthResolution {
    data class Ready(val authenticators: Int) : Api30AuthResolution
    data class Failed(val outcome: VaultAuthOutcome) : Api30AuthResolution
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

internal fun resolveApi30Authenticators(
    strongOrCredentialStatus: Int,
    deviceCredentialStatus: () -> Int,
    isDeviceSecure: Boolean,
): Api30AuthResolution {
    val strongOrCredential = BiometricManager.Authenticators.BIOMETRIC_STRONG or
        BiometricManager.Authenticators.DEVICE_CREDENTIAL
    if (strongOrCredentialStatus == BiometricManager.BIOMETRIC_SUCCESS) {
        return Api30AuthResolution.Ready(strongOrCredential)
    }
    val shouldTryCredentialOnly = strongOrCredentialStatus != BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED ||
        isDeviceSecure
    if (shouldTryCredentialOnly && deviceCredentialStatus() == BiometricManager.BIOMETRIC_SUCCESS) {
        return Api30AuthResolution.Ready(BiometricManager.Authenticators.DEVICE_CREDENTIAL)
    }
    val failure = mapApi30CanAuthenticate(strongOrCredentialStatus, isDeviceSecure)
        ?: VaultAuthOutcome.Error("Device authentication is currently unavailable.")
    return Api30AuthResolution.Failed(failure)
}

internal fun mapConfirmCredentialResult(resultCode: Int): VaultAuthOutcome = when (resultCode) {
    Activity.RESULT_OK -> VaultAuthOutcome.Authenticated
    Activity.RESULT_CANCELED -> VaultAuthOutcome.Cancelled
    else -> VaultAuthOutcome.Error("Authentication failed.")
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
        "Set up a screen lock in Android Settings to view, copy, import, or export passwords."
    is VaultAuthOutcome.Error ->
        outcome.message.ifBlank { "Authentication failed." }
}

internal fun editRequiresVaultAuth(
    originalOrigin: String,
    updatedOrigin: String,
    replacementPassword: String,
): Boolean = replacementPassword.isEmpty() && updatedOrigin.trim() != originalOrigin.trim()

internal class VaultAuthGate(
    private val authenticator: VaultAuthenticator,
    private val clockMs: () -> Long = SystemClock::elapsedRealtime,
    private val unlockWindowMs: Long = VAULT_UNLOCK_WINDOW_MS,
) {
    private var unlockedUntilMs: Long? = null
    private var inFlight = false
    private var sessionGeneration = 0L

    fun generation(): Long = sessionGeneration

    fun isUnlocked(): Boolean = unlockedUntilMs?.let { clockMs() < it } == true

    fun isAuthorized(expectedGeneration: Long): Boolean =
        expectedGeneration == sessionGeneration && isUnlocked()

    fun lock() {
        sessionGeneration++
        unlockedUntilMs = null
        inFlight = false
        authenticator.cancel()
    }

    fun onBackground() {
        // ConfirmDeviceCredential on API 26-29 backgrounds the activity while prompting.
        if (!inFlight) {
            lock()
        }
    }

    fun authorize(
        action: VaultAuthAction,
        requireFreshAuth: Boolean = false,
        onResult: (VaultAuthOutcome) -> Unit,
    ) {
        if (!requireFreshAuth && isUnlocked()) {
            onResult(VaultAuthOutcome.Authenticated)
            return
        }
        if (inFlight) {
            onResult(VaultAuthOutcome.Cancelled)
            return
        }
        if (requireFreshAuth) {
            unlockedUntilMs = null
        }
        inFlight = true
        val requestGeneration = sessionGeneration
        var completed = false
        authenticator.authenticate(action) { outcome ->
            if (completed || requestGeneration != sessionGeneration) {
                return@authenticate
            }
            completed = true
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
    private var activeCredentialLauncher: ActivityResultLauncher<Intent>? = null

    override fun cancel() {
        val launcher = activeCredentialLauncher ?: return
        activeCredentialLauncher = null
        runCatching { launcher.unregister() }
    }

    override fun authenticate(action: VaultAuthAction, onOutcome: (VaultAuthOutcome) -> Unit) {
        val activity = activityProvider()
        if (activity == null || activity.isFinishing || activity.isDestroyed) {
            onOutcome(VaultAuthOutcome.Error("Authentication is unavailable right now."))
            return
        }
        val keyguard = activity.getSystemService(KeyguardManager::class.java)
        val isDeviceSecure = keyguard?.isDeviceSecure == true

        var completed = false
        fun finish(outcome: VaultAuthOutcome) {
            if (completed) return
            completed = true
            onOutcome(outcome)
        }

        when (vaultPromptMode(Build.VERSION.SDK_INT)) {
            VaultAuthPromptMode.Api26ConfirmCredential -> {
                if (!isDeviceSecure) {
                    finish(VaultAuthOutcome.NoDeviceSecurity)
                    return
                }
                @Suppress("DEPRECATION")
                val intent = keyguard.createConfirmDeviceCredentialIntent(action.title, action.subtitle)
                if (intent == null) {
                    finish(VaultAuthOutcome.NoDeviceSecurity)
                    return
                }
                cancel()
                val requestKey = "canopy_vault_credential_${UUID.randomUUID()}"
                var launcher: ActivityResultLauncher<Intent>? = null
                val registered = activity.activityResultRegistry.register(
                    requestKey,
                    ActivityResultContracts.StartActivityForResult(),
                ) { result ->
                    if (activeCredentialLauncher === launcher) {
                        activeCredentialLauncher = null
                    }
                    launcher?.unregister()
                    launcher = null
                    finish(mapConfirmCredentialResult(result.resultCode))
                }
                launcher = registered
                activeCredentialLauncher = registered
                try {
                    registered.launch(intent)
                } catch (error: Exception) {
                    if (activeCredentialLauncher === launcher) {
                        activeCredentialLauncher = null
                    }
                    launcher?.unregister()
                    launcher = null
                    finish(VaultAuthOutcome.Error(error.message ?: "Authentication failed."))
                }
            }
            VaultAuthPromptMode.Api28BiometricOrCredential -> {
                if (!isDeviceSecure) {
                    finish(VaultAuthOutcome.NoDeviceSecurity)
                    return
                }
                @Suppress("DEPRECATION")
                val promptInfo = BiometricPrompt.PromptInfo.Builder()
                    .setTitle(action.title)
                    .setSubtitle(action.subtitle)
                    .setDeviceCredentialAllowed(true)
                    .build()
                launchBiometricPrompt(activity, promptInfo, ::finish)
            }
            VaultAuthPromptMode.Api30StrongOrCredential -> {
                val manager = BiometricManager.from(activity)
                val strongOrCredential = BiometricManager.Authenticators.BIOMETRIC_STRONG or
                    BiometricManager.Authenticators.DEVICE_CREDENTIAL
                val resolution = resolveApi30Authenticators(
                    strongOrCredentialStatus = manager.canAuthenticate(strongOrCredential),
                    deviceCredentialStatus = {
                        manager.canAuthenticate(BiometricManager.Authenticators.DEVICE_CREDENTIAL)
                    },
                    isDeviceSecure = isDeviceSecure,
                )
                when (resolution) {
                    is Api30AuthResolution.Failed -> finish(resolution.outcome)
                    is Api30AuthResolution.Ready -> {
                        val promptInfo = BiometricPrompt.PromptInfo.Builder()
                            .setTitle(action.title)
                            .setSubtitle(action.subtitle)
                            .setAllowedAuthenticators(resolution.authenticators)
                            .build()
                        launchBiometricPrompt(activity, promptInfo, ::finish)
                    }
                }
            }
        }
    }

    private fun launchBiometricPrompt(
        activity: FragmentActivity,
        promptInfo: BiometricPrompt.PromptInfo,
        finish: (VaultAuthOutcome) -> Unit,
    ) {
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
