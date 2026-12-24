package dev.binoui.canopy

import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import uniffi.canopy_android.BlockingState
import uniffi.canopy_android.DocumentKey
import uniffi.canopy_android.Failure
import uniffi.canopy_android.ImageOffer
import uniffi.canopy_android.PageId
import uniffi.canopy_android.SearchEngine
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status
import uniffi.canopy_android.SurfaceLoginState
import uniffi.canopy_android.SyncStatus
import uniffi.canopy_android.ThemeMode
import uniffi.canopy_android.VaultSaveDecision
import uniffi.canopy_android.ViewAct

internal fun activePageUrl(showing: Showing?): String {
    if (showing == null) return ""
    showing.address?.takeIf { it.isNotBlank() }?.let { return it }
    return when (val status = showing.status) {
        is Status.Loading -> status.url
        is Status.Failed -> status.failure.url
        Status.Ready -> showing.page?.url.orEmpty()
    }
}

internal fun siteBlockingControl(showing: Showing): Pair<DocumentKey, Boolean>? {
    val blocked = showing.siteBlocking ?: return null
    val document = showing.document ?: return null
    return document to blocked
}

internal fun savedTextPage(showing: Showing): PageId? =
    showing.page?.id?.takeIf { showing.hasSavedText }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PageMenuSheet(
    showing: Showing,
    loading: Boolean,
    dismiss: () -> Unit,
    onViewAct: (ViewAct) -> Unit,
    onSiteBlocking: (DocumentKey, Boolean) -> Unit,
    onPin: (PageId) -> Unit,
    onCloseTab: (PageId) -> Unit,
    onNewSession: () -> Unit,
    onHistory: () -> Unit,
    onElsewhere: () -> Unit,
    onNewBranch: () -> Unit,
    onAddNote: () -> Unit,
    onAddImage: () -> Unit,
    onCloseBranch: () -> Unit,
    onTree: () -> Unit,
    onMap: () -> Unit,
    onLibrary: () -> Unit,
    onBookmarks: () -> Unit,
    onQueue: () -> Unit,
    onPutAway: () -> Unit,
    onFind: () -> Unit,
    onRememberSelection: () -> Unit,
    onReadSavedText: (PageId) -> Unit,
    onCopy: (String) -> Unit,
    onShare: (String) -> Unit,
    onDownloads: () -> Unit,
    onPasswords: () -> Unit,
    onSettings: () -> Unit,
) {
    val activeUrl = activePageUrl(showing)
    val native = showing.page?.isNative == true
    val forward = showing.forward
    val siteBlocking = siteBlockingControl(showing)
    val savedPage = savedTextPage(showing)

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        Column(
            Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                QuickActionButton(
                    symbol = "→",
                    label = "Forward",
                    enabled = forward != null,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        if (forward != null) {
                            dismiss()
                            onViewAct(ViewAct.Forward(forward.id))
                        }
                    },
                )
                if (native) {
                    QuickActionButton("+", "Note", true, modifier = Modifier.weight(1f), onClick = onAddNote)
                    QuickActionButton("+", "Image", true, modifier = Modifier.weight(1f), onClick = onAddImage)
                } else {
                    if (loading) {
                        QuickActionButton(
                            symbol = "✕",
                            label = "Stop",
                            enabled = true,
                            modifier = Modifier.weight(1f),
                            onClick = {
                                dismiss()
                                onViewAct(ViewAct.Stop)
                            },
                        )
                    } else {
                        QuickActionButton(
                            symbol = "↻",
                            label = "Reload",
                            enabled = showing.page != null || showing.status is Status.Failed,
                            modifier = Modifier.weight(1f),
                            onClick = {
                                dismiss()
                                onViewAct(ViewAct.Reload)
                            },
                        )
                    }
                    QuickActionButton(
                        symbol = if (showing.bookmarked) "★" else "☆",
                        label = if (showing.bookmarked) "Bookmarked" else "Bookmark",
                        enabled = showing.page != null,
                        selected = showing.bookmarked,
                        modifier = Modifier.weight(1f),
                        onClick = {
                            dismiss()
                            onViewAct(ViewAct.SetBookmark(!showing.bookmarked))
                        },
                    )
                    QuickActionButton(
                        symbol = "↗",
                        label = "Share",
                        enabled = activeUrl.isNotBlank(),
                        modifier = Modifier.weight(1f),
                        onClick = {
                            dismiss()
                            onShare(activeUrl)
                        },
                    )
                }
            }

            showing.page?.let { page ->
                PageMenuRow(if (showing.pinned) "Unpin page" else "Pin page", true) { onPin(page.id) }
                PageMenuRow("Close tab", true) { onCloseTab(page.id) }
            }
            if (showing.tree != null) PageMenuRow("Tree map", true, onMap)
            PageMenuRow("New tree", true, onNewSession)
            PageMenuRow("Elsewhere", true, onElsewhere)
            PageMenuRow("History", true, onHistory)
            showing.tree?.let { tree ->
                PageMenuRow("Pages in ${tree.name}", true, onTree)
                PageMenuRow("New branch", true, onNewBranch)
                if (!native && showing.page != null) {
                    PageMenuRow("Add child note", true, onAddNote)
                    PageMenuRow("Add child image", true, onAddImage)
                }
                if (showing.canCloseBranch) PageMenuRow("Close branch", true, onCloseBranch)
                if (showing.next != null) PageMenuRow("Waiting pages", true, onQueue)
                PageMenuRow("Put away tree", true, onPutAway)
            }
            PageMenuRow("Islands and shelf", true, onLibrary)
            PageMenuRow("Bookmarks", true, onBookmarks)
            if (!native) {
                PageMenuRow(
                    title = "Find in page",
                    enabled = showing.document != null,
                    onClick = {
                        dismiss()
                        onFind()
                    },
                )
                PageMenuRow(
                    title = "Remember selection",
                    enabled = showing.document != null,
                    onClick = {
                        dismiss()
                        onRememberSelection()
                    },
                )
                savedPage?.let { pageId ->
                    PageMenuRow(
                        title = "Read saved text",
                        enabled = true,
                        onClick = { onReadSavedText(pageId) },
                    )
                }
                PageMenuRow(
                    title = "Copy link",
                    enabled = activeUrl.isNotBlank(),
                    onClick = {
                        dismiss()
                        onCopy(activeUrl)
                    },
                )
                PageMenuToggleRow(
                    title = "Desktop site",
                    checked = showing.desktop,
                    onToggle = {
                        dismiss()
                        onViewAct(ViewAct.DesktopSite(!showing.desktop))
                    },
                )
                siteBlocking?.let { (document, blockedHere) ->
                    PageMenuToggleRow(
                        title = "Block on this site",
                        checked = blockedHere,
                        onToggle = {
                            dismiss()
                            onSiteBlocking(document, !blockedHere)
                        },
                    )
                }
            }
            PageMenuRow(
                title = "Downloads",
                enabled = true,
                onClick = onDownloads,
            )
            PageMenuRow(
                title = "Passwords",
                enabled = true,
                onClick = onPasswords,
            )
            PageMenuRow(
                title = "Settings",
                enabled = true,
                onClick = onSettings,
            )
        }
    }
}

