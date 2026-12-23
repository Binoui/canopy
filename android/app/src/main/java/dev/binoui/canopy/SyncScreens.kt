package dev.binoui.canopy

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import uniffi.canopy_android.BrowserException
import uniffi.canopy_android.ElsewhereGroup
import uniffi.canopy_android.ElsewhereTree
import uniffi.canopy_android.NamedSession
import uniffi.canopy_android.PageId
import uniffi.canopy_android.SyncCodeAction
import uniffi.canopy_android.SyncCodePreview
import uniffi.canopy_android.SyncDevice
import uniffi.canopy_android.SyncDeviceKind
import uniffi.canopy_android.SyncNotice
import uniffi.canopy_android.SyncPasswordReason
import uniffi.canopy_android.SyncRequest
import uniffi.canopy_android.SyncState
import uniffi.canopy_android.SyncStatus
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.generateSyncCode

internal fun syncStateLabel(state: SyncState): String = when (state) {
    SyncState.Off -> "Off"
    SyncState.Working -> "Syncing…"
    is SyncState.UpToDate -> "Up to date"
    is SyncState.Offline ->
        if (state.pending > 0u) "Offline · ${state.pending} pending" else "Offline"
    is SyncState.NeedsPassword -> "Unlock required"
    is SyncState.Reconnect -> "Reconnect this device"
    SyncState.NeedsUpdate -> "Update Canopy to continue syncing"
    is SyncState.ClockAhead -> "Clock ahead on ${state.deviceName}"
    SyncState.Removed -> "Removed from sync"
    is SyncState.Failed -> "Sync error"
}

internal fun syncSummaryLine(status: SyncStatus): String {
    val identity = status.account?.let { it.email ?: it.host }
    return when (val state = status.state) {
        SyncState.Off -> "Not signed in"
        SyncState.Working ->
            if (identity != null) "Syncing… · $identity" else "Connecting…"
        is SyncState.UpToDate ->
            if (identity != null) "Up to date · $identity" else "Up to date"
        is SyncState.Offline -> {
            val base = syncStateLabel(state)
            if (identity != null) "$base · $identity" else base
        }
        is SyncState.Reconnect -> "Reconnect this device"
        is SyncState.NeedsPassword -> when (state.reason) {
            SyncPasswordReason.COPIED_PROFILE -> "Sign in as a new device"
            else -> "Unlock required"
        }
        SyncState.NeedsUpdate -> "Update required"
        is SyncState.ClockAhead -> "Clock ahead on ${state.deviceName}"
        SyncState.Removed -> "Removed from sync"
        is SyncState.Failed -> state.message.ifBlank { "Sync error" }
    }
}

internal sealed interface SyncAuthMode {
    enum class Code : SyncAuthMode { Create, Join }
    enum class Email : SyncAuthMode { SignIn, SignUp, Recover, ResetAccount }
}

internal sealed interface SyncDialog {
    data class RenameDevice(val currentName: String) : SyncDialog
    data class RemoveDevice(val device: SyncDevice) : SyncDialog
    data class Code(val action: SyncCodeAction) : SyncDialog
    data object ChangePassword : SyncDialog
    data object MakeRecoveryKey : SyncDialog
}

internal sealed interface SyncFormValidation<out T> {
    data class Valid<T>(val request: T) : SyncFormValidation<T>
    data class Invalid(val message: String) : SyncFormValidation<Nothing>
}

internal fun syncWindowNeedsFlagSecure(
    status: SyncStatus,
    authMode: SyncAuthMode,
    signedIn: Boolean = false,
    dialog: SyncDialog? = null,
): Boolean {
    if (dialog is SyncDialog.Code || status.notice is SyncNotice.RecoveryKey) return true
    if (signedIn) return false
    return status.state is SyncState.Reconnect ||
        authMode is SyncAuthMode.Code ||
        authMode == SyncAuthMode.Email.Recover ||
        authMode == SyncAuthMode.Email.ResetAccount ||
        (status.state is SyncState.NeedsPassword && status.account?.email == null)
}

internal fun createSyncRequest(
    server: String,
    code: String,
    invite: String,
    saved: Boolean,
): SyncRequest.CreateWithCode? {
    if (!saved) return null
    return SyncRequest.CreateWithCode(server.trim(), code, invite.trim().ifEmpty { null })
}

internal fun describePasswordReason(reason: SyncPasswordReason): String = when (reason) {
    SyncPasswordReason.ACCOUNT_RESET ->
        "This sync account was reset. Enter the new password to resume sync, or recover with a recovery key."
    SyncPasswordReason.KEYRING_UNAVAILABLE ->
        "Android Keystore is unavailable. Enter your password to unlock sync."
    SyncPasswordReason.PASSWORD_CHANGED ->
        "Your sync password was changed on another device. Enter the new password to unlock sync, or recover with a recovery key."
    SyncPasswordReason.COPIED_PROFILE ->
        "Enter your password to unlock sync."
}

internal fun validateRenameDevice(name: String): SyncFormValidation<SyncRequest.RenameDevice> {
    val trimmed = name.trim()
    if (trimmed.isEmpty()) {
        return SyncFormValidation.Invalid("Enter a device name.")
    }
    return SyncFormValidation.Valid(SyncRequest.RenameDevice(trimmed))
}

internal fun validateChangePassword(
    current: String,
    newPassword: String,
    confirm: String,
): SyncFormValidation<SyncRequest.ChangePassword> = when {
    current.isEmpty() -> SyncFormValidation.Invalid("Enter your current password.")
    newPassword.isEmpty() -> SyncFormValidation.Invalid("Enter a new password.")
    newPassword != confirm -> SyncFormValidation.Invalid("New passwords do not match.")
    else -> SyncFormValidation.Valid(
        SyncRequest.ChangePassword(
            current = current,
            newPassword = newPassword,
        ),
    )
}

internal fun validateMakeRecoveryKey(password: String): SyncFormValidation<SyncRequest.MakeRecoveryKey> =
    if (password.isEmpty()) {
        SyncFormValidation.Invalid("Enter your current password.")
    } else {
        SyncFormValidation.Valid(SyncRequest.MakeRecoveryKey(password = password))
    }

private fun isValidServerUrl(server: String): Boolean {
    val lower = server.lowercase()
    val rest = when {
        lower.startsWith("https://") -> server.substring(8)
        lower.startsWith("http://") -> server.substring(7)
        else -> return false
    }
    return rest.isNotBlank() && !rest.startsWith("/")
}

