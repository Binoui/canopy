package dev.binoui.canopy

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.BookmarkId
import uniffi.canopy_android.BookmarkRow
import uniffi.canopy_android.BookmarksList
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.PageId
import uniffi.canopy_android.ShelfCard
import uniffi.canopy_android.StartScreenData
import uniffi.canopy_android.SuggestionCard
import uniffi.canopy_android.SuggestionKeep
import uniffi.canopy_android.SuggestionKey
import uniffi.canopy_android.TreeId

@Composable
internal fun StartScreen(
    data: StartScreenData?,
    pictures: MapPictures,
    onAddress: (String) -> Unit,
    onPick: (OmniboxPick) -> Unit,
    onOpenShelfTree: (TreeId) -> Unit,
    onShelfTreeActions: (TreeId) -> Unit,
    onContinueElsewhere: (TreeId) -> Unit,
    onOpenElsewherePage: (TreeId, PageId) -> Unit,
    onRemoveBookmark: (BookmarkId) -> Unit,
    onKeepSuggestion: (SuggestionKeep) -> Unit,
    onDeclineSuggestion: (SuggestionKey) -> Unit,
    onOpenShelf: () -> Unit,
    onOpenHistory: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    var address by rememberSaveable { mutableStateOf("") }
    val keyboard = LocalSoftwareKeyboardController.current
    val submit = {
        if (address.isNotBlank()) {
            keyboard?.hide()
            onAddress(address)
        }
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        item(key = "hero") {
            Column(
                Modifier.widthIn(max = 520.dp).fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Text("Canopy", style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.SemiBold)
                Text("Start a tree", style = MaterialTheme.typography.titleMedium, color = colors.primary)
                OutlinedTextField(
                    value = address,
                    onValueChange = { address = it },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Search or type a web address") },
                    singleLine = true,
                    keyboardOptions = addressKeyboard,
                    keyboardActions = KeyboardActions(onGo = { submit() }),
                    shape = RoundedCornerShape(18.dp),
                )
                Button(onClick = submit, enabled = address.isNotBlank(), modifier = Modifier.align(Alignment.End)) {
                    Text("Go")
                }
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    OutlinedButton(onClick = onOpenShelf, modifier = Modifier.weight(1f)) {
                        Text("Shelf")
                    }
                    OutlinedButton(onClick = onOpenHistory, modifier = Modifier.weight(1f)) {
                        Text("History")
                    }
                    OutlinedButton(onClick = onOpenSettings, modifier = Modifier.weight(1f)) {
                        Text("Settings")
                    }
                }
            }
        }

        val elsewhere = data?.elsewhere.orEmpty()
        if (elsewhere.isNotEmpty()) {
            elsewhereGroupItems(
                groups = elsewhere,
                pictures = pictures,
                onContinue = onContinueElsewhere,
                onOpenPage = onOpenElsewherePage,
                onActions = onShelfTreeActions,
                cardModifier = Modifier.widthIn(max = 520.dp),
            )
        }

        val shelf = data?.shelf.orEmpty()
        if (shelf.isNotEmpty()) {
            item(key = "heading:shelf") {
                StartSectionHeading("Saved for later")
            }
            items(shelf, key = { "shelf:${it.tree.id.rootUlid}" }) { card ->
                ShelfCardItem(
                    card = card,
                    pictures = pictures,
                    onOpen = { onOpenShelfTree(card.tree.id) },
                    onActions = { onShelfTreeActions(card.tree.id) },
                    modifier = Modifier.widthIn(max = 520.dp),
                )
            }
        }

        val suggestions = data?.suggestions.orEmpty()
        if (suggestions.isNotEmpty()) {
            item(key = "heading:suggestions") {
                StartSectionHeading("Suggested")
            }
            items(suggestions, key = { "suggestion:${it.key.key}" }) { card ->
                SuggestionCardItem(
                    card = card,
                    pictures = pictures,
                    onOpen = { onPick(card.open) },
                    onKeep = { onKeepSuggestion(card.keep) },
                    onDecline = { onDeclineSuggestion(card.key) },
                    modifier = Modifier.widthIn(max = 520.dp),
                )
            }
        }

        val bookmarks = data?.bookmarks.orEmpty()
        if (bookmarks.isNotEmpty()) {
            item(key = "heading:bookmarks") {
                StartSectionHeading("Bookmarks")
            }
            items(bookmarks, key = { "bookmark:${it.id.value}" }) { row ->
                BookmarkItem(
                    row = row,
                    pictures = pictures,
                    onOpen = { onPick(row.open) },
                    onRemove = { onRemoveBookmark(row.id) },
                    modifier = Modifier.widthIn(max = 520.dp),
                )
            }
        }
    }
}

@Composable
private fun StartSectionHeading(title: String) {
    Text(
        title,
        modifier = Modifier.widthIn(max = 520.dp).fillMaxWidth().padding(top = 8.dp, start = 4.dp),
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.SemiBold,
        color = MaterialTheme.colorScheme.primary,
    )
}