@Composable
private fun QuickActionButton(
    symbol: String,
    label: String,
    enabled: Boolean,
    selected: Boolean = false,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val container = when {
        selected -> colors.primaryContainer
        else -> colors.surfaceContainerLow
    }
    val content = when {
        !enabled -> colors.onSurface.copy(alpha = 0.38f)
        selected -> colors.onPrimaryContainer
        else -> colors.onSurface
    }
    Surface(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.heightIn(min = 60.dp).semantics { contentDescription = label },
        color = container,
        contentColor = content,
        shape = RoundedCornerShape(14.dp),
    ) {
        Column(
            Modifier.padding(horizontal = 6.dp, vertical = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.CenterVertically),
        ) {
            Text(symbol, style = MaterialTheme.typography.titleMedium, maxLines = 1)
            Text(
                label,
                style = MaterialTheme.typography.labelSmall,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun PageMenuRow(
    title: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val content = if (enabled) colors.onSurface else colors.onSurface.copy(alpha = 0.38f)
    Surface(
        onClick = onClick,
        enabled = enabled,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        color = colors.surfaceContainerLow,
        contentColor = content,
        shape = RoundedCornerShape(14.dp),
    ) {
        Box(Modifier.padding(horizontal = 14.dp, vertical = 12.dp), contentAlignment = Alignment.CenterStart) {
            Text(title, style = MaterialTheme.typography.titleSmall)
        }
    }
}

@Composable
internal fun PageMenuToggleRow(
    title: String,
    checked: Boolean,
    subtitle: String? = null,
    subtitleMaxLines: Int = 1,
    onToggle: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        onClick = onToggle,
        modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, style = MaterialTheme.typography.titleSmall)
                if (!subtitle.isNullOrBlank()) {
                    Text(
                        subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        maxLines = subtitleMaxLines,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Switch(checked = checked, onCheckedChange = null)
        }
    }
}

@Composable
private fun SettingsSummaryRow(
    title: String,
    subtitle: String,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, style = MaterialTheme.typography.titleSmall)
                Text(
                    subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text("›", style = MaterialTheme.typography.titleLarge, color = colors.onSurfaceVariant)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SettingsSheet(
    theme: ThemeMode,
    blocking: BlockingState,
    captureEnabled: Boolean,
    searchEngine: SearchEngine,
    syncStatus: SyncStatus,
    autofillEnabled: Boolean,
    dismiss: () -> Unit,
    onTheme: (ThemeMode) -> Unit,
    onBlocking: (Boolean) -> Unit,
    onCaptureEnabled: (Boolean) -> Unit,
    onSearchEngine: (SearchEngine) -> Unit,
    onSync: () -> Unit,
    onDownloads: () -> Unit,
    onPasswords: () -> Unit,
    onClearBrowsingData: () -> Unit,
    browser: BrowserController,
    revision: ULong,
) {
    val colors = MaterialTheme.colorScheme
    val choices = listOf(
        ThemeMode.DARK to "Dark",
        ThemeMode.LIGHT to "Light",
        ThemeMode.SYSTEM to "System",
    )
    ModalBottomSheet(onDismissRequest = dismiss) {
        Column(
            Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(start = 16.dp, end = 16.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                "Settings",
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.padding(horizontal = 4.dp),
            )
            Text(
                "Theme",
                style = MaterialTheme.typography.titleSmall,
                color = colors.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 4.dp),
            )
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                choices.forEachIndexed { index, (mode, label) ->
                    SegmentedButton(
                        selected = theme == mode,
                        onClick = { onTheme(mode) },
                        shape = SegmentedButtonDefaults.itemShape(index = index, count = choices.size),
                        label = { Text(label, maxLines = 1, softWrap = false) },
                    )
                }
            }
            ImagePreferences(browser, revision)
            SearchEngineSettingsSection(
                selected = searchEngine,
                onSelect = onSearchEngine,
            )
            Text(
                "Privacy",
                style = MaterialTheme.typography.titleSmall,
                color = colors.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, start = 4.dp, end = 4.dp),
            )
            PageMenuToggleRow(
                title = "Block ads and trackers",
                checked = blocking.on,
                subtitle = blocking.detail,
                onToggle = { onBlocking(!blocking.on) },
            )
            PageMenuRow(
                title = "Clear browsing data",
                enabled = true,
                onClick = onClearBrowsingData,
            )
            Text(
                "Reading memory",
                style = MaterialTheme.typography.titleSmall,
                color = colors.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, start = 4.dp, end = 4.dp),
            )
            PageMenuToggleRow(
                title = "Remember pages",
                checked = captureEnabled,
                subtitle = "Save page text locally for offline search and reading",
                onToggle = { onCaptureEnabled(!captureEnabled) },
            )
            Text(
                "Account",
                style = MaterialTheme.typography.titleSmall,
                color = colors.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, start = 4.dp, end = 4.dp),
            )
            SettingsSummaryRow(
                title = "Sync",
                subtitle = syncSummaryLine(syncStatus),
                onClick = onSync,
            )
            PageMenuRow(
                title = "Downloads",
                enabled = true,
                onClick = onDownloads,
            )
            SettingsSummaryRow(
                title = "Passwords",
                subtitle = if (autofillEnabled) "Canopy vault" else "Autofill off",
                onClick = onPasswords,
            )
        }
    }
}

