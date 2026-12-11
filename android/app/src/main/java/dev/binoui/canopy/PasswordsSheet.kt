package dev.binoui.canopy

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.net.Uri
import android.provider.DocumentsContract
import android.view.WindowManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogWindowProvider
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.withResumed
import java.io.InputStream
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.canopy_android.VaultCsvConflictPolicy
import uniffi.canopy_android.VaultCsvImportOutcome
import uniffi.canopy_android.VaultCsvImportPreview
import uniffi.canopy_android.VaultLoginEntry

private const val REVEAL_TIMEOUT_MS = 30_000L
private const val MAX_CSV_IMPORT_BYTES = 16 * 1024 * 1024

private class PendingAndroidCsvImport(
    val bytes: ByteArray,
    val preview: VaultCsvImportPreview,
) {
    fun wipe() {
        bytes.fill(0)
    }
}

private class RevealedSecret(val id: Long, val secret: String)

private sealed interface PasswordEditor {
    data object Add : PasswordEditor
    data class Edit(val entry: VaultLoginEntry) : PasswordEditor
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PasswordsSheet(
    passwords: PasswordsController,
    pictures: MapPictures,
    dismiss: () -> Unit,
    onNotice: (String) -> Unit,
    onDeleted: (ULong) -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val state by passwords.state.collectAsState()
    var revealed by remember { mutableStateOf<RevealedSecret?>(null) }
    var editor by remember { mutableStateOf<PasswordEditor?>(null) }
    var editorSaving by remember { mutableStateOf(false) }
    var editorError by remember { mutableStateOf<String?>(null) }
    var showExportWarning by remember { mutableStateOf(false) }
    var pendingCsvImport by remember { mutableStateOf<PendingAndroidCsvImport?>(null) }
    var csvImporting by remember { mutableStateOf(false) }
    var authNotice by remember { mutableStateOf<String?>(null) }
    var pendingExportUri by remember { mutableStateOf<Uri?>(null) }
    var activeSecretJob by remember { mutableStateOf<Job?>(null) }
    val vaultGate = remember(context) {
        VaultAuthGate(
            authenticator = AndroidVaultAuthenticator { context.findActivity() as? FragmentActivity },
        )
    }

    fun cancelSecretWork() {
        activeSecretJob?.cancel()
        activeSecretJob = null
    }

    fun requireVaultAuth(
        action: VaultAuthAction,
        requireFreshAuth: Boolean = false,
        onDenied: ((VaultAuthOutcome) -> Unit)? = null,
        onAuthorized: (Long) -> Unit,
    ) {
        vaultGate.authorize(action, requireFreshAuth = requireFreshAuth) { outcome ->
            if (outcome is VaultAuthOutcome.Authenticated) {
                authNotice = null
                val authorizedGeneration = vaultGate.generation()
                if (vaultGate.isAuthorized(authorizedGeneration)) {
                    onAuthorized(authorizedGeneration)
                } else {
                    onDenied?.invoke(VaultAuthOutcome.Cancelled)
                }
            } else {
                val message = vaultAuthNotice(outcome)
                authNotice = message
                message?.let(onNotice)
                onDenied?.invoke(outcome)
            }
        }
    }

    val exportLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.CreateDocument("text/csv"),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        pendingExportUri = uri
    }