@Composable
private fun ShelfCardItem(
    card: ShelfCard,
    pictures: MapPictures,
    onOpen: () -> Unit,
    onActions: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val pagesText = if (card.pages == 1u) "1 page" else "${card.pages} pages"
    val metadata = buildList {
        add(pagesText)
        if (card.waiting > 0u) add("${card.waiting} waiting")
        if (card.sites.isNotBlank()) add(card.sites)
        if (card.`when`.isNotBlank()) add(card.`when`)
    }.joinToString(" · ")

    Surface(
        modifier = modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(16.dp),
    ) {
        Row(
            Modifier.fillMaxWidth()
                .heightIn(min = 64.dp)
                .combinedClickable(onClick = onOpen, onLongClick = onActions)
                .semantics {
                    customActions = listOf(CustomAccessibilityAction("Tree actions") { onActions(); true })
                }
                .padding(start = 12.dp, top = 10.dp, bottom = 10.dp, end = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SiteIcon(pictures, card.tree.site, 36.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    card.tree.name,
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    metadata,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                card.openOn?.takeIf { it.isNotBlank() }?.let { deviceName ->
                    OpenOnDeviceBadge(deviceName)
                }
            }
            Surface(
                onClick = onActions,
                modifier = Modifier.size(48.dp).semantics {
                    contentDescription = "Tree actions for ${card.tree.name}"
                },
                color = Color.Transparent,
                shape = RoundedCornerShape(12.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Text("⋯", style = MaterialTheme.typography.titleMedium)
                }
            }
        }
    }
}

@Composable
private fun SuggestionCardItem(
    card: SuggestionCard,
    pictures: MapPictures,
    onOpen: () -> Unit,
    onKeep: () -> Unit,
    onDecline: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(16.dp),
    ) {
        Column(Modifier.fillMaxWidth()) {
            Surface(
                onClick = onOpen,
                modifier = Modifier.fillMaxWidth(),
                color = Color.Transparent,
                contentColor = colors.onSurface,
            ) {
                Row(
                    Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 12.dp, bottom = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OmniboxIconView(card.icon, pictures, 36.dp)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            card.title,
                            style = MaterialTheme.typography.titleMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (card.why.isNotBlank()) {
                            Text(
                                card.why,
                                style = MaterialTheme.typography.bodySmall,
                                color = colors.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
            Row(
                Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, bottom = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(
                    onClick = onDecline,
                    modifier = Modifier.heightIn(min = 48.dp).semantics {
                        contentDescription = "Decline ${card.title}"
                    },
                ) {
                    Text("Decline")
                }
                OutlinedButton(
                    onClick = onKeep,
                    modifier = Modifier.heightIn(min = 48.dp).semantics {
                        contentDescription = "${card.keepLabel} ${card.title}"
                    },
                ) {
                    Text(card.keepLabel)
                }
            }
        }
    }
}

@Composable
internal fun BookmarkItem(
    row: BookmarkRow,
    pictures: MapPictures,
    onOpen: () -> Unit,
    onRemove: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val subtitle = listOfNotNull(
        row.folder?.takeIf { it.isNotBlank() },
        row.site.takeIf { it.isNotBlank() && it != row.label },
    ).joinToString(" · ")

    Surface(
        onClick = onOpen,
        modifier = modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.fillMaxWidth()
                .heightIn(min = 56.dp)
                .padding(start = 12.dp, top = 8.dp, bottom = 8.dp, end = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SiteIcon(pictures, row.site, 36.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    row.label,
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (subtitle.isNotEmpty()) {
                    Text(
                        subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Surface(
                onClick = onRemove,
                modifier = Modifier.size(48.dp).semantics {
                    contentDescription = "Remove ${row.label}"
                },
                color = Color.Transparent,
                shape = RoundedCornerShape(12.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Text("×", style = MaterialTheme.typography.titleMedium)
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun BookmarksSheet(
    bookmarks: BookmarksList?,
    query: String,
    pictures: MapPictures,
    onQueryChange: (String) -> Unit,
    dismiss: () -> Unit,
    onOpen: (OmniboxPick) -> Unit,
    onRemove: (BookmarkId) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            val heading = when {
                bookmarks != null && bookmarks.total > 0u -> "Bookmarks · ${bookmarks.total}"
                else -> "Bookmarks"
            }
            Text(
                heading,
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.padding(horizontal = 4.dp),
            )
            OutlinedTextField(
                value = query,
                onValueChange = onQueryChange,
                modifier = Modifier.fillMaxWidth(),
                placeholder = { Text("Search bookmarks") },
                singleLine = true,
                shape = RoundedCornerShape(18.dp),
                trailingIcon = if (query.isNotEmpty()) {
                    {
                        Surface(
                            onClick = { onQueryChange("") },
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
            val emptyMessage = bookmarks?.empty
            when {
                bookmarks == null -> Box(
                    Modifier.fillMaxWidth().heightIn(min = 120.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    CircularProgressIndicator()
                }
                emptyMessage != null -> Box(
                    Modifier.fillMaxWidth().heightIn(min = 96.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(emptyMessage, color = colors.onSurfaceVariant)
                }
                else -> LazyColumn(
                    Modifier.fillMaxWidth().heightIn(max = 460.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    bookmarks.sections.forEachIndexed { sectionIndex, section ->
                        section.heading?.let { sectionHeading ->
                            item(key = "heading:${section.key}") {
                                Text(
                                    sectionHeading,
                                    Modifier.padding(
                                        top = if (sectionIndex == 0) 2.dp else 10.dp,
                                        bottom = 2.dp,
                                        start = 4.dp,
                                    ),
                                    style = MaterialTheme.typography.labelLarge,
                                    fontWeight = FontWeight.SemiBold,
                                    color = colors.primary,
                                )
                            }
                        }
                        items(section.rows, key = { "${section.key}:${it.id.value}" }) { row ->
                            BookmarkItem(
                                row = row,
                                pictures = pictures,
                                onOpen = { onOpen(row.open) },
                                onRemove = { onRemove(row.id) },
                            )
                        }
                    }
                }
            }
        }
    }
}