internal fun validateRecover(
    server: String,
    email: String,
    recoveryKey: String,
    newPassword: String,
    confirm: String,
): SyncFormValidation<SyncRequest.Recover> {
    val trimmedServer = server.trim()
    val trimmedEmail = email.trim()
    val trimmedKey = recoveryKey.trim()
    return when {
        trimmedServer.isEmpty() -> SyncFormValidation.Invalid("Enter a server URL.")
        !isValidServerUrl(trimmedServer) -> SyncFormValidation.Invalid("Server URL must start with https:// or http://.")
        trimmedEmail.isEmpty() -> SyncFormValidation.Invalid("Enter an email address.")
        trimmedKey.isEmpty() -> SyncFormValidation.Invalid("Enter your recovery key.")
        newPassword.isEmpty() -> SyncFormValidation.Invalid("Enter a new password.")
        newPassword != confirm -> SyncFormValidation.Invalid("New passwords do not match.")
        else -> SyncFormValidation.Valid(
            SyncRequest.Recover(
                server = trimmedServer,
                email = trimmedEmail,
                recoveryKey = trimmedKey,
                newPassword = newPassword,
            ),
        )
    }
}

internal fun validateResetAccount(
    server: String,
    email: String,
    code: String,
    newPassword: String,
    confirm: String,
): SyncFormValidation<SyncRequest.ResetAccount> {
    val trimmedServer = server.trim()
    val trimmedEmail = email.trim()
    val trimmedCode = code.trim()
    return when {
        trimmedServer.isEmpty() -> SyncFormValidation.Invalid("Enter a server URL.")
        !isValidServerUrl(trimmedServer) -> SyncFormValidation.Invalid("Server URL must start with https:// or http://.")
        trimmedEmail.isEmpty() -> SyncFormValidation.Invalid("Enter an email address.")
        trimmedCode.isEmpty() -> SyncFormValidation.Invalid("Enter the reset code.")
        newPassword.isEmpty() -> SyncFormValidation.Invalid("Enter a new password.")
        newPassword != confirm -> SyncFormValidation.Invalid("New passwords do not match.")
        else -> SyncFormValidation.Valid(
            SyncRequest.ResetAccount(
                server = trimmedServer,
                email = trimmedEmail,
                code = trimmedCode,
                newPassword = newPassword,
            ),
        )
    }
}

internal data class SyncNoticeDisplay(
    val text: String,
    val dismissible: Boolean,
)

internal fun describeSyncNotice(notice: SyncNotice, codeAccount: Boolean = false): SyncNoticeDisplay = when (notice) {
    SyncNotice.SignedOut -> SyncNoticeDisplay(
        text = "Signed out of sync. Your local trees are kept.",
        dismissible = false,
    )
    SyncNotice.SignedOutLocally -> SyncNoticeDisplay(
        text = "Signed out on this device. The server still lists it until your next sign-in. Your local trees are kept.",
        dismissible = false,
    )
    is SyncNotice.CredentialsNotSaved -> SyncNoticeDisplay(
        text = "Could not save the sync sign-in to Android Keystore (${notice.reason}). Sync continues until Canopy closes. You’ll need to unlock sync after a restart.",
        dismissible = true,
    )
    is SyncNotice.NewDevice -> SyncNoticeDisplay(
        text = "This copy of Canopy now syncs as a new device.",
        dismissible = false,
    )
    SyncNotice.PasswordChanged -> SyncNoticeDisplay(
        text = if (codeAccount) "Sync code changed. Use the new code on your other devices." else "Sync password changed.",
        dismissible = true,
    )
    is SyncNotice.RecoveryKey -> SyncNoticeDisplay(
        text = "Save your recovery key now. It will not be shown again.",
        dismissible = true,
    )
    is SyncNotice.ClockSkew -> SyncNoticeDisplay(
        text = "${notice.deviceName}’s clock is ahead of this device.",
        dismissible = false,
    )
    is SyncNotice.MoveUndone -> {
        val text = if (notice.otherDeviceName != null) {
            "A conflicting move from ${notice.otherDeviceName} was placed in History."
        } else {
            "A conflicting move was placed in History."
        }
        SyncNoticeDisplay(text = text, dismissible = false)
    }
}

internal fun formatSyncBytes(bytes: Long): String {
    if (bytes < 1024L) return "$bytes B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return String.format(java.util.Locale.US, "%.1f KB", kb)
    val mb = kb / 1024.0
    if (mb < 1024.0) return String.format(java.util.Locale.US, "%.1f MB", mb)
    val gb = mb / 1024.0
    return String.format(java.util.Locale.US, "%.2f GB", gb)
}