    val importLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val bytes = withContext(Dispatchers.IO) {
                readBoundedBytes(context, uri, MAX_CSV_IMPORT_BYTES)
            }
            if (bytes == null) {
                onNotice("Could not read CSV file or file exceeds 16 MB.")
                return@launch
            }
            passwords.previewCsvImport(bytes)
                .onSuccess { preview ->
                    pendingCsvImport?.wipe()
                    pendingCsvImport = PendingAndroidCsvImport(bytes, preview)
                }
                .onFailure { error ->
                    bytes.fill(0)
                    onNotice(error.message ?: "Could not parse CSV file.")
                }
        }
    }

    LaunchedEffect(pendingExportUri) {
        val uri = pendingExportUri ?: return@LaunchedEffect
        lifecycleOwner.withResumed {
            if (pendingExportUri != uri) return@withResumed
            pendingExportUri = null
            requireVaultAuth(
                action = VaultAuthAction.ExportCsv,
                requireFreshAuth = true,
                onDenied = { outcome ->
                    scope.launch(Dispatchers.IO + NonCancellable) {
                        deleteEmptyExportDocument(context, uri)
                    }
                    if (outcome is VaultAuthOutcome.Cancelled) {
                        onNotice("Export cancelled.")
                    }
                },
            ) { authorizedGeneration ->
                cancelSecretWork()
                activeSecretJob = scope.launch {
                    if (!isActive || !vaultGate.isAuthorized(authorizedGeneration)) {
                        withContext(Dispatchers.IO + NonCancellable) {
                            deleteEmptyExportDocument(context, uri)
                        }
                        return@launch
                    }
                    val pfd = try {
                        context.contentResolver.openFileDescriptor(uri, "w")
                    } catch (error: Exception) {
                        withContext(Dispatchers.IO + NonCancellable) {
                            deleteEmptyExportDocument(context, uri)
                        }
                        if (isActive) {
                            onNotice(error.message ?: "Could not open export file.")
                        }
                        return@launch
                    }
                    if (pfd == null) {
                        withContext(Dispatchers.IO + NonCancellable) {
                            deleteEmptyExportDocument(context, uri)
                        }
                        if (isActive) {
                            onNotice("Could not open export file.")
                        }
                        return@launch
                    }
                    if (!isActive || !vaultGate.isAuthorized(authorizedGeneration)) {
                        runCatching { pfd.close() }
                        withContext(Dispatchers.IO + NonCancellable) {
                            deleteEmptyExportDocument(context, uri)
                        }
                        return@launch
                    }
                    passwords.exportCsvToFd(pfd)
                        .onSuccess { count ->
                            val label = if (count == 1u) "1 password" else "$count passwords"
                            onNotice("Exported $label.")
                        }
                        .onFailure { error ->
                            onNotice(error.message ?: "Could not export passwords.")
                        }
                }
            }
        }
    }

    LaunchedEffect(Unit) {
        passwords.refreshPasswords()
    }

    LaunchedEffect(revealed) {
        if (revealed != null) {
            delay(REVEAL_TIMEOUT_MS)
            revealed = null
        }
    }

    DisposableEffect(lifecycleOwner, vaultGate) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) {
                cancelSecretWork()
                revealed = null
                vaultGate.onBackground()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            cancelSecretWork()
            pendingExportUri?.let { orphanUri ->
                pendingExportUri = null
                val appContext = context.applicationContext
                CoroutineScope(Dispatchers.IO).launch {
                    deleteEmptyExportDocument(appContext, orphanUri)
                }
            }
            vaultGate.lock()
            revealed = null
            editor = null
            editorSaving = false
            editorError = null
            pendingCsvImport?.wipe()
            pendingCsvImport = null
        }
    }

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        ScopedFlagSecure(active = revealed != null || editor != null || pendingCsvImport != null)

        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().padding(start = 4.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val heading = if (state.entries.isNotEmpty() && state.query.isBlank()) {
                    "Passwords · ${state.entries.size}"
                } else {
                    "Passwords"
                }
                Text(
                    heading,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                if (state.unavailable == null) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        TextButton(
                            onClick = {
                                importLauncher.launch(arrayOf("text/csv", "text/comma-separated-values", "text/plain", "*/*"))
                            },
                            modifier = Modifier.heightIn(min = 44.dp),
                        ) {
                            Text("Import")
                        }
                        TextButton(
                            onClick = { showExportWarning = true },
                            enabled = state.entries.isNotEmpty(),
                            modifier = Modifier.heightIn(min = 44.dp),
                        ) {
                            Text("Export")
                        }
                        Button(
                            onClick = {
                                editorError = null
                                editorSaving = false
                                editor = PasswordEditor.Add
                            },
                            modifier = Modifier.heightIn(min = 44.dp),
                            contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                        ) {
                            Text("Add")
                        }
                    }
                }
            }

            if (state.unavailable != null) {
                Surface(
                    modifier = Modifier.fillMaxWidth(),
                    color = MaterialTheme.colorScheme.errorContainer,
                    contentColor = MaterialTheme.colorScheme.onErrorContainer,
                    shape = RoundedCornerShape(14.dp),
                ) {
                    Text(
                        state.unavailable.orEmpty(),
                        Modifier.padding(14.dp),
                        style = MaterialTheme.typography.bodyMedium,
                    )
                }
            } else {
                PageMenuToggleRow(
                    title = "Autofill passwords",
                    checked = state.autofillEnabled,
                    subtitle = "Fill and save logins with Canopy vault. Turn off to use Android autofill.",
                    subtitleMaxLines = 2,
                    onToggle = { passwords.setAutofillEnabled(!state.autofillEnabled) },
                )

                OutlinedTextField(
                    value = state.query,
                    onValueChange = passwords::searchPasswords,
                    modifier = Modifier.fillMaxWidth(),
                    placeholder = { Text("Search passwords") },
                    singleLine = true,
                    shape = RoundedCornerShape(18.dp),
                    trailingIcon = if (state.query.isNotEmpty()) {
                        {
                            Surface(
                                onClick = { passwords.searchPasswords("") },
                                modifier = Modifier.size(48.dp).semantics { contentDescription = "Clear search" },
                                color = Color.Transparent,
                                shape = RoundedCornerShape(12.dp),
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    Text("×", style = MaterialTheme.typography.titleMedium)
                                }
                            }
                        }
                    } else null,
                )

                (authNotice ?: state.error)?.let { message ->
                    Text(
                        message,
                        Modifier.padding(horizontal = 4.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                }

                when {
                    state.loading -> Box(
                        Modifier.fillMaxWidth().heightIn(min = 120.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        CircularProgressIndicator()
                    }
                    state.entries.isEmpty() && state.neverSaves.isEmpty() -> Box(
                        Modifier.fillMaxWidth().heightIn(min = 96.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        val emptyText = if (state.query.isNotBlank()) {
                            "No matching passwords"
                        } else {
                            "No saved passwords yet"
                        }
                        Text(emptyText, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    else -> LazyColumn(
                        Modifier.fillMaxWidth().heightIn(max = 460.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        items(state.entries, key = { "login:${it.id}" }) { entry ->
                            PasswordEntryCard(
                                entry = entry,
                                pictures = pictures,
                                revealedPassword = revealed?.takeIf { it.id == entry.id }?.secret,
                                onCopy = {
                                    requireVaultAuth(VaultAuthAction.CopyPassword) { authorizedGeneration ->
                                        cancelSecretWork()
                                        activeSecretJob = scope.launch {
                                            if (!vaultGate.isAuthorized(authorizedGeneration)) return@launch
                                            passwords.revealPassword(entry.id)
                                                .onSuccess { secret ->
                                                    if (!isActive || !vaultGate.isAuthorized(authorizedGeneration)) {
                                                        return@launch
                                                    }
                                                    passwords.copySecret(secret)
                                                    onNotice("Password copied")
                                                }
                                                .onFailure { error ->
                                                    if (isActive) {
                                                        onNotice(error.message ?: "Could not copy password.")
                                                    }
                                                }
                                        }
                                    }
                                },
                                onToggleReveal = {
                                    if (revealed?.id == entry.id) {
                                        revealed = null
                                    } else {
                                        requireVaultAuth(VaultAuthAction.RevealPassword) { authorizedGeneration ->
                                            cancelSecretWork()
                                            activeSecretJob = scope.launch {
                                                if (!vaultGate.isAuthorized(authorizedGeneration)) return@launch
                                                passwords.revealPassword(entry.id)
                                                    .onSuccess { secret ->
                                                        if (!isActive || !vaultGate.isAuthorized(authorizedGeneration)) {
                                                            return@launch
                                                        }
                                                        revealed = RevealedSecret(entry.id, secret)
                                                    }
                                                    .onFailure { error ->
                                                        if (isActive) {
                                                            onNotice(error.message ?: "Could not reveal password.")
                                                        }
                                                    }
                                            }
                                        }
                                    }
                                },
                                onEdit = {
                                    revealed = null
                                    editorError = null
                                    editorSaving = false
                                    editor = PasswordEditor.Edit(entry)
                                },
                                onDelete = {
                                    if (revealed?.id == entry.id) revealed = null
                                    scope.launch {
                                        passwords.deletePassword(entry.id)
                                            .onSuccess(onDeleted)
                                            .onFailure { error ->
                                                onNotice(error.message ?: "Could not delete password.")
                                            }
                                    }
                                },
                            )
                        }

                        if (state.neverSaves.isNotEmpty()) {
                            item(key = "heading:never-saved") {
                                Text(
                                    "Never saved",
                                    Modifier.padding(top = 8.dp, bottom = 2.dp, start = 4.dp),
                                    style = MaterialTheme.typography.labelLarge,
                                    fontWeight = FontWeight.SemiBold,
                                    color = MaterialTheme.colorScheme.primary,
                                )
                            }
                            items(state.neverSaves, key = { "never:$it" }) { origin ->
                                NeverSaveRow(
                                    origin = origin,
                                    onAllow = {
                                        scope.launch {
                                            passwords.removeNeverSave(origin)
                                                .onFailure { error ->
                                                    onNotice(error.message ?: "Could not update site.")
                                                }
                                        }
                                    },
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    editor?.let { mode ->
        PasswordEditorDialog(
            mode = mode,
            saving = editorSaving,
            error = editorError,
            onClearError = { editorError = null },
            onDismiss = {
                if (!editorSaving) {
                    editor = null
                    editorError = null
                }
            },
            onSubmit = { origin, username, password ->
                editorSaving = true
                editorError = null
                when (mode) {
                    PasswordEditor.Add -> {
                        scope.launch {
                            try {
                                val result = passwords.addPassword(origin, username, password)
                                result.onSuccess {
                                    editor = null
                                    editorError = null
                                    onNotice("Password saved")
                                }.onFailure { failure ->
                                    editorError = failure.message ?: "Could not save password."
                                }
                            } finally {
                                editorSaving = false
                            }
                        }
                    }
                    is PasswordEditor.Edit -> {
                        if (editRequiresVaultAuth(mode.entry.origin, origin, password)) {
                            requireVaultAuth(
                                action = VaultAuthAction.EditOrigin,
                                onDenied = { outcome ->
                                    editorSaving = false
                                    val message = vaultAuthNotice(outcome)
                                    if (message != null) {
                                        editorError = message
                                    }
                                },
                            ) { authorizedGeneration ->
                                cancelSecretWork()
                                activeSecretJob = scope.launch {
                                    try {
                                        if (!isActive || !vaultGate.isAuthorized(authorizedGeneration)) {
                                            editorError = "Authentication required."
                                            return@launch
                                        }
                                        val result = passwords.updatePassword(
                                            id = mode.entry.id,
                                            origin = origin,
                                            username = username,
                                            password = password.ifEmpty { null },
                                        )
                                        if (!isActive) return@launch
                                        result.onSuccess {
                                            editor = null
                                            editorError = null
                                            onNotice("Password updated")
                                        }.onFailure { failure ->
                                            editorError = failure.message ?: "Could not update password."
                                        }
                                    } finally {
                                        editorSaving = false
                                    }
                                }
                            }
                        } else {
                            scope.launch {
                                try {
                                    val result = passwords.updatePassword(
                                        id = mode.entry.id,
                                        origin = origin,
                                        username = username,
                                        password = password.ifEmpty { null },
                                    )
                                    result.onSuccess {
                                        editor = null
                                        editorError = null
                                        onNotice("Password updated")
                                    }.onFailure { failure ->
                                        editorError = failure.message ?: "Could not update password."
                                    }
                                } finally {
                                    editorSaving = false
                                }
                            }
                        }
                    }
                }
            },
        )
    }

    val importPending = pendingCsvImport
    if (importPending != null) {
        val preview = importPending.preview
        fun runImport(policy: VaultCsvConflictPolicy) {
            if (csvImporting) return
            csvImporting = true
            authorizeCsvImport(
                gate = vaultGate,
                policy = policy,
                onDenied = { outcome ->
                    csvImporting = false
                    val message = vaultAuthNotice(outcome)
                    authNotice = message
                    when {
                        message != null -> onNotice(message)
                        outcome is VaultAuthOutcome.Cancelled -> onNotice("Import cancelled.")
                    }
                },
                onAuthorized = { authorizedGeneration ->
                    authNotice = null
                    cancelSecretWork()
                    activeSecretJob = scope.launch {
                        try {
                            if (!isActive ||
                                !vaultGate.isAuthorized(authorizedGeneration) ||
                                pendingCsvImport !== importPending
                            ) {
                                return@launch
                            }
                            val result = passwords.importCsv(importPending.bytes, policy)
                            if (!isActive) return@launch
                            result.onSuccess { outcome ->
                                importPending.wipe()
                                if (pendingCsvImport === importPending) {
                                    pendingCsvImport = null
                                }
                                onNotice(formatAndroidCsvImportOutcome(outcome))
                            }.onFailure { error ->
                                onNotice(error.message ?: "Could not import passwords.")
                            }
                        } finally {
                            csvImporting = false
                        }
                    }
                },
            )
        }
        AlertDialog(
            onDismissRequest = {
                if (!csvImporting) {
                    importPending.wipe()
                    pendingCsvImport = null
                }
            },
            title = { Text("Import passwords from CSV") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (preview.totalRows == 0u) {
                        Text(
                            if (preview.skippedInvalid > 0u) {
                                "No importable logins found (${preview.skippedInvalid} invalid skipped)."
                            } else {
                                "No importable logins found in this CSV file."
                            },
                        )
                    } else {
                        val parts = buildList {
                            if (preview.newCount > 0u) add("${preview.newCount} new")
                            if (preview.conflictCount > 0u) add("${preview.conflictCount} already exist")
                            if (preview.skippedInvalid > 0u) add("${preview.skippedInvalid} invalid skipped")
                        }
                        Text("Found ${parts.joinToString(", ")}.")
                        if (preview.conflictCount > 0u) {
                            Text(
                                "Choose whether to keep your existing passwords or overwrite them with the CSV values.",
                                style = MaterialTheme.typography.bodySmall,
                            )
                        }
                    }
                }
            },
            dismissButton = {
                TextButton(
                    enabled = !csvImporting,
                    onClick = {
                        importPending.wipe()
                        pendingCsvImport = null
                    },
                ) {
                    Text(if (preview.totalRows == 0u) "Close" else "Cancel")
                }
            },
            confirmButton = {
                if (preview.totalRows > 0u) {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (preview.conflictCount > 0u) {
                            OutlinedButton(
                                enabled = !csvImporting,
                                onClick = { runImport(VaultCsvConflictPolicy.OVERWRITE) },
                            ) {
                                Text("Overwrite")
                            }
                        }
                        if (preview.newCount > 0u || preview.conflictCount == 0u) {
                            Button(
                                enabled = !csvImporting,
                                onClick = { runImport(VaultCsvConflictPolicy.SKIP) },
                            ) {
                                Text(if (preview.conflictCount > 0u) "Keep existing" else "Import")
                            }
                        }
                    }
                }
            },
        )
    }

    if (showExportWarning) {
        AlertDialog(
            onDismissRequest = { showExportWarning = false },
            title = { Text("Export passwords as CSV?") },
            text = {
                Text("The exported CSV file is unencrypted plaintext. Anyone with access to the file can read your saved passwords.")
            },
            dismissButton = {
                TextButton(onClick = { showExportWarning = false }) {
                    Text("Cancel")
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        showExportWarning = false
                        exportLauncher.launch("canopy-passwords.csv")
                    },
                ) {
                    Text("Export")
                }
            },
        )
    }
}

@Composable
private fun PasswordEntryCard(
    entry: VaultLoginEntry,
    pictures: MapPictures,
    revealedPassword: String?,
    onCopy: () -> Unit,
    onToggleReveal: () -> Unit,
    onEdit: () -> Unit,
    onDelete: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val siteLabel = entry.host.ifBlank { entry.origin }
    val accountLabel = entry.username.ifBlank { "No username" }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SiteIcon(pictures, siteLabel, 36.dp)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            siteLabel,
                            modifier = Modifier.weight(1f, fill = false),
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (entry.imported) {
                            Surface(
                                color = colors.surfaceContainerHigh,
                                contentColor = colors.onSurfaceVariant,
                                shape = RoundedCornerShape(8.dp),
                            ) {
                                Text(
                                    entry.source.ifBlank { "Imported" },
                                    Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                                    style = MaterialTheme.typography.labelSmall,
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                    Text(
                        accountLabel,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (revealedPassword != null) {
                Surface(
                    modifier = Modifier.fillMaxWidth(),
                    color = colors.surfaceContainerHigh,
                    contentColor = colors.onSurface,
                    shape = RoundedCornerShape(10.dp),
                ) {
                    Text(
                        revealedPassword,
                        Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    )
                }
            }
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = onCopy, modifier = Modifier.heightIn(min = 40.dp)) {
                    Text("Copy")
                }
                TextButton(onClick = onToggleReveal, modifier = Modifier.heightIn(min = 40.dp)) {
                    Text(if (revealedPassword != null) "Hide" else "Reveal")
                }
                TextButton(onClick = onEdit, modifier = Modifier.heightIn(min = 40.dp)) {
                    Text("Edit")
                }
                TextButton(onClick = onDelete, modifier = Modifier.heightIn(min = 40.dp)) {
                    Text("Delete", color = colors.error)
                }
            }
        }
    }
}

@Composable
private fun NeverSaveRow(
    origin: String,
    onAllow: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(start = 12.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                origin,
                Modifier.weight(1f),
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            OutlinedButton(
                onClick = onAllow,
                modifier = Modifier.heightIn(min = 40.dp),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
            ) {
                Text("Allow")
            }
        }
    }
}

@Composable
private fun PasswordEditorDialog(
    mode: PasswordEditor,
    saving: Boolean,
    error: String?,
    onClearError: () -> Unit,
    onDismiss: () -> Unit,
    onSubmit: (origin: String, username: String, password: String) -> Unit,
) {
    val isEdit = mode is PasswordEditor.Edit
    val initialOrigin = (mode as? PasswordEditor.Edit)?.entry?.origin.orEmpty()
    val initialUsername = (mode as? PasswordEditor.Edit)?.entry?.username.orEmpty()

    var origin by remember(mode) { mutableStateOf(initialOrigin) }
    var username by remember(mode) { mutableStateOf(initialUsername) }
    var password by remember(mode) { mutableStateOf("") }
    var showPassword by remember(mode) { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = { if (!saving) onDismiss() },
        title = { Text(if (isEdit) "Edit password" else "Add password") },
        text = {
            ScopedFlagSecure(active = true)
            Column(
                Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = origin,
                    onValueChange = {
                        origin = it
                        onClearError()
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Site URL") },
                    placeholder = { Text("https://example.com") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Uri,
                        imeAction = ImeAction.Next,
                    ),
                )
                OutlinedTextField(
                    value = username,
                    onValueChange = {
                        username = it
                        onClearError()
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Username") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(
                        autoCorrectEnabled = false,
                        imeAction = ImeAction.Next,
                    ),
                )
                OutlinedTextField(
                    value = password,
                    onValueChange = {
                        password = it
                        onClearError()
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(if (isEdit) "New password (optional)" else "Password") },
                    singleLine = true,
                    visualTransformation = if (showPassword) {
                        VisualTransformation.None
                    } else {
                        PasswordVisualTransformation()
                    },
                    keyboardOptions = KeyboardOptions(
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Done,
                    ),
                    trailingIcon = {
                        TextButton(onClick = { showPassword = !showPassword }) {
                            Text(if (showPassword) "Hide" else "Show")
                        }
                    },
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
            TextButton(onClick = onDismiss, enabled = !saving) {
                Text("Cancel")
            }
        },
        confirmButton = {
            Button(
                enabled = !saving && origin.isNotBlank() && (isEdit || password.isNotEmpty()),
                onClick = {
                    onSubmit(origin.trim(), username.trim(), password)
                },
            ) {
                Text("Save")
            }
        },
    )
}

internal interface FlagSecureTarget {
    fun hasFlagSecure(): Boolean
    fun addFlagSecure()
    fun clearFlagSecure()
}

internal fun acquireFlagSecure(targets: List<FlagSecureTarget>): () -> Unit {
    val addedTo = targets.filter { target ->
        if (!target.hasFlagSecure()) {
            target.addFlagSecure()
            true
        } else {
            false
        }
    }
    return {
        addedTo.forEach(FlagSecureTarget::clearFlagSecure)
    }
}

@Composable
internal fun ScopedFlagSecure(active: Boolean) {
    val view = LocalView.current
    val context = LocalContext.current
    DisposableEffect(active, view, context) {
        if (!active) return@DisposableEffect onDispose {}
        val windows = buildList {
            (view.parent as? DialogWindowProvider)?.window?.let(::add)
            context.findActivity()?.window?.let { activityWindow ->
                if (none { it === activityWindow }) add(activityWindow)
            }
        }
        val release = acquireFlagSecure(
            windows.map { window ->
                object : FlagSecureTarget {
                    override fun hasFlagSecure(): Boolean =
                        (window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE) != 0

                    override fun addFlagSecure() {
                        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                    }

                    override fun clearFlagSecure() {
                        window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                    }
                }
            },
        )
        onDispose(release)
    }
}

internal fun isDocumentStreamEmpty(openStream: () -> InputStream?): Boolean =
    runCatching {
        openStream()?.use { stream -> stream.read() == -1 } == true
    }.getOrDefault(false)

internal fun deleteEmptyExportDocument(
    isEmptyDocument: () -> Boolean,
    deleteDocument: () -> Boolean,
    fallbackDelete: () -> Unit,
): Boolean {
    val isEmpty = runCatching(isEmptyDocument).getOrDefault(false)
    if (!isEmpty) return false
    val deleted = runCatching(deleteDocument).getOrDefault(false)
    if (!deleted) {
        runCatching(fallbackDelete)
    }
    return true
}

private fun deleteEmptyExportDocument(context: Context, uri: Uri) {
    deleteEmptyExportDocument(
        isEmptyDocument = {
            isDocumentStreamEmpty { context.contentResolver.openInputStream(uri) }
        },
        deleteDocument = { DocumentsContract.deleteDocument(context.contentResolver, uri) },
        fallbackDelete = { context.contentResolver.delete(uri, null, null) },
    )
}

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}

private fun readBoundedBytes(context: Context, uri: Uri, maxBytes: Int): ByteArray? =
    runCatching {
        context.contentResolver.openInputStream(uri)?.use { stream ->
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(8192)
            var total = 0
            while (true) {
                val n = stream.read(buf)
                if (n < 0) break
                total += n
                if (total > maxBytes) return@use null
                out.write(buf, 0, n)
            }
            out.toByteArray()
        }
    }.getOrNull()

internal fun authorizeCsvImport(
    gate: VaultAuthGate,
    policy: VaultCsvConflictPolicy,
    onDenied: (VaultAuthOutcome) -> Unit,
    onAuthorized: (Long) -> Unit,
) {
    val requireFreshAuth = policy == VaultCsvConflictPolicy.OVERWRITE
    gate.authorize(VaultAuthAction.ImportCsv, requireFreshAuth = requireFreshAuth) { outcome ->
        if (outcome is VaultAuthOutcome.Authenticated) {
            val authorizedGeneration = gate.generation()
            if (gate.isAuthorized(authorizedGeneration)) {
                onAuthorized(authorizedGeneration)
            } else {
                onDenied(VaultAuthOutcome.Cancelled)
            }
        } else {
            onDenied(outcome)
        }
    }
}

internal fun formatAndroidCsvImportOutcome(outcome: VaultCsvImportOutcome): String {
    val parts = buildList {
        if (outcome.added > 0u) add("${outcome.added} added")
        if (outcome.updated > 0u) add("${outcome.updated} updated")
        if (outcome.skippedConflicts > 0u) add("${outcome.skippedConflicts} existing skipped")
        if (outcome.skippedInvalid > 0u) add("${outcome.skippedInvalid} invalid skipped")
    }
    return if (parts.isEmpty()) {
        "No logins imported."
    } else {
        "Imported passwords: ${parts.joinToString(", ")}."
    }
}
