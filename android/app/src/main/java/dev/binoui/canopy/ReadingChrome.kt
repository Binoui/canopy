package dev.binoui.canopy

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import uniffi.canopy_android.ActionSheet
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.LinkChoice
import uniffi.canopy_android.LinkOffer
import uniffi.canopy_android.PageAct
import uniffi.canopy_android.PageId
import uniffi.canopy_android.Queue
import uniffi.canopy_android.QueueRow
import uniffi.canopy_android.TreeAct
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.siteIdentity

internal sealed interface TreeActionOutcome {
    data class Send(val input: BrowserInput) : TreeActionOutcome
    data class OpenNote(val tree: TreeId, val text: String) : TreeActionOutcome
    data class OpenRename(val tree: TreeId, val initialName: String) : TreeActionOutcome
}

internal fun dispatchTreeAction(tree: TreeId, act: TreeAct): TreeActionOutcome = when (act) {
    is TreeAct.Note -> TreeActionOutcome.OpenNote(tree, act.text)
    is TreeAct.Rename -> TreeActionOutcome.OpenRename(tree, act.name)
    TreeAct.ContinueHere, TreeAct.Tidy, TreeAct.Shelve, TreeAct.Settle, TreeAct.Delete ->
        TreeActionOutcome.Send(BrowserInput.TreeAct(tree, act))
}