internal fun formatRelativeTime(atMs: Long, nowMs: Long = System.currentTimeMillis()): String {
    val diffMs = (nowMs - atMs).coerceAtLeast(0L)
    val mins = diffMs / 60_000L
    return when {
        mins < 1L -> "just now"
        mins < 60L -> "${mins}m ago"
        mins < 24L * 60L -> "${mins / 60L}h ago"
        else -> "${mins / (24L * 60L)}d ago"
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SyncSheet(
    status: SyncStatus,
    requestError: String?,
    server: String,
    email: String,
    authMode: SyncAuthMode,
    onServerChange: (String) -> Unit,
    onEmailChange: (String) -> Unit,
    onModeChange: (SyncAuthMode) -> Unit,
    onBack: () -> Unit,
    dismiss: () -> Unit,
    onRequest: (SyncRequest) -> Unit,
    previewCode: suspend (SyncCodeAction, String) -> SyncCodePreview,
    onCopySecret: (String) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var password by remember(authMode) { mutableStateOf("") }
    var confirmPassword by remember(authMode) { mutableStateOf("") }
    var invite by remember(authMode) { mutableStateOf("") }
    var recoveryKey by remember(authMode) { mutableStateOf("") }
    var resetCode by remember(authMode) { mutableStateOf("") }
    var formError by remember { mutableStateOf<String?>(null) }
    var recoverFromUnlock by remember { mutableStateOf(false) }

    val state = status.state
    val account = status.account
    val signedInAccount = account?.takeIf {
        state !is SyncState.Off &&
            state !is SyncState.Removed &&
            state !is SyncState.NeedsPassword
    }
    val working = state is SyncState.Working
    var activeDialog by remember(account?.thisDevice, signedInAccount != null, authMode) {
        mutableStateOf<SyncDialog?>(null)
    }
    val scan = { activeDialog = SyncDialog.Code(SyncCodeAction.SCAN) }

    LaunchedEffect(signedInAccount != null) {
        if (signedInAccount != null) {
            recoverFromUnlock = false
            formError = null
        }
    }

    LaunchedEffect(state is SyncState.NeedsPassword, account != null) {
        if (state !is SyncState.NeedsPassword || account == null) {
            recoverFromUnlock = false
        }
    }

    LaunchedEffect(authMode) {
        formError = null
    }

    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        ScopedFlagSecure(
            active = syncWindowNeedsFlagSecure(
                status = status,
                authMode = authMode,
                signedIn = signedInAccount != null,
                dialog = activeDialog,
            ),
        )

        Column(
            Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .imePadding()
                .padding(start = 16.dp, end = 16.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(
                    onClick = onBack,
                    modifier = Modifier.heightIn(min = 48.dp),
                    contentPadding = PaddingValues(horizontal = 8.dp),
                ) {
                    Text("← Settings")
                }
                Text(
                    "Sync",
                    style = MaterialTheme.typography.titleLarge,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
            }

            requestError?.let { SyncErrorBanner(it) }

            status.notice?.let { notice ->
                when (notice) {
                    is SyncNotice.RecoveryKey -> SyncSecretCard(
                        title = "Save your recovery key",
                        description = "Store this key somewhere safe. It will not be shown again after you dismiss it.",
                        secret = notice.key,
                        copyLabel = "Copy key",
                        actionLabel = "I saved it",
                        onCopy = { onCopySecret(notice.key) },
                        onAction = { onRequest(SyncRequest.DismissNotice) },
                    )
                    else -> {
                        val display = describeSyncNotice(notice, account != null && account.email == null)
                        Surface(
                            modifier = Modifier.fillMaxWidth(),
                            color = colors.primaryContainer,
                            contentColor = colors.onPrimaryContainer,
                            shape = RoundedCornerShape(14.dp),
                        ) {
                            Row(
                                Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    display.text,
                                    Modifier.weight(1f),
                                    style = MaterialTheme.typography.bodySmall,
                                )
                                if (display.dismissible) {
                                    TextButton(
                                        onClick = { onRequest(SyncRequest.DismissNotice) },
                                        modifier = Modifier.heightIn(min = 48.dp),
                                    ) {
                                        Text("Dismiss")
                                    }
                                }
                            }
                        }
                    }
                }
            }

            when {
                signedInAccount != null -> {
                    Surface(
                        modifier = Modifier.fillMaxWidth(),
                        color = colors.surfaceContainerLow,
                        shape = RoundedCornerShape(16.dp),
                    ) {
                        Column(
                            Modifier.fillMaxWidth().padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Text(
                                signedInAccount.email ?: "Sync code",
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.Medium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val destination = if (signedInAccount.email == null) signedInAccount.server else signedInAccount.host
                            Text(
                                "${syncStateLabel(state)} · $destination",
                                style = MaterialTheme.typography.bodySmall,
                                color = colors.onSurfaceVariant,
                            )
                            if (signedInAccount.quotaBytes > 0uL) {
                                val used = signedInAccount.usedBytes.toLong()
                                val quota = signedInAccount.quotaBytes.toLong().coerceAtLeast(1L)
                                val ratio = (used.toFloat() / quota.toFloat()).coerceIn(0f, 1f)
                                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    LinearProgressIndicator(
                                        progress = { ratio },
                                        modifier = Modifier.fillMaxWidth().height(5.dp),
                                    )
                                    Text(
                                        "${formatSyncBytes(used)} of ${formatSyncBytes(quota)} used",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = colors.onSurfaceVariant,
                                    )
                                }
                            }
                            if (signedInAccount.email != null) {
                                Text(
                                    if (signedInAccount.hasRecoveryKey) "Recovery key set" else "No recovery key set",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = if (signedInAccount.hasRecoveryKey) colors.primary else colors.onSurfaceVariant,
                                )
                            }
                        }
                    }

                    if (state is SyncState.Failed && state.message.isNotBlank()) {
                        SyncErrorBanner(state.message)
                    }

                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            onClick = { onRequest(SyncRequest.SyncNow) },
                            enabled = !working,
                            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                        ) {
                            Text("Sync now")
                        }
                        OutlinedButton(
                            onClick = { onRequest(SyncRequest.SignOut) },
                            enabled = !working,
                            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                        ) {
                            Text("Sign out")
                        }
                    }

                    OutlinedButton(
                        onClick = { activeDialog = SyncDialog.Code(SyncCodeAction.SHOW_QR) },
                        enabled = !working,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Show pairing QR code")
                    }

                    if (signedInAccount.email != null) {
                        HorizontalDivider(Modifier.padding(vertical = 2.dp))
                        Text(
                            "Account security",
                            style = MaterialTheme.typography.titleSmall,
                            color = colors.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 4.dp),
                        )
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedButton(
                                onClick = { activeDialog = SyncDialog.ChangePassword },
                                enabled = !working,
                                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                            ) {
                                Text("Change password")
                            }
                            OutlinedButton(
                                onClick = { activeDialog = SyncDialog.MakeRecoveryKey },
                                enabled = !working,
                                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                            ) {
                                Text(
                                    if (signedInAccount.hasRecoveryKey) {
                                        "Regenerate recovery key"
                                    } else {
                                        "Create recovery key"
                                    },
                                )
                            }
                        }
                    } else {
                        OutlinedButton(
                            onClick = {
                                if (status.notice == SyncNotice.PasswordChanged) onRequest(SyncRequest.DismissNotice)
                                activeDialog = SyncDialog.Code(SyncCodeAction.REPLACE)
                            },
                            enabled = !working,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("Replace sync code")
                        }
                    }

                    HorizontalDivider(Modifier.padding(vertical = 2.dp))
                    Text(
                        "Devices",
                        style = MaterialTheme.typography.titleSmall,
                        color = colors.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 4.dp),
                    )
                    val activeDevices = signedInAccount.devices.filter { !it.retired }
                    val retiredDevices = signedInAccount.devices.filter { it.retired }
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        activeDevices.forEach { device ->
                            SyncDeviceRow(
                                device = device,
                                enabled = !working,
                                onRename = if (device.current) {
                                    { activeDialog = SyncDialog.RenameDevice(device.name) }
                                } else null,
                                onRemove = if (!device.current) {
                                    { activeDialog = SyncDialog.RemoveDevice(device) }
                                } else null,
                            )
                        }
                        retiredDevices.forEach { device ->
                            SyncDeviceRow(
                                device = device,
                                enabled = false,
                                onRename = null,
                                onRemove = null,
                            )
                        }
                    }
                }

                state is SyncState.Reconnect -> {
                    val email = state.email
                    var secret by remember(state.server, email) { mutableStateOf("") }
                    Text("Reconnect to " + (email?.let { "$it · " } ?: "") + state.server)
                    state.error?.let { SyncErrorBanner(it) }
                    if (email == null) ScanSyncButton(scan)
                    val reconnect = {
                        if (secret.isNotBlank()) {
                            onRequest(
                                if (email == null) SyncRequest.JoinWithCode(state.server, secret)
                                else SyncRequest.SignIn(state.server, email, secret),
                            )
                        }
                    }
                    SyncSecretField(
                        label = if (email == null) "Sync code" else "Password",
                        value = secret,
                        onChange = { secret = it },
                        onDone = reconnect,
                    )
                    Button(onClick = reconnect, enabled = secret.isNotBlank(), modifier = Modifier.fillMaxWidth()) {
                        Text("Reconnect")
                    }
                }

                state is SyncState.NeedsPassword &&
                    account != null &&
                    state.reason != SyncPasswordReason.COPIED_PROFILE &&
                    !recoverFromUnlock -> {
                    var unlockSecret by remember(account.server, account.email) { mutableStateOf("") }
                    val accountEmail = account.email
                    Text(
                        if (accountEmail == null) account.server else "$accountEmail · ${account.host}",
                        style = MaterialTheme.typography.titleSmall,
                        modifier = Modifier.padding(horizontal = 4.dp),
                    )
                    Text(
                        when {
                            accountEmail != null -> describePasswordReason(state.reason)
                            state.reason == SyncPasswordReason.PASSWORD_CHANGED ->
                                "Your sync code changed. Enter or scan the new code to unlock sync."
                            else -> "Enter or scan your sync code to unlock sync."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 4.dp),
                    )
                    if (accountEmail == null) ScanSyncButton(scan)
                    val submitUnlock = {
                        if (unlockSecret.isNotEmpty()) {
                            onRequest(
                                if (accountEmail == null) SyncRequest.UnlockWithCode(unlockSecret)
                                else SyncRequest.Unlock(unlockSecret),
                            )
                        }
                    }
                    SyncSecretField(
                        label = if (accountEmail == null) "Sync code" else "Password",
                        value = unlockSecret,
                        onChange = { unlockSecret = it },
                        onDone = submitUnlock,
                    )
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Button(
                            onClick = submitUnlock,
                            enabled = unlockSecret.isNotEmpty(),
                            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                        ) {
                            Text("Unlock")
                        }
                        OutlinedButton(
                            onClick = { onRequest(SyncRequest.SignOut) },
                            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                        ) {
                            Text("Sign out")
                        }
                    }
                    if (accountEmail != null) {
                        TextButton(
                            onClick = {
                                onServerChange(account.server)
                                onEmailChange(accountEmail)
                                onModeChange(SyncAuthMode.Email.Recover)
                                password = ""
                                confirmPassword = ""
                                recoveryKey = ""
                                formError = null
                                recoverFromUnlock = true
                            },
                            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                        ) {
                            Text("Recover with recovery key")
                        }
                    }
                }

                else -> {
                    val showingRecoverFromUnlock = recoverFromUnlock && state is SyncState.NeedsPassword && account != null
                    if (showingRecoverFromUnlock) {
                        TextButton(
                            onClick = {
                                recoverFromUnlock = false
                                formError = null
                            },
                            modifier = Modifier.heightIn(min = 48.dp),
                            contentPadding = PaddingValues(horizontal = 4.dp),
                        ) {
                            Text("← Back to unlock")
                        }
                    } else if (state is SyncState.NeedsPassword && state.reason == SyncPasswordReason.COPIED_PROFILE) {
                        Surface(
                            modifier = Modifier.fillMaxWidth(),
                            color = colors.primaryContainer,
                            contentColor = colors.onPrimaryContainer,
                            shape = RoundedCornerShape(14.dp),
                        ) {
                            Text(
                                "This copy of Canopy needs to sign in as a new device.",
                                Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                    } else if (state is SyncState.Removed) {
                        SyncErrorBanner("This device was removed from sync. Your local trees are kept.")
                    } else if (state is SyncState.Failed && state.message.isNotBlank()) {
                        SyncErrorBanner(state.message)
                    } else if (working) {
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 4.dp),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                            Text("Connecting…", style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
                        }
                    }

                    val emailMode = when (authMode) {
                        is SyncAuthMode.Code -> {
                            SyncCodeForm(
                                authMode, server, working, onServerChange, onModeChange, onRequest, onCopySecret, scan,
                            )
                            return@Column
                        }
                        is SyncAuthMode.Email -> authMode
                    }
                    if (!showingRecoverFromUnlock) {
                        TextButton(onClick = { onModeChange(SyncAuthMode.Code.Join) }, enabled = !working) {
                            Text("Use a sync code instead")
                        }
                    }
                    if (emailMode != SyncAuthMode.Email.ResetAccount && !showingRecoverFromUnlock) {
                        val tabs = listOf(
                            SyncAuthMode.Email.SignIn to "Sign in",
                            SyncAuthMode.Email.SignUp to "Sign up",
                            SyncAuthMode.Email.Recover to "Recover",
                        )
                        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                            tabs.forEachIndexed { index, (mode, label) ->
                                SegmentedButton(
                                    selected = emailMode == mode,
                                    onClick = { onModeChange(mode) },
                                    shape = SegmentedButtonDefaults.itemShape(index = index, count = tabs.size),
                                    label = { Text(label, maxLines = 1, softWrap = false) },
                                )
                            }
                        }
                    } else if (emailMode == SyncAuthMode.Email.ResetAccount) {
                        TextButton(
                            onClick = { onModeChange(SyncAuthMode.Email.Recover) },
                            modifier = Modifier.heightIn(min = 48.dp),
                            contentPadding = PaddingValues(horizontal = 4.dp),
                        ) {
                            Text("← Back to recovery")
                        }
                        Surface(
                            modifier = Modifier.fillMaxWidth(),
                            color = colors.errorContainer,
                            contentColor = colors.onErrorContainer,
                            shape = RoundedCornerShape(14.dp),
                        ) {
                            Text(
                                "Account reset erases synced server data and starts fresh with a new password. Use an administrator reset code.",
                                Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                    }

                    val submitAuth = {
                        when (emailMode) {
                            SyncAuthMode.Email.SignIn -> {
                                if (server.isNotBlank() && email.isNotBlank() && password.isNotEmpty() && !working) {
                                    val secret = password
                                    password = ""
                                    formError = null
                                    onRequest(
                                        SyncRequest.SignIn(
                                            server = server.trim(),
                                            email = email.trim(),
                                            password = secret,
                                        ),
                                    )
                                }
                            }
                            SyncAuthMode.Email.SignUp -> {
                                if (server.isNotBlank() && email.isNotBlank() && password.isNotEmpty() && !working) {
                                    val secret = password
                                    val trimmedInvite = invite.trim().ifEmpty { null }
                                    password = ""
                                    invite = ""
                                    formError = null
                                    onRequest(
                                        SyncRequest.SignUp(
                                            server = server.trim(),
                                            email = email.trim(),
                                            password = secret,
                                            invite = trimmedInvite,
                                        ),
                                    )
                                }
                            }
                            SyncAuthMode.Email.Recover -> {
                                if (!working) {
                                    when (
                                        val result = validateRecover(
                                            server = server,
                                            email = email,
                                            recoveryKey = recoveryKey,
                                            newPassword = password,
                                            confirm = confirmPassword,
                                        )
                                    ) {
                                        is SyncFormValidation.Invalid -> formError = result.message
                                        is SyncFormValidation.Valid -> {
                                            password = ""
                                            confirmPassword = ""
                                            recoveryKey = ""
                                            formError = null
                                            onRequest(result.request)
                                        }
                                    }
                                }
                            }
                            SyncAuthMode.Email.ResetAccount -> {
                                if (!working) {
                                    when (
                                        val result = validateResetAccount(
                                            server = server,
                                            email = email,
                                            code = resetCode,
                                            newPassword = password,
                                            confirm = confirmPassword,
                                        )
                                    ) {
                                        is SyncFormValidation.Invalid -> formError = result.message
                                        is SyncFormValidation.Valid -> {
                                            password = ""
                                            confirmPassword = ""
                                            resetCode = ""
                                            formError = null
                                            onRequest(result.request)
                                        }
                                    }
                                }
                            }
                        }
                    }

                    SyncServerField(server, enabled = !working) {
                        onServerChange(it)
                        formError = null
                    }
                    OutlinedTextField(
                        value = email,
                        onValueChange = {
                            onEmailChange(it)
                            formError = null
                        },
                        modifier = Modifier.fillMaxWidth(),
                        label = { Text("Email") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(
                            autoCorrectEnabled = false,
                            keyboardType = KeyboardType.Email,
                            imeAction = ImeAction.Next,
                        ),
                        shape = RoundedCornerShape(14.dp),
                    )

                    if (emailMode == SyncAuthMode.Email.Recover) {
                        OutlinedTextField(
                            value = recoveryKey,
                            onValueChange = {
                                recoveryKey = it
                                formError = null
                            },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text("Recovery key") },
                            placeholder = { Text("XXXX-XXXX-…") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(
                                autoCorrectEnabled = false,
                                keyboardType = KeyboardType.Password,
                                imeAction = ImeAction.Next,
                            ),
                            shape = RoundedCornerShape(14.dp),
                        )
                    } else if (emailMode == SyncAuthMode.Email.ResetAccount) {
                        OutlinedTextField(
                            value = resetCode,
                            onValueChange = {
                                resetCode = it
                                formError = null
                            },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text("Reset code") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(
                                autoCorrectEnabled = false,
                                keyboardType = KeyboardType.Password,
                                imeAction = ImeAction.Next,
                            ),
                            shape = RoundedCornerShape(14.dp),
                        )
                    }

                    val isNewPasswordFlow = emailMode == SyncAuthMode.Email.Recover || emailMode == SyncAuthMode.Email.ResetAccount
                    OutlinedTextField(
                        value = password,
                        onValueChange = {
                            password = it
                            formError = null
                        },
                        modifier = Modifier.fillMaxWidth(),
                        label = { Text(if (isNewPasswordFlow) "New password" else "Password") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(
                            autoCorrectEnabled = false,
                            keyboardType = KeyboardType.Password,
                            imeAction = if (emailMode == SyncAuthMode.Email.SignIn) ImeAction.Done else ImeAction.Next,
                        ),
                        keyboardActions = KeyboardActions(onDone = { submitAuth() }),
                        shape = RoundedCornerShape(14.dp),
                    )

                    if (isNewPasswordFlow) {
                        OutlinedTextField(
                            value = confirmPassword,
                            onValueChange = {
                                confirmPassword = it
                                formError = null
                            },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text("Confirm new password") },
                            singleLine = true,
                            visualTransformation = PasswordVisualTransformation(),
                            keyboardOptions = KeyboardOptions(
                                autoCorrectEnabled = false,
                                keyboardType = KeyboardType.Password,
                                imeAction = ImeAction.Done,
                            ),
                            keyboardActions = KeyboardActions(onDone = { submitAuth() }),
                            shape = RoundedCornerShape(14.dp),
                        )
                    } else if (emailMode == SyncAuthMode.Email.SignUp) {
                        OutlinedTextField(
                            value = invite,
                            onValueChange = { invite = it },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text("Invite code (optional)") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(
                                autoCorrectEnabled = false,
                                imeAction = ImeAction.Done,
                            ),
                            keyboardActions = KeyboardActions(onDone = { submitAuth() }),
                            shape = RoundedCornerShape(14.dp),
                        )
                    }

                    formError?.let { message ->
                        SyncErrorBanner(message)
                    }

                    val canSubmit = !working && when (emailMode) {
                        SyncAuthMode.Email.SignIn, SyncAuthMode.Email.SignUp ->
                            server.isNotBlank() && email.isNotBlank() && password.isNotEmpty()
                        SyncAuthMode.Email.Recover ->
                            server.isNotBlank() && email.isNotBlank() && recoveryKey.isNotBlank() &&
                                password.isNotEmpty() && confirmPassword.isNotEmpty()
                        SyncAuthMode.Email.ResetAccount ->
                            server.isNotBlank() && email.isNotBlank() && resetCode.isNotBlank() &&
                                password.isNotEmpty() && confirmPassword.isNotEmpty()
                    }
                    val submitLabel = when (emailMode) {
                        SyncAuthMode.Email.SignIn -> "Sign in"
                        SyncAuthMode.Email.SignUp -> "Sign up"
                        SyncAuthMode.Email.Recover -> "Recover account"
                        SyncAuthMode.Email.ResetAccount -> "Reset account"
                    }
                    Button(
                        onClick = submitAuth,
                        enabled = canSubmit,
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                    ) {
                        Text(submitLabel)
                    }

                    if (emailMode == SyncAuthMode.Email.Recover) {
                        TextButton(
                            onClick = { onModeChange(SyncAuthMode.Email.ResetAccount) },
                            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                        ) {
                            Text("Reset account with admin code")
                        }
                    }
                }
            }
        }
    }

    when (val dialog = activeDialog) {
        is SyncDialog.Code -> SyncCodeDialog(
            action = dialog.action,
            status = status,
            requestError = requestError,
            previewCode = previewCode,
            onRequest = onRequest,
            onCopySecret = onCopySecret,
            onDismiss = { activeDialog = null },
        )
        is SyncDialog.RenameDevice -> RenameDeviceDialog(
            initialName = dialog.currentName,
            onDismiss = { activeDialog = null },
            onSubmit = { request ->
                activeDialog = null
                onRequest(request)
            },
        )
        is SyncDialog.RemoveDevice -> RemoveDeviceDialog(
            device = dialog.device,
            onDismiss = { activeDialog = null },
            onConfirm = {
                activeDialog = null
                onRequest(SyncRequest.RemoveDevice(dialog.device.id))
            },
        )
        SyncDialog.ChangePassword -> ChangePasswordDialog(
            onDismiss = { activeDialog = null },
            onSubmit = { request ->
                activeDialog = null
                onRequest(request)
            },
        )
        SyncDialog.MakeRecoveryKey -> MakeRecoveryKeyDialog(
            hasExistingKey = signedInAccount?.hasRecoveryKey == true,
            onDismiss = { activeDialog = null },
            onSubmit = { request ->
                activeDialog = null
                onRequest(request)
            },
        )
        null -> Unit
    }
}

