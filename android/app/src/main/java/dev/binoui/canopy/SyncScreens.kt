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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.ElsewhereGroup
import uniffi.canopy_android.ElsewhereTree
import uniffi.canopy_android.PageId
import uniffi.canopy_android.SyncDevice
import uniffi.canopy_android.SyncDeviceKind
import uniffi.canopy_android.SyncNotice
import uniffi.canopy_android.SyncPasswordReason
import uniffi.canopy_android.SyncRequest
import uniffi.canopy_android.SyncState
import uniffi.canopy_android.SyncStatus
import uniffi.canopy_android.TreeId

internal fun syncStateLabel(state: SyncState): String = when (state) {
    SyncState.Off -> "Off"
    SyncState.Working -> "Syncing…"
    is SyncState.UpToDate -> "Up to date"
    is SyncState.Offline ->
        if (state.pending > 0u) "Offline · ${state.pending} pending" else "Offline"
    is SyncState.NeedsPassword -> "Password needed"
    SyncState.NeedsUpdate -> "Update Canopy to continue syncing"
    is SyncState.ClockAhead -> "Clock ahead on ${state.deviceName}"
    SyncState.Removed -> "Removed from sync"
    is SyncState.Failed -> "Sync error"
}

internal fun syncSummaryLine(status: SyncStatus): String {
    val account = status.account
    return when (val state = status.state) {
        SyncState.Off -> "Not signed in"
        SyncState.Working ->
            if (account != null) "Syncing… · ${account.email}" else "Connecting…"
        is SyncState.UpToDate ->
            if (account != null) "Up to date · ${account.email}" else "Up to date"
        is SyncState.Offline -> {
            val base = syncStateLabel(state)
            if (account != null) "$base · ${account.email}" else base
        }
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

internal data class SyncNoticeDisplay(
    val text: String,
    val dismissible: Boolean,
)

internal fun describeSyncNotice(notice: SyncNotice): SyncNoticeDisplay = when (notice) {
    SyncNotice.SignedOut -> SyncNoticeDisplay(
        text = "Signed out of sync. Your local trees are kept.",
        dismissible = false,
    )
    SyncNotice.SignedOutLocally -> SyncNoticeDisplay(
        text = "Signed out on this device. The server still lists it until your next sign-in. Your local trees are kept.",
        dismissible = false,
    )
    is SyncNotice.CredentialsNotSaved -> SyncNoticeDisplay(
        text = "Could not save the sync sign-in to Android Keystore (${notice.reason}). Sync goes on until Canopy closes; after a restart it asks for your password.",
        dismissible = true,
    )
    is SyncNotice.NewDevice -> SyncNoticeDisplay(
        text = "This copy of Canopy now syncs as a new device.",
        dismissible = false,
    )
    SyncNotice.PasswordChanged -> SyncNoticeDisplay(
        text = "Sync password changed.",
        dismissible = false,
    )
    SyncNotice.RecoveryKey -> SyncNoticeDisplay(
        text = "Recovery key created.",
        dismissible = false,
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
    server: String,
    email: String,
    signUpMode: Boolean,
    onServerChange: (String) -> Unit,
    onEmailChange: (String) -> Unit,
    onModeChange: (Boolean) -> Unit,
    onBack: () -> Unit,
    dismiss: () -> Unit,
    onRequest: (SyncRequest) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var password by remember { mutableStateOf("") }
    var invite by remember { mutableStateOf("") }
    val state = status.state
    val account = status.account
    val signedInAccount = account?.takeIf {
        state !is SyncState.Off &&
            state !is SyncState.Removed &&
            state !is SyncState.NeedsPassword
    }

    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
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

            status.notice?.let { notice ->
                val display = describeSyncNotice(notice)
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
                                signedInAccount.email,
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.Medium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                "${syncStateLabel(state)} · ${signedInAccount.host}",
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
                            enabled = state !is SyncState.Working,
                            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                        ) {
                            Text("Sync now")
                        }
                        OutlinedButton(
                            onClick = { onRequest(SyncRequest.SignOut) },
                            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                        ) {
                            Text("Sign out")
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
                        activeDevices.forEach { device -> SyncDeviceRow(device) }
                        retiredDevices.forEach { device -> SyncDeviceRow(device) }
                    }
                }

                state is SyncState.NeedsPassword &&
                    account != null &&
                    state.reason != SyncPasswordReason.COPIED_PROFILE -> {
                    val reasonText = when (state.reason) {
                        SyncPasswordReason.ACCOUNT_RESET ->
                            "The account was reset. Enter the new password to resume sync."
                        SyncPasswordReason.KEYRING_UNAVAILABLE ->
                            "Android Keystore is unavailable. Enter your password to unlock sync."
                        SyncPasswordReason.PASSWORD_CHANGED ->
                            "Your sync password changed. Enter your new password to unlock sync."
                        SyncPasswordReason.COPIED_PROFILE ->
                            "Enter your password to unlock sync."
                    }
                    Text(
                        "${account.email} · ${account.host}",
                        style = MaterialTheme.typography.titleSmall,
                        modifier = Modifier.padding(horizontal = 4.dp),
                    )
                    Text(
                        reasonText,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 4.dp),
                    )
                    val submitUnlock = {
                        if (password.isNotEmpty()) {
                            onRequest(SyncRequest.Unlock(password))
                            password = ""
                        }
                    }
                    OutlinedTextField(
                        value = password,
                        onValueChange = { password = it },
                        modifier = Modifier.fillMaxWidth(),
                        label = { Text("Password") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Password,
                            imeAction = ImeAction.Done,
                        ),
                        keyboardActions = KeyboardActions(onDone = { submitUnlock() }),
                        shape = RoundedCornerShape(14.dp),
                    )
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Button(
                            onClick = submitUnlock,
                            enabled = password.isNotEmpty(),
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
                }

                else -> {
                    if (state is SyncState.NeedsPassword && state.reason == SyncPasswordReason.COPIED_PROFILE) {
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
                    } else if (state is SyncState.Working) {
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 4.dp),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                            Text("Connecting…", style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
                        }
                    }

                    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                        SegmentedButton(
                            selected = !signUpMode,
                            onClick = { onModeChange(false) },
                            shape = SegmentedButtonDefaults.itemShape(index = 0, count = 2),
                            label = { Text("Sign in", maxLines = 1, softWrap = false) },
                        )
                        SegmentedButton(
                            selected = signUpMode,
                            onClick = { onModeChange(true) },
                            shape = SegmentedButtonDefaults.itemShape(index = 1, count = 2),
                            label = { Text("Sign up", maxLines = 1, softWrap = false) },
                        )
                    }

                    val canSubmit = server.isNotBlank() &&
                        email.isNotBlank() &&
                        password.isNotEmpty() &&
                        state !is SyncState.Working
                    val submitAuth = {
                        if (canSubmit) {
                            val trimmedServer = server.trim()
                            val trimmedEmail = email.trim()
                            val trimmedInvite = invite.trim().ifEmpty { null }
                            val secret = password
                            password = ""
                            invite = ""
                            if (signUpMode) {
                                onRequest(
                                    SyncRequest.SignUp(
                                        server = trimmedServer,
                                        email = trimmedEmail,
                                        password = secret,
                                        invite = trimmedInvite,
                                    ),
                                )
                            } else {
                                onRequest(
                                    SyncRequest.SignIn(
                                        server = trimmedServer,
                                        email = trimmedEmail,
                                        password = secret,
                                    ),
                                )
                            }
                        }
                    }

                    OutlinedTextField(
                        value = server,
                        onValueChange = onServerChange,
                        modifier = Modifier.fillMaxWidth(),
                        label = { Text("Server URL") },
                        placeholder = { Text("https://…") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Uri,
                            imeAction = ImeAction.Next,
                        ),
                        shape = RoundedCornerShape(14.dp),
                    )
                    OutlinedTextField(
                        value = email,
                        onValueChange = onEmailChange,
                        modifier = Modifier.fillMaxWidth(),
                        label = { Text("Email") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Email,
                            imeAction = ImeAction.Next,
                        ),
                        shape = RoundedCornerShape(14.dp),
                    )
                    OutlinedTextField(
                        value = password,
                        onValueChange = { password = it },
                        modifier = Modifier.fillMaxWidth(),
                        label = { Text("Password") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Password,
                            imeAction = if (signUpMode) ImeAction.Next else ImeAction.Done,
                        ),
                        keyboardActions = KeyboardActions(onDone = { submitAuth() }),
                        shape = RoundedCornerShape(14.dp),
                    )
                    if (signUpMode) {
                        OutlinedTextField(
                            value = invite,
                            onValueChange = { invite = it },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text("Invite code (optional)") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(onDone = { submitAuth() }),
                            shape = RoundedCornerShape(14.dp),
                        )
                    }
                    Button(
                        onClick = submitAuth,
                        enabled = canSubmit,
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                    ) {
                        Text(if (signUpMode) "Sign up" else "Sign in")
                    }
                }
            }
        }
    }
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
private fun SyncDeviceRow(device: SyncDevice) {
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
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                device.name,
                Modifier.weight(1f),
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                detail,
                style = MaterialTheme.typography.labelMedium,
                color = colors.onSurfaceVariant,
                maxLines = 1,
            )
        }
    }
}

internal fun LazyListScope.elsewhereGroupItems(
    groups: List<ElsewhereGroup>,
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
        items(group.trees, key = { "elsewhere:${group.deviceId}:${it.tree.id.rootUlid}" }) { tree ->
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