@Composable
internal fun FindBar(
    state: FindState,
    onQueryChange: (String) -> Unit,
    onPrevious: () -> Unit,
    onNext: () -> Unit,
    onClose: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val focus = remember { FocusRequester() }
    val canStep = state.total > 0 && !state.counting
    val countLabel = when {
        state.query.isEmpty() -> ""
        state.counting -> "…"
        else -> "${state.active} / ${state.total}"
    }

    LaunchedEffect(Unit) {
        focus.requestFocus()
    }

    Surface(color = colors.surfaceContainerHigh) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OutlinedTextField(
                value = state.query,
                onValueChange = onQueryChange,
                modifier = Modifier.weight(1f).focusRequester(focus),
                placeholder = { Text("Find in page", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { if (canStep) onNext() }),
                shape = RoundedCornerShape(14.dp),
                trailingIcon = if (countLabel.isNotEmpty()) {
                    {
                        Text(
                            countLabel,
                            Modifier.padding(end = 10.dp),
                            style = MaterialTheme.typography.labelMedium,
                            color = colors.onSurfaceVariant,
                            maxLines = 1,
                        )
                    }
                } else null,
            )
            FindStepButton("↑", "Previous match", enabled = canStep, onClick = onPrevious)
            FindStepButton("↓", "Next match", enabled = canStep, onClick = onNext)
            FindStepButton("×", "Close find", enabled = true, onClick = onClose)
        }
    }
}