@Composable
private fun ScanSyncButton(onClick: () -> Unit, enabled: Boolean = true) {
    OutlinedButton(onClick = onClick, enabled = enabled, modifier = Modifier.fillMaxWidth()) {
        Text("Scan QR code")
    }
}

@Composable
private fun SyncServerField(server: String, enabled: Boolean, onChange: (String) -> Unit) {
    OutlinedTextField(
        value = server,
        onValueChange = onChange,
        enabled = enabled,
        modifier = Modifier.fillMaxWidth(),
        label = { Text("Server URL") },
        placeholder = { Text("https://…") },
        singleLine = true,
        keyboardOptions = KeyboardOptions(
            autoCorrectEnabled = false,
            keyboardType = KeyboardType.Uri,
            imeAction = ImeAction.Next,
        ),
        shape = RoundedCornerShape(14.dp),
    )
}

@Composable
internal fun SyncSecretField(
    label: String,
    value: String,
    onChange: (String) -> Unit,
    enabled: Boolean = true,
    onDone: () -> Unit,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        enabled = enabled,
        modifier = Modifier.fillMaxWidth(),
        label = { Text(label) },
        singleLine = true,
        visualTransformation = PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(
            autoCorrectEnabled = false,
            keyboardType = KeyboardType.Password,
            imeAction = ImeAction.Done,
        ),
        keyboardActions = KeyboardActions(onDone = { onDone() }),
        shape = RoundedCornerShape(14.dp),
    )
}