internal fun dispatchPageAction(page: PageId, act: PageAct): BrowserInput =
    BrowserInput.PageAct(page, act)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun LinkSheet(chrome: Chrome, offer: LinkOffer, choose: (LinkChoice) -> Unit) {
    val dismiss = { chrome.sheet = null }
    val pick = { choice: LinkChoice ->
        dismiss()
        choose(choice)
    }
    ModalBottomSheet(onDismissRequest = dismiss) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SiteIcon(chrome.browser.pictures, iconSite(offer.url).orEmpty(), 36.dp)
                Column {
                    Text(
                        offer.text.ifBlank { shownHost(offer.url, siteIdentity(offer.url)) },
                        style = MaterialTheme.typography.titleMedium,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(offer.url, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
            SheetAction("Later", primary = true) { pick(LinkChoice.LATER) }
            SheetAction("Open here") { pick(LinkChoice.OPEN) }
            SheetAction("Open in a new tree") { pick(LinkChoice.NEW_TREE) }
            SheetAction("Copy link") {
                dismiss()
                chrome.copy("Link", offer.url, "Link copied")
            }
            SheetAction("Share link") {
                dismiss()
                chrome.share(offer.url)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ActionSheetView(
    sheet: ActionSheet,
    pictures: MapPictures,
    dismiss: () -> Unit,
    onPageAct: (PageId, PageAct) -> Unit,
    onTreeAct: (TreeId, TreeAct) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    ModalBottomSheet(onDismissRequest = dismiss) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            when (sheet) {
                is ActionSheet.Page -> {
                    val subtitle = listOfNotNull(
                        sheet.tree.takeIf { it.isNotBlank() },
                        sheet.page.url.takeIf { it.isNotBlank() },
                    ).joinToString(" · ")
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 10.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        PageIcon(pictures, sheet.page, 36.dp)
                        Column {
                            Text(
                                sheet.page.name.ifBlank { sheet.page.site },
                                style = MaterialTheme.typography.titleMedium,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (subtitle.isNotEmpty()) {
                                Text(
                                    subtitle,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = colors.onSurfaceVariant,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                    sheet.choices.forEach { choice ->
                        SheetAction(
                            title = choice.label,
                            detail = choice.detail,
                            destructive = choice.destructive,
                        ) { onPageAct(sheet.page.id, choice.act) }
                    }
                }
                is ActionSheet.Tree -> {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 10.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        TreeIcon(pictures, sheet.tree, 36.dp)
                        Column {
                            Text(
                                sheet.tree.name,
                                style = MaterialTheme.typography.titleMedium,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (sheet.place.isNotBlank()) {
                                Text(
                                    sheet.place,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = colors.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                    sheet.choices.forEach { choice ->
                        SheetAction(
                            title = choice.label,
                            detail = choice.detail,
                            destructive = choice.destructive,
                        ) { onTreeAct(sheet.tree.id, choice.act) }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RenameDialog(initialName: String, dismiss: () -> Unit, onSave: (String) -> Unit) {
    var name by rememberSaveable(initialName, stateSaver = TextFieldValue.Saver) {
        mutableStateOf(TextFieldValue(initialName, TextRange(0, initialName.length)))
    }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val submit = { value: String ->
        keyboard?.hide()
        onSave(value)
    }

    ModalBottomSheet(onDismissRequest = dismiss) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text("Rename tree", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(horizontal = 4.dp))
            OutlinedTextField(
                value = name,
                onValueChange = { name = it },
                modifier = Modifier.fillMaxWidth().focusRequester(focus),
                label = { Text("Tree name") },
                supportingText = { Text("Leave blank to name from pages") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { submit(name.text) }),
                shape = RoundedCornerShape(18.dp),
            )
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = { submit("") }) {
                    Text("Reset")
                }
                Button(onClick = { submit(name.text) }) {
                    Text("Save")
                }
            }
        }
        LaunchedEffect(Unit) { focus.requestFocus() }
    }
}

@Composable
internal fun QueueSheet(
    queue: Queue?,
    waiting: UInt,
    pictures: MapPictures,
    dismiss: () -> Unit,
    onOpen: (PageId) -> Unit,
    onQuick: (PageId, PageAct) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Dialog(dismiss, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxSize().clickable(interactionSource = null, indication = null, onClick = dismiss))
            Surface(
                Modifier.safeDrawingPadding().padding(top = TopBarHeight, end = 12.dp, start = 12.dp, bottom = 12.dp)
                    .widthIn(max = 320.dp).fillMaxWidth(),
                shape = RoundedCornerShape(16.dp), color = palette.menu, shadowElevation = 12.dp,
            ) {
                Column(Modifier.padding(6.dp)) {
                    Row(Modifier.fillMaxWidth().padding(start = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text("Waiting pages", Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                        if (queue != null) Text(waiting.toString(), color = palette.waiting)
                        MarkButton(Glyph.Close, "Close waiting pages", dismiss)
                    }
                    when {
                        queue == null -> Box(
                            Modifier.fillMaxWidth().heightIn(min = 120.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            CircularProgressIndicator()
                        }
                        queue.rows.isEmpty() -> Box(
                            Modifier.fillMaxWidth().heightIn(min = 96.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text("No pages waiting in this tree.", color = colors.onSurfaceVariant)
                        }
                        else -> {
                            val split = queue.below.toInt().coerceIn(0, queue.rows.size)
                            val under = queue.rows.take(split)
                            val elsewhere = queue.rows.drop(split)
                            val showHeadings = under.isNotEmpty() && elsewhere.isNotEmpty()
                            LazyColumn(
                                Modifier.fillMaxWidth().heightIn(max = 420.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                if (showHeadings) {
                                    item(key = "heading:under") {
                                        Text(
                                            "Under this page",
                                            Modifier.padding(horizontal = 4.dp, vertical = 2.dp),
                                            style = MaterialTheme.typography.labelLarge,
                                            fontWeight = FontWeight.SemiBold,
                                            color = colors.primary,
                                        )
                                    }
                                }
                                items(under, key = { it.page.id.ulid }) { row ->
                                    QueueRowItem(row, pictures, { onOpen(row.page.id) }, { onQuick(row.page.id, row.quick) })
                                }
                                if (showHeadings) {
                                    item(key = "heading:elsewhere") {
                                        Text(
                                            "Elsewhere in this tree",
                                            Modifier.padding(start = 4.dp, end = 4.dp, top = 8.dp, bottom = 2.dp),
                                            style = MaterialTheme.typography.labelLarge,
                                            fontWeight = FontWeight.SemiBold,
                                            color = colors.primary,
                                        )
                                    }
                                }
                                items(elsewhere, key = { it.page.id.ulid }) { row ->
                                    QueueRowItem(row, pictures, { onOpen(row.page.id) }, { onQuick(row.page.id, row.quick) })
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun QueueRowItem(
    row: QueueRow,
    pictures: MapPictures,
    onOpen: () -> Unit,
    onQuick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val pageLabel = row.page.name.ifBlank { row.page.site }
    val quickLabel = if (row.quick == PageAct.UNKEEP) "Unpin page" else "Dismiss"
    Surface(
        onClick = onOpen,
        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
        color = palette.menu,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.padding(start = 12.dp, top = 8.dp, bottom = 8.dp, end = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PageIcon(pictures, row.page, 22.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        pageLabel,
                        Modifier.weight(1f, fill = false),
                        style = MaterialTheme.typography.titleSmall,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (row.kept) {
                        Surface(
                            color = colors.tertiaryContainer,
                            contentColor = colors.onTertiaryContainer,
                            shape = RoundedCornerShape(6.dp),
                        ) {
                            Text(
                                "Pinned",
                                Modifier.padding(horizontal = 6.dp, vertical = 1.dp),
                                style = MaterialTheme.typography.labelSmall,
                            )
                        }
                    }
                }
                if (row.page.site.isNotBlank()) {
                    Text(
                        row.page.site,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            MarkButton(if (row.quick == PageAct.UNKEEP) Glyph.Pin else Glyph.Close, "$quickLabel $pageLabel", onQuick, size = 18.dp)
        }
    }
}

@Composable
private fun SheetAction(
    title: String,
    detail: String? = null,
    primary: Boolean = false,
    destructive: Boolean = false,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val container = when {
        destructive -> colors.errorContainer
        primary -> colors.primaryContainer
        else -> colors.surfaceContainerLow
    }
    val content = when {
        destructive -> colors.onErrorContainer
        primary -> colors.onPrimaryContainer
        else -> colors.onSurface
    }
    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        color = container,
        contentColor = content,
        shape = RoundedCornerShape(14.dp),
    ) {
        Column(
            Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.Center,
        ) {
            Text(title, style = MaterialTheme.typography.titleSmall)
            if (!detail.isNullOrBlank()) {
                Text(detail, style = MaterialTheme.typography.bodySmall, color = content.copy(alpha = 0.8f))
            }
        }
    }
}

@Composable
internal fun TreeNoteDialog(initial: String, dismiss: () -> Unit, save: (String) -> Unit) {
    var text by rememberSaveable { mutableStateOf(initial) }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Tree note") },
        text = {
            OutlinedTextField(
                value = text,
                onValueChange = { if (it.codePointCount(0, it.length) <= 160) text = it },
                singleLine = true,
                placeholder = { Text("Leave a note for later") },
                supportingText = { Text("Leave blank to remove the note") },
            )
        },
        confirmButton = { TextButton(onClick = { save(text) }) { Text("Save") } },
        dismissButton = { TextButton(onClick = dismiss) { Text("Cancel") } },
    )
}