@Composable
private fun FindStepButton(
    symbol: String,
    description: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        onClick = onClick,
        enabled = enabled,
        modifier = Modifier.size(48.dp).semantics { contentDescription = description },
        color = Color.Transparent,
        contentColor = if (enabled) colors.onSurface else colors.onSurface.copy(alpha = 0.38f),
        shape = RoundedCornerShape(12.dp),
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text(symbol, style = MaterialTheme.typography.titleMedium)
        }
    }
}

@Composable
internal fun LoadErrorOverlay(
    failure: Failure,
    onRetry: () -> Unit,
) {
    val display = describeFailure(failure)
    val colors = MaterialTheme.colorScheme
    Surface(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
            Column(
                Modifier.widthIn(max = 420.dp).fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    display.title,
                    style = MaterialTheme.typography.titleLarge,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = TextAlign.Center,
                )
                Text(
                    display.detail,
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
                Text(
                    failure.url,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    textAlign = TextAlign.Center,
                )
                Button(onClick = onRetry) {
                    Text("Retry")
                }
            }
        }
    }
}

@Composable
internal fun PopupOverlayChrome(
    popup: PopupChrome,
    layer: FrameLayout,
    loginState: SurfaceLoginState? = null,
    onPickLogin: (Long, ULong, Int) -> Unit = { _, _, _ -> },
    onAnswerSave: (Long, ULong, VaultSaveDecision) -> Unit = { _, _, _ -> },
    onClose: () -> Unit,
    onRetry: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = Modifier.fillMaxSize(),
        color = colors.surface,
    ) {
        Column(Modifier.fillMaxSize()) {
            Surface(color = colors.surfaceContainerLow) {
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 16.dp, end = 6.dp, top = 4.dp, bottom = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Column(
                        Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(1.dp),
                    ) {
                        Text(
                            popup.origin,
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (popup.title.isNotBlank() && popup.title != popup.origin) {
                            Text(
                                popup.title,
                                style = MaterialTheme.typography.bodySmall,
                                color = colors.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    Surface(
                        onClick = onClose,
                        modifier = Modifier.size(48.dp).semantics { contentDescription = "Close popup" },
                        color = Color.Transparent,
                        contentColor = colors.onSurface,
                        shape = RoundedCornerShape(12.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Text("×", style = MaterialTheme.typography.titleLarge)
                        }
                    }
                }
            }
            if (popup.progress in 1..99) {
                LinearProgressIndicator(
                    progress = { popup.progress / 100f },
                    modifier = Modifier.fillMaxWidth().height(2.dp),
                )
            }
            Box(Modifier.weight(1f).fillMaxWidth()) {
                AndroidView(
                    factory = {
                        (layer.parent as? ViewGroup)?.removeView(layer)
                        layer
                    },
                    modifier = Modifier.fillMaxSize(),
                )
                popup.failure?.let { failure ->
                    LoadErrorOverlay(
                        failure = failure,
                        onRetry = onRetry,
                    )
                }
            }
            AutofillBar(
                surfaceState = loginState,
                onPickLogin = onPickLogin,
                onAnswerSave = onAnswerSave,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ImageSheet(
    offer: ImageOffer,
    pictures: MapPictures,
    dismiss: () -> Unit,
    onOpen: () -> Unit,
    onNewTree: () -> Unit,
    onDownload: () -> Unit,
    onCopy: () -> Unit,
    onShare: () -> Unit,
) {
    ModalBottomSheet(onDismissRequest = dismiss) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SiteIcon(pictures, iconSite(offer.url).orEmpty(), 36.dp)
                Column {
                    Text(
                        "Image",
                        style = MaterialTheme.typography.titleMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        offer.url,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            PageMenuRow(title = "Open image", enabled = true) {
                dismiss()
                onOpen()
            }
            PageMenuRow(title = "Open in a new tree", enabled = true) {
                dismiss()
                onNewTree()
            }
            PageMenuRow(title = "Download image", enabled = true) {
                dismiss()
                onDownload()
            }
            PageMenuRow(title = "Copy image link", enabled = true) {
                dismiss()
                onCopy()
            }
            PageMenuRow(title = "Share image link", enabled = true) {
                dismiss()
                onShare()
            }
        }
    }
}

@Composable
internal fun SitePermissionDialog(
    prompt: SitePrompt,
    onAnswer: (Boolean) -> Unit,
) {
    val capabilities = describePromptCapabilities(prompt)
    AlertDialog(
        onDismissRequest = { onAnswer(false) },
        title = { Text(prompt.origin, maxLines = 2, overflow = TextOverflow.Ellipsis) },
        text = { Text("Allow this site to use $capabilities?") },
        dismissButton = {
            TextButton(onClick = { onAnswer(false) }) {
                Text("Deny")
            }
        },
        confirmButton = {
            Button(onClick = { onAnswer(true) }) {
                Text("Allow")
            }
        },
    )
}

internal fun describePromptCapabilities(prompt: SitePrompt): String = when (prompt) {
    is SitePrompt.Location -> "Location"
    is SitePrompt.Media -> {
        val parts = buildList {
            if (prompt.camera) add("Camera")
            if (prompt.microphone) add("Microphone")
            if (prompt.midi) add("MIDI devices")
            if (prompt.protectedMedia) add("Protected media")
            if (prompt.other && !prompt.midi && !prompt.protectedMedia) add("Protected media or MIDI devices")
        }
        when (parts.size) {
            0 -> "Site permissions"
            1 -> parts[0]
            2 -> "${parts[0]} and ${parts[1].lowercase()}"
            else -> parts.dropLast(1).joinToString(", ") + ", and " + parts.last().lowercase()
        }
    }
}

internal fun describeSslPrimaryError(primaryError: Int): String = when (primaryError) {
    0 -> "not yet valid"
    1 -> "expired"
    2 -> "issued for a different host"
    3 -> "not trusted by this device"
    else -> "invalid"
}

@Composable
internal fun WebDialogModal(
    dialog: WebDialog,
    onAnswer: (WebDialogAnswer) -> Unit,
) {
    when (dialog) {
        is WebDialog.Alert -> AlertDialog(
            onDismissRequest = { onAnswer(WebDialogAnswer.Dismiss) },
            title = { Text(dialog.origin, maxLines = 2, overflow = TextOverflow.Ellipsis) },
            text = { Text(dialog.message) },
            confirmButton = {
                Button(onClick = { onAnswer(WebDialogAnswer.Confirm) }) {
                    Text("OK")
                }
            },
        )
        is WebDialog.Confirm -> AlertDialog(
            onDismissRequest = { onAnswer(WebDialogAnswer.Dismiss) },
            title = { Text(dialog.origin, maxLines = 2, overflow = TextOverflow.Ellipsis) },
            text = { Text(dialog.message) },
            dismissButton = {
                TextButton(onClick = { onAnswer(WebDialogAnswer.Dismiss) }) {
                    Text("Cancel")
                }
            },
            confirmButton = {
                Button(onClick = { onAnswer(WebDialogAnswer.Confirm) }) {
                    Text("OK")
                }
            },
        )
        is WebDialog.Prompt -> {
            var value by remember(dialog.id) { mutableStateOf(dialog.defaultValue) }
            AlertDialog(
                onDismissRequest = { onAnswer(WebDialogAnswer.Dismiss) },
                title = { Text(dialog.origin, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                text = {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        if (dialog.message.isNotBlank()) {
                            Text(dialog.message)
                        }
                        OutlinedTextField(
                            value = value,
                            onValueChange = { value = it },
                            modifier = Modifier.fillMaxWidth(),
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                            keyboardActions = KeyboardActions(
                                onDone = { onAnswer(WebDialogAnswer.Prompt(value)) },
                            ),
                        )
                    }
                },
                dismissButton = {
                    TextButton(onClick = { onAnswer(WebDialogAnswer.Dismiss) }) {
                        Text("Cancel")
                    }
                },
                confirmButton = {
                    Button(onClick = { onAnswer(WebDialogAnswer.Prompt(value)) }) {
                        Text("OK")
                    }
                },
            )
        }
        is WebDialog.BeforeUnload -> AlertDialog(
            onDismissRequest = { onAnswer(WebDialogAnswer.Dismiss) },
            title = { Text("Leave page?") },
            text = { Text(dialog.message.ifBlank { "Changes you made may not be saved." }) },
            dismissButton = {
                TextButton(onClick = { onAnswer(WebDialogAnswer.Dismiss) }) {
                    Text("Stay")
                }
            },
            confirmButton = {
                Button(onClick = { onAnswer(WebDialogAnswer.Confirm) }) {
                    Text("Leave")
                }
            },
        )
        is WebDialog.HttpAuth -> {
            var username by remember(dialog.id) { mutableStateOf("") }
            var password by remember(dialog.id) { mutableStateOf("") }
            AlertDialog(
                onDismissRequest = { onAnswer(WebDialogAnswer.Dismiss) },
                title = {
                    Text(
                        "Sign in to ${dialog.host.ifBlank { dialog.origin }}",
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                text = {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        if (dialog.realm.isNotBlank()) {
                            Text(
                                dialog.realm,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        OutlinedTextField(
                            value = username,
                            onValueChange = { username = it },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text("Username") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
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
                                imeAction = ImeAction.Done,
                            ),
                            keyboardActions = KeyboardActions(
                                onDone = { onAnswer(WebDialogAnswer.HttpAuth(username, password)) },
                            ),
                        )
                    }
                },
                dismissButton = {
                    TextButton(onClick = { onAnswer(WebDialogAnswer.Dismiss) }) {
                        Text("Cancel")
                    }
                },
                confirmButton = {
                    Button(onClick = { onAnswer(WebDialogAnswer.HttpAuth(username, password)) }) {
                        Text("Sign in")
                    }
                },
            )
        }
        is WebDialog.LocalSslWarning -> AlertDialog(
            onDismissRequest = { onAnswer(WebDialogAnswer.Dismiss) },
            title = { Text("Untrusted local certificate") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        "${dialog.host.ifBlank { dialog.origin }} presented a certificate that is ${describeSslPrimaryError(dialog.primaryError)}.",
                    )
                    Text(
                        "Only continue if you trust this local or private network server.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            },
            dismissButton = {
                Button(onClick = { onAnswer(WebDialogAnswer.Dismiss) }) {
                    Text("Go back")
                }
            },
            confirmButton = {
                TextButton(onClick = { onAnswer(WebDialogAnswer.ProceedSsl) }) {
                    Text("Continue anyway")
                }
            },
        )
    }
}