@Composable
private fun SyncCodeForm(
    mode: SyncAuthMode.Code,
    server: String,
    working: Boolean,
    onServerChange: (String) -> Unit,
    onModeChange: (SyncAuthMode) -> Unit,
    onRequest: (SyncRequest) -> Unit,
    onCopySecret: (String) -> Unit,
    onScan: () -> Unit,
) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        val tabs = SyncAuthMode.Code.entries
        tabs.forEachIndexed { index, tab ->
            SegmentedButton(
                selected = mode == tab,
                enabled = !working,
                onClick = { onModeChange(tab) },
                shape = SegmentedButtonDefaults.itemShape(index, tabs.size),
                label = { Text(if (tab == SyncAuthMode.Code.Create) "Create" else "Join") },
            )
        }
    }
    Text(
        "Sync sessions, bookmarks, saved logins and saved page text. Only use your own code. Anyone with it can join.",
        style = MaterialTheme.typography.bodyMedium,
    )
    if (mode == SyncAuthMode.Code.Join) {
        ScanSyncButton(onScan, enabled = !working)
        Text("Or enter the server URL and code you saved.", style = MaterialTheme.typography.bodySmall)
    }
    SyncServerField(server, enabled = !working, onChange = onServerChange)
    when (mode) {
        SyncAuthMode.Code.Create -> CreateSyncForm(server, working, onRequest, onCopySecret)
        SyncAuthMode.Code.Join -> {
            var code by remember { mutableStateOf("") }
            val canJoin = !working && server.isNotBlank() && code.isNotBlank()
            val join = {
                if (canJoin) {
                    onRequest(SyncRequest.JoinWithCode(server.trim(), code))
                }
            }
            SyncSecretField("Sync code", code, { code = it }, enabled = !working, onDone = join)
            Button(onClick = join, enabled = canJoin, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
                Text("Join sync")
            }
        }
    }
    TextButton(
        onClick = { onModeChange(SyncAuthMode.Email.SignIn) },
        enabled = !working,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
    ) {
        Text("Use email instead")
    }
}

@Composable
private fun CreateSyncForm(
    server: String,
    working: Boolean,
    onRequest: (SyncRequest) -> Unit,
    onCopySecret: (String) -> Unit,
) {
    var invite by remember(server) { mutableStateOf("") }
    var generated by remember(server) { mutableStateOf<String?>(null) }
    var error by remember(server) { mutableStateOf<String?>(null) }
    val code = generated
    val canGenerate = !working && server.isNotBlank() && code == null
    val generate = {
        if (canGenerate) {
            try {
                generated = generateSyncCode(server)
                error = null
            } catch (failure: BrowserException) {
                error = failure.message ?: "Could not generate a sync code."
            }
        }
    }
    SyncSecretField("Invite code (optional)", invite, { invite = it }, enabled = !working, onDone = generate)
    error?.let { SyncErrorBanner(it) }
    if (code == null) {
        Button(
            onClick = generate,
            enabled = canGenerate,
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        ) {
            Text("Generate sync code")
        }
        return
    }

    var saved by remember(code) { mutableStateOf(false) }
    SyncSecretCard(
        title = "Save your sync code",
        description = "Save this code and the server URL together. Canopy can’t show you the code again.",
        secret = code,
        copyLabel = "Copy code",
        actionLabel = "Cancel",
        actionEnabled = !working,
        onCopy = { onCopySecret(code) },
        onAction = {
            generated = null
            invite = ""
        },
    )
    SavedSyncCodeCheckbox(saved, enabled = !working) { saved = it }
    val request = createSyncRequest(server, code, invite, saved)
    Button(
        onClick = { request?.let(onRequest) },
        enabled = request != null && !working,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
    ) {
        Text("Create sync")
    }
}

@Composable
internal fun SavedSyncCodeCheckbox(saved: Boolean, enabled: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp)
            .toggleable(value = saved, enabled = enabled, role = Role.Checkbox, onValueChange = onChange),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked = saved, onCheckedChange = null, enabled = enabled)
        Text("I saved the code and server URL")
    }
}

@Composable
internal fun SyncSecretCard(
    title: String,
    description: String,
    secret: String,
    copyLabel: String,
    actionLabel: String,
    actionEnabled: Boolean = true,
    onCopy: () -> Unit,
    onAction: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    var copied by remember(secret) { mutableStateOf(false) }

    LaunchedEffect(copied) {
        if (copied) {
            delay(3_000L)
            copied = false
        }
    }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.primaryContainer,
        contentColor = colors.onPrimaryContainer,
        shape = RoundedCornerShape(16.dp),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                title,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
            )
            Text(
                description,
                style = MaterialTheme.typography.bodySmall,
            )
            Surface(
                modifier = Modifier.fillMaxWidth(),
                color = colors.surface,
                contentColor = colors.onSurface,
                shape = RoundedCornerShape(12.dp),
            ) {
                Text(
                    secret,
                    Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                )
            }
            if (copied) {
                Text(
                    "Copied to clipboard · clears in 30s",
                    style = MaterialTheme.typography.labelSmall,
                )
            }
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedButton(
                    onClick = {
                        onCopy()
                        copied = true
                    },
                    modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                ) {
                    Text(if (copied) "Copied" else copyLabel)
                }
                OutlinedButton(
                    onClick = onAction,
                    enabled = actionEnabled,
                    modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                ) {
                    Text(actionLabel)
                }
            }
        }
    }
}

@Composable
private fun RenameDeviceDialog(
    initialName: String,
    onDismiss: () -> Unit,
    onSubmit: (SyncRequest.RenameDevice) -> Unit,
) {
    var name by remember(initialName) { mutableStateOf(initialName) }
    var error by remember { mutableStateOf<String?>(null) }
    val submit = {
        when (val result = validateRenameDevice(name)) {
            is SyncFormValidation.Invalid -> error = result.message
            is SyncFormValidation.Valid -> onSubmit(result.request)
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Rename device") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = {
                        name = it
                        error = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Device name") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { submit() }),
                )
                error?.let { message ->
                    Text(
                        message,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("Cancel") }
        },
        confirmButton = {
            Button(onClick = submit, enabled = name.isNotBlank()) { Text("Save") }
        },
    )
}

@Composable
private fun RemoveDeviceDialog(
    device: SyncDevice,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Remove ${device.name}?") },
        text = {
            Text("This device will be signed out of sync. Its local trees are kept.")
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("Cancel") }
        },
        confirmButton = {
            Button(
                onClick = onConfirm,
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.error,
                    contentColor = colors.onError,
                ),
            ) {
                Text("Remove")
            }
        },
    )
}

@Composable
private fun ChangePasswordDialog(
    onDismiss: () -> Unit,
    onSubmit: (SyncRequest.ChangePassword) -> Unit,
) {
    var current by remember { mutableStateOf("") }
    var next by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    val submit = {
        when (val result = validateChangePassword(current, next, confirm)) {
            is SyncFormValidation.Invalid -> error = result.message
            is SyncFormValidation.Valid -> onSubmit(result.request)
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Change sync password") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(
                    value = current,
                    onValueChange = {
                        current = it
                        error = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Current password") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Next,
                    ),
                )
                OutlinedTextField(
                    value = next,
                    onValueChange = {
                        next = it
                        error = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("New password") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Next,
                    ),
                )
                OutlinedTextField(
                    value = confirm,
                    onValueChange = {
                        confirm = it
                        error = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Confirm new password") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Done,
                    ),
                    keyboardActions = KeyboardActions(onDone = { submit() }),
                )
                error?.let { message ->
                    Text(
                        message,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("Cancel") }
        },
        confirmButton = {
            Button(
                onClick = submit,
                enabled = current.isNotEmpty() && next.isNotEmpty() && confirm.isNotEmpty(),
            ) {
                Text("Change password")
            }
        },
    )
}

@Composable
private fun MakeRecoveryKeyDialog(
    hasExistingKey: Boolean,
    onDismiss: () -> Unit,
    onSubmit: (SyncRequest.MakeRecoveryKey) -> Unit,
) {
    var password by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    val submit = {
        when (val result = validateMakeRecoveryKey(password)) {
            is SyncFormValidation.Invalid -> error = result.message
            is SyncFormValidation.Valid -> onSubmit(result.request)
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (hasExistingKey) "Regenerate recovery key" else "Create recovery key") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    if (hasExistingKey) {
                        "This replaces your existing recovery key. Enter your current password to continue."
                    } else {
                        "A recovery key lets you reset your sync password if you forget it. Enter your current password to continue."
                    },
                    style = MaterialTheme.typography.bodySmall,
                )
                OutlinedTextField(
                    value = password,
                    onValueChange = {
                        password = it
                        error = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Current password") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Done,
                    ),
                    keyboardActions = KeyboardActions(onDone = { submit() }),
                )
                error?.let { message ->
                    Text(
                        message,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("Cancel") }
        },
        confirmButton = {
            Button(onClick = submit, enabled = password.isNotEmpty()) {
                Text(if (hasExistingKey) "Regenerate" else "Create")
            }
        },
    )
}

@Composable
private fun SyncErrorBanner(message: String) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.errorContainer,
        contentColor = colors.onErrorContainer,
        shape = RoundedCornerShape(14.dp),
    ) {
        Text(
            message,
            Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun SyncDeviceRow(
    device: SyncDevice,
    enabled: Boolean,
    onRename: (() -> Unit)?,
    onRemove: (() -> Unit)?,
) {
    val colors = MaterialTheme.colorScheme
    val detail = buildList {
        when {
            device.retired -> add("Signed out")
            device.current -> add("This device")
            device.kind == SyncDeviceKind.DESKTOP -> add("Desktop")
            device.kind == SyncDeviceKind.PHONE -> add("Phone")
        }
        if (!device.retired && !device.current) {
            device.lastSeenMs?.let { add(formatRelativeTime(it)) }
        }
    }.joinToString(" · ")
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = if (device.retired) colors.onSurfaceVariant else colors.onSurface,
        shape = RoundedCornerShape(12.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(start = 14.dp, end = 6.dp, top = 8.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    device.name,
                    style = MaterialTheme.typography.bodyMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    detail,
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (onRename != null) {
                TextButton(
                    onClick = onRename,
                    enabled = enabled,
                    modifier = Modifier.heightIn(min = 44.dp),
                ) {
                    Text("Rename")
                }
            }
            if (onRemove != null) {
                TextButton(
                    onClick = onRemove,
                    enabled = enabled,
                    modifier = Modifier.heightIn(min = 44.dp),
                ) {
                    Text("Remove", color = colors.error)
                }
            }
        }
    }
}

internal fun LazyListScope.elsewhereGroupItems(
    groups: List<ElsewhereGroup>,
    sessions: List<NamedSession>,
    pictures: MapPictures,
    onContinue: (TreeId) -> Unit,
    onOpenPage: (TreeId, PageId) -> Unit,
    onActions: (TreeId) -> Unit,
    cardModifier: Modifier = Modifier,
) {
    groups.forEach { group ->
        item(key = "elsewhere-head:${group.deviceId}") {
            ElsewhereGroupHeading(group, cardModifier)
        }
        sessionSections(group.trees, sessions) { it.tree.id }.forEach { section ->
            section.heading?.let { title ->
                item(key = "elsewhere-session:${group.deviceId}:${section.session?.id}") { SessionTitle(title) }
            }
            items(section.trees, key = { "elsewhere:${group.deviceId}:${it.tree.id.rootUlid}" }) { tree ->
                ElsewhereTreeCard(
                    tree = tree,
                    pictures = pictures,
                    onContinue = { onContinue(tree.tree.id) },
                    onOpenPage = { page -> onOpenPage(tree.tree.id, page) },
                    onActions = { onActions(tree.tree.id) },
                    modifier = cardModifier,
                )
            }
        }
    }
}

@Composable
internal fun ElsewhereGroupHeading(
    group: ElsewhereGroup,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Row(
        modifier.fillMaxWidth().padding(top = 8.dp, bottom = 2.dp, start = 4.dp, end = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            "On ${group.deviceName}",
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = colors.primary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false),
        )
        group.lastSeenMs?.let { seen ->
            Text(
                formatRelativeTime(seen),
                style = MaterialTheme.typography.labelSmall,
                color = colors.onSurfaceVariant,
                maxLines = 1,
            )
        }
    }
}

@Composable
internal fun ElsewhereTreeCard(
    tree: ElsewhereTree,
    pictures: MapPictures,
    onContinue: () -> Unit,
    onOpenPage: (PageId) -> Unit,
    onActions: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val pagesText = if (tree.pages == 1u) "1 page" else "${tree.pages} pages"
    val metadata = buildList {
        add(pagesText)
        if (tree.waiting > 0u) add("${tree.waiting} waiting")
        if (tree.saved) add("Saved")
    }.joinToString(" · ")

    Surface(
        modifier = modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(16.dp),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(bottom = 10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = 60.dp)
                    .combinedClickable(
                        onClick = { onOpenPage(tree.resting.id) },
                        onLongClick = onActions,
                    )
                    .semantics {
                        customActions = listOf(CustomAccessibilityAction("Tree actions") { onActions(); true })
                    }
                    .padding(start = 12.dp, top = 10.dp, bottom = 2.dp, end = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SiteIcon(pictures, tree.tree.site, 36.dp)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        tree.tree.name,
                        style = MaterialTheme.typography.titleMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        metadata,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Surface(
                    onClick = onActions,
                    modifier = Modifier.size(48.dp).semantics {
                        contentDescription = "Tree actions for ${tree.tree.name}"
                    },
                    color = Color.Transparent,
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Text("⋯", style = MaterialTheme.typography.titleMedium)
                    }
                }
            }

            Row(
                Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    onClick = onContinue,
                    modifier = Modifier.heightIn(min = 40.dp),
                    color = colors.primaryContainer,
                    contentColor = colors.onPrimaryContainer,
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Box(Modifier.padding(horizontal = 12.dp, vertical = 8.dp), contentAlignment = Alignment.Center) {
                        Text(
                            "Continue here",
                            style = MaterialTheme.typography.labelLarge,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
                tree.waitingPages.forEach { page ->
                    val label = page.name.ifBlank { page.site }
                    Surface(
                        onClick = { onOpenPage(page.id) },
                        modifier = Modifier.heightIn(min = 40.dp),
                        color = colors.surfaceContainerHigh,
                        contentColor = colors.onSurface,
                        shape = RoundedCornerShape(12.dp),
                    ) {
                        Box(Modifier.padding(horizontal = 10.dp, vertical = 8.dp), contentAlignment = Alignment.Center) {
                            Text(
                                "Read: $label",
                                style = MaterialTheme.typography.labelMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun OpenOnDeviceBadge(deviceName: String) {
    val colors = MaterialTheme.colorScheme
    Surface(
        color = colors.primaryContainer,
        contentColor = colors.onPrimaryContainer,
        shape = RoundedCornerShape(8.dp),
    ) {
        Text(
            "Open on $deviceName",
            Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
            style = MaterialTheme.typography.labelSmall,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
