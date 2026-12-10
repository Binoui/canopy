package dev.binoui.canopy

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import uniffi.canopy_android.BookmarkAction
import uniffi.canopy_android.BookmarkDraft
import uniffi.canopy_android.BookmarkFolder
import uniffi.canopy_android.BookmarkId
import uniffi.canopy_android.BookmarkRow
import uniffi.canopy_android.BookmarkSection
import uniffi.canopy_android.BookmarkSelection
import uniffi.canopy_android.BookmarkSlot
import uniffi.canopy_android.BookmarkSnapshot
import uniffi.canopy_android.BookmarksList
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.Undo
import uniffi.canopy_android.UndoToken

internal sealed interface BookmarkFolderFilter {
    data object All : BookmarkFolderFilter
    data object Unfiled : BookmarkFolderFilter
    data class Named(val name: String) : BookmarkFolderFilter
}

internal sealed interface BookmarkDialogState {
    data object None : BookmarkDialogState
    data class Add(val initialFolder: String = "") : BookmarkDialogState
    data class Edit(val row: BookmarkRow) : BookmarkDialogState
    data class MoveBookmark(val row: BookmarkRow) : BookmarkDialogState
    data class RenameFolder(val folder: String) : BookmarkDialogState
}

internal data class BookmarksSheetFeedback(
    val undo: Undo? = null,
    val notice: String? = null,
) {
    fun withUndoable(undo: Undo): BookmarksSheetFeedback =
        BookmarksSheetFeedback(undo = undo, notice = null)

    fun withNotice(message: String): BookmarksSheetFeedback =
        BookmarksSheetFeedback(undo = null, notice = message)

    fun afterMutation(
        prior: BookmarksSheetFeedback,
        result: Result<Unit>,
    ): BookmarksSheetFeedback =
        if (result.isFailure) this
        else if (this == prior) BookmarksSheetFeedback()
        else this

    fun takeForClose(): Pair<BookmarksSheetFeedback, Undo?> =
        BookmarksSheetFeedback() to undo
}

internal fun normalizeOptionalFolder(raw: String): String? =
    raw.trim().takeIf { it.isNotEmpty() }

internal fun resolveBookmarkFolder(
    raw: String,
    existingFolders: List<String> = emptyList(),
    currentFolder: String? = null,
): BookmarkFolder? {
    if (currentFolder != null && raw == currentFolder && raw.isNotBlank()) {
        return BookmarkFolder.Existing(currentFolder)
    }
    if (raw in existingFolders && raw.isNotBlank()) {
        return BookmarkFolder.Existing(raw)
    }
    return normalizeOptionalFolder(raw)?.let { BookmarkFolder.Named(it) }
}

internal fun buildAddBookmarkAction(
    url: String,
    title: String,
    folder: String,
    existingFolders: List<String> = emptyList(),
): BookmarkAction = BookmarkAction.Add(
    draft = BookmarkDraft(
        url = url,
        title = title,
        folder = resolveBookmarkFolder(folder, existingFolders),
    ),
)

internal fun buildUpdateBookmarkAction(
    row: BookmarkRow,
    url: String,
    title: String,
    folder: String,
    existingFolders: List<String> = emptyList(),
): BookmarkAction = BookmarkAction.Update(
    id = row.id,
    expected = BookmarkSnapshot(
        id = row.id,
        url = row.url,
        title = row.title,
        folder = row.folder,
    ),
    draft = BookmarkDraft(
        url = url,
        title = title,
        folder = resolveBookmarkFolder(folder, existingFolders, currentFolder = row.folder),
    ),
)

internal fun buildMoveBookmarkAction(
    row: BookmarkRow,
    targetFolder: String,
    existingFolders: List<String> = emptyList(),
): BookmarkAction? {
    val destination = resolveBookmarkFolder(
        raw = targetFolder,
        existingFolders = existingFolders,
        currentFolder = row.folder,
    )
    val destinationName = when (destination) {
        null -> null
        is BookmarkFolder.Existing -> destination.name
        is BookmarkFolder.Named -> destination.name
    }
    if (destinationName == row.folder) return null
    return BookmarkAction.Place(
        what = BookmarkSelection.One(row.id),
        to = BookmarkSlot.End(destination),
    )
}

internal fun buildReorderBookmarkAction(
    rows: List<BookmarkRow>,
    index: Int,
    moveUp: Boolean,
): BookmarkAction? {
    if (index !in rows.indices) return null
    val targetIndex = if (moveUp) index - 1 else index + 1
    if (targetIndex !in rows.indices) return null
    val anchorId = rows[targetIndex].id
    val slot = if (moveUp) BookmarkSlot.Before(anchorId) else BookmarkSlot.After(anchorId)
    return BookmarkAction.Place(
        what = BookmarkSelection.One(rows[index].id),
        to = slot,
    )
}

internal fun buildRenameFolderAction(
    from: String,
    to: String,
    existingFolders: List<String> = emptyList(),
): BookmarkAction = BookmarkAction.Place(
    what = BookmarkSelection.Folder(from),
    to = BookmarkSlot.End(resolveBookmarkFolder(to, existingFolders)),
)

internal fun buildDeleteBookmarkAction(id: BookmarkId): BookmarkAction =
    BookmarkAction.Remove(BookmarkSelection.One(id))

internal fun buildDeleteFolderAction(folder: String): BookmarkAction =
    BookmarkAction.Remove(BookmarkSelection.Folder(folder))

internal fun resolveFolderFilter(
    filter: BookmarkFolderFilter,
    list: BookmarksList,
    query: String = "",
): BookmarkFolderFilter = when (filter) {
    BookmarkFolderFilter.All -> BookmarkFolderFilter.All
    BookmarkFolderFilter.Unfiled -> {
        if (query.isNotBlank() || (list.total > 0u && list.sections.isEmpty())) {
            filter
        } else {
            val hasUnfiled = list.sections.any { it.folder == null && it.rows.isNotEmpty() }
            if (hasUnfiled) filter else BookmarkFolderFilter.All
        }
    }
    is BookmarkFolderFilter.Named -> {
        if (filter.name in list.folders) filter else BookmarkFolderFilter.All
    }
}

internal fun filterBookmarkSections(
    sections: List<BookmarkSection>,
    filter: BookmarkFolderFilter,
): List<BookmarkSection> = when (filter) {
    BookmarkFolderFilter.All -> sections
    BookmarkFolderFilter.Unfiled -> sections.filter { it.folder == null }
    is BookmarkFolderFilter.Named -> sections.filter { it.folder == filter.name }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun BookmarksSheet(
    bookmarks: BookmarksList?,
    query: String,
    pictures: MapPictures,
    activeUndo: Undo?,
    notice: String?,
    onQueryChange: (String) -> Unit,
    dismiss: () -> Unit,
    onOpen: (OmniboxPick) -> Unit,
    onBookmarkAction: suspend (BookmarkAction) -> Result<Unit>,
    onUndo: (UndoToken) -> Unit,
    onDismissUndo: (UndoToken) -> Unit,
    onDismissNotice: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val scope = rememberCoroutineScope()
    var filter by remember { mutableStateOf<BookmarkFolderFilter>(BookmarkFolderFilter.All) }
    var dialog by remember { mutableStateOf<BookmarkDialogState>(BookmarkDialogState.None) }
    var inlineError by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(bookmarks, query) {
        if (bookmarks != null) {
            filter = resolveFolderFilter(filter, bookmarks, query)
        }
    }

    val runQuickAction: (BookmarkAction) -> Unit = { action ->
        scope.launch {
            val result = onBookmarkAction(action)
            inlineError = result.exceptionOrNull()?.message
        }
    }

    val defaultNewFolder = when (val active = filter) {
        is BookmarkFolderFilter.Named -> active.name
        else -> ""
    }

    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 4.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val heading = when {
                    bookmarks != null && bookmarks.total > 0u -> "Bookmarks · ${bookmarks.total}"
                    else -> "Bookmarks"
                }
                Text(
                    heading,
                    style = MaterialTheme.typography.titleMedium,
                )
                OutlinedButton(
                    onClick = {
                        inlineError = null
                        dialog = BookmarkDialogState.Add(defaultNewFolder)
                    },
                    modifier = Modifier.semantics { contentDescription = "Add bookmark" },
                ) {
                    Text("Add")
                }
            }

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

            if (bookmarks != null && query.isBlank() && bookmarks.folders.isNotEmpty()) {
                val hasUnfiled = bookmarks.sections.any { it.folder == null && it.rows.isNotEmpty() }
                LazyRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    item(key = "filter:all") {
                        FilterChip(
                            selected = filter == BookmarkFolderFilter.All,
                            onClick = { filter = BookmarkFolderFilter.All },
                            label = { Text("All") },
                        )
                    }
                    if (hasUnfiled) {
                        item(key = "filter:unfiled") {
                            FilterChip(
                                selected = filter == BookmarkFolderFilter.Unfiled,
                                onClick = { filter = BookmarkFolderFilter.Unfiled },
                                label = { Text("Unfiled") },
                            )
                        }
                    }
                    items(bookmarks.folders, key = { "filter:folder:$it" }) { folderName ->
                        FilterChip(
                            selected = filter == BookmarkFolderFilter.Named(folderName),
                            onClick = { filter = BookmarkFolderFilter.Named(folderName) },
                            label = { Text(folderName) },
                        )
                    }
                }
            }

            inlineError?.let { message ->
                Text(
                    message,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.error,
                    modifier = Modifier.padding(horizontal = 4.dp),
                )
            }

            val emptyMessage = bookmarks?.empty
            val visibleSections = remember(bookmarks, filter, query) {
                if (bookmarks == null) emptyList()
                else if (query.isNotBlank()) bookmarks.sections
                else filterBookmarkSections(bookmarks.sections, filter)
            }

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
                    Modifier.fillMaxWidth().heightIn(max = 420.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    visibleSections.forEachIndexed { sectionIndex, section ->
                        val folderName = section.folder
                        if (folderName != null) {
                            item(key = "heading:${section.key}") {
                                FolderSectionHeader(
                                    folder = folderName,
                                    count = section.rows.size,
                                    topPadding = if (sectionIndex == 0) 2.dp else 10.dp,
                                    onRename = {
                                        inlineError = null
                                        dialog = BookmarkDialogState.RenameFolder(folderName)
                                    },
                                    onDelete = {
                                        inlineError = null
                                        runQuickAction(buildDeleteFolderAction(folderName))
                                    },
                                )
                            }
                        } else {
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
                        }

                        itemsIndexed(
                            items = section.rows,
                            key = { _, row -> "${section.key}:${row.id.value}" },
                        ) { index, row ->
                            val canReorder = query.isBlank() && section.rows.size > 1
                            ManagedBookmarkRow(
                                row = row,
                                pictures = pictures,
                                canMoveUp = canReorder && index > 0,
                                canMoveDown = canReorder && index < section.rows.lastIndex,
                                onOpen = { onOpen(row.open) },
                                onEdit = {
                                    inlineError = null
                                    dialog = BookmarkDialogState.Edit(row)
                                },
                                onMoveToFolder = {
                                    inlineError = null
                                    dialog = BookmarkDialogState.MoveBookmark(row)
                                },
                                onMoveUp = {
                                    buildReorderBookmarkAction(section.rows, index, moveUp = true)
                                        ?.let(runQuickAction)
                                },
                                onMoveDown = {
                                    buildReorderBookmarkAction(section.rows, index, moveUp = false)
                                        ?.let(runQuickAction)
                                },
                                onDelete = {
                                    inlineError = null
                                    runQuickAction(buildDeleteBookmarkAction(row.id))
                                },
                            )
                        }
                    }
                }
            }

            if (activeUndo != null) {
                SheetFeedbackBanner(
                    message = activeUndo.message,
                    actionLabel = "Undo",
                    onAction = { onUndo(activeUndo.token) },
                    onDismiss = { onDismissUndo(activeUndo.token) },
                )
            } else if (notice != null) {
                SheetFeedbackBanner(
                    message = notice,
                    actionLabel = null,
                    onAction = null,
                    onDismiss = onDismissNotice,
                )
            }
        }
    }

    val existingFolders = bookmarks?.folders.orEmpty()
    when (val activeDialog = dialog) {
        BookmarkDialogState.None -> {}
        is BookmarkDialogState.Add -> BookmarkEditorDialog(
            titleText = "Add bookmark",
            confirmLabel = "Add",
            initialTitle = "",
            initialUrl = "",
            initialFolder = activeDialog.initialFolder,
            existingFolders = existingFolders,
            onDismiss = { dialog = BookmarkDialogState.None },
            onSubmit = { url, title, folder ->
                onBookmarkAction(buildAddBookmarkAction(url, title, folder, existingFolders))
            },
        )
        is BookmarkDialogState.Edit -> BookmarkEditorDialog(
            titleText = "Edit bookmark",
            confirmLabel = "Save",
            initialTitle = activeDialog.row.title,
            initialUrl = activeDialog.row.url,
            initialFolder = activeDialog.row.folder.orEmpty(),
            existingFolders = existingFolders,
            onDismiss = { dialog = BookmarkDialogState.None },
            onSubmit = { url, title, folder ->
                onBookmarkAction(
                    buildUpdateBookmarkAction(activeDialog.row, url, title, folder, existingFolders),
                )
            },
        )
        is BookmarkDialogState.MoveBookmark -> MoveBookmarkDialog(
            row = activeDialog.row,
            existingFolders = existingFolders,
            onDismiss = { dialog = BookmarkDialogState.None },
            onSubmit = { targetFolder ->
                val action = buildMoveBookmarkAction(activeDialog.row, targetFolder, existingFolders)
                if (action == null) Result.success(Unit)
                else onBookmarkAction(action)
            },
        )
        is BookmarkDialogState.RenameFolder -> RenameFolderDialog(
            folder = activeDialog.folder,
            onDismiss = { dialog = BookmarkDialogState.None },
            onSubmit = { targetFolder ->
                onBookmarkAction(
                    buildRenameFolderAction(activeDialog.folder, targetFolder, existingFolders),
                )
            },
        )
    }
}

@Composable
private fun FolderSectionHeader(
    folder: String,
    count: Int,
    topPadding: androidx.compose.ui.unit.Dp,
    onRename: () -> Unit,
    onDelete: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().padding(top = topPadding, bottom = 2.dp, start = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            "$folder · $count",
            modifier = Modifier.weight(1f),
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = colors.primary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        TextButton(
            onClick = onRename,
            modifier = Modifier.semantics { contentDescription = "Rename folder $folder" },
        ) {
            Text("Rename")
        }
        TextButton(
            onClick = onDelete,
            modifier = Modifier.semantics { contentDescription = "Delete folder $folder" },
        ) {
            Text("Delete", color = colors.error)
        }
    }
}

@Composable
private fun ManagedBookmarkRow(
    row: BookmarkRow,
    pictures: MapPictures,
    canMoveUp: Boolean,
    canMoveDown: Boolean,
    onOpen: () -> Unit,
    onEdit: () -> Unit,
    onMoveToFolder: () -> Unit,
    onMoveUp: () -> Unit,
    onMoveDown: () -> Unit,
    onDelete: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    var menuExpanded by remember { mutableStateOf(false) }
    val subtitle = listOfNotNull(
        row.folder?.takeIf { it.isNotBlank() },
        row.site.takeIf { it.isNotBlank() && it != row.label },
    ).joinToString(" · ")

    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.fillMaxWidth()
                .heightIn(min = 56.dp)
                .combinedClickable(
                    onClick = onOpen,
                    onLongClick = { menuExpanded = true },
                )
                .semantics {
                    customActions = listOf(
                        CustomAccessibilityAction("Bookmark actions") {
                            menuExpanded = true
                            true
                        },
                    )
                }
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
            Box {
                Surface(
                    onClick = { menuExpanded = true },
                    modifier = Modifier.size(48.dp).semantics {
                        contentDescription = "Actions for ${row.label}"
                    },
                    color = Color.Transparent,
                    shape = RoundedCornerShape(12.dp),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Text("⋯", style = MaterialTheme.typography.titleMedium)
                    }
                }
                DropdownMenu(
                    expanded = menuExpanded,
                    onDismissRequest = { menuExpanded = false },
                ) {
                    DropdownMenuItem(
                        text = { Text("Edit") },
                        onClick = {
                            menuExpanded = false
                            onEdit()
                        },
                    )
                    DropdownMenuItem(
                        text = { Text("Move to folder") },
                        onClick = {
                            menuExpanded = false
                            onMoveToFolder()
                        },
                    )
                    if (canMoveUp) {
                        DropdownMenuItem(
                            text = { Text("Move up") },
                            onClick = {
                                menuExpanded = false
                                onMoveUp()
                            },
                        )
                    }
                    if (canMoveDown) {
                        DropdownMenuItem(
                            text = { Text("Move down") },
                            onClick = {
                                menuExpanded = false
                                onMoveDown()
                            },
                        )
                    }
                    DropdownMenuItem(
                        text = { Text("Delete", color = colors.error) },
                        onClick = {
                            menuExpanded = false
                            onDelete()
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun SheetFeedbackBanner(
    message: String,
    actionLabel: String?,
    onAction: (() -> Unit)?,
    onDismiss: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.inverseSurface,
        contentColor = colors.inverseOnSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(start = 14.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                message,
                modifier = Modifier.weight(1f),
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (actionLabel != null && onAction != null) {
                TextButton(onClick = onAction) {
                    Text(actionLabel, color = colors.inversePrimary, fontWeight = FontWeight.SemiBold)
                }
            }
            Surface(
                onClick = onDismiss,
                modifier = Modifier.size(40.dp).semantics { contentDescription = "Dismiss message" },
                color = Color.Transparent,
                shape = RoundedCornerShape(10.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Text("×", style = MaterialTheme.typography.titleMedium, color = colors.inverseOnSurface)
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FolderPickChips(
    selectedFolder: String,
    existingFolders: List<String>,
    onPick: (String) -> Unit,
) {
    if (existingFolders.isEmpty()) return
    val normalized = selectedFolder.trim()
    val exactMatch = selectedFolder in existingFolders
    FlowRow(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        FilterChip(
            selected = normalized.isEmpty(),
            onClick = { onPick("") },
            label = { Text("Unfiled") },
        )
        existingFolders.forEach { folder ->
            FilterChip(
                selected = if (exactMatch) selectedFolder == folder else normalized == folder,
                onClick = { onPick(folder) },
                label = { Text(folder) },
            )
        }
    }
}

@Composable
private fun BookmarkEditorDialog(
    titleText: String,
    confirmLabel: String,
    initialTitle: String,
    initialUrl: String,
    initialFolder: String,
    existingFolders: List<String>,
    onDismiss: () -> Unit,
    onSubmit: suspend (url: String, title: String, folder: String) -> Result<Unit>,
) {
    val colors = MaterialTheme.colorScheme
    val scope = rememberCoroutineScope()
    var title by remember { mutableStateOf(initialTitle) }
    var url by remember { mutableStateOf(initialUrl) }
    var folder by remember { mutableStateOf(initialFolder) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    var submitting by remember { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = { if (!submitting) onDismiss() },
        title = { Text(titleText) },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = title,
                    onValueChange = { title = it },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Title") },
                    singleLine = true,
                )
                OutlinedTextField(
                    value = url,
                    onValueChange = {
                        url = it
                        errorMessage = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Address") },
                    placeholder = { Text("https://example.com") },
                    singleLine = true,
                    isError = errorMessage != null,
                )
                OutlinedTextField(
                    value = folder,
                    onValueChange = { folder = it },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Folder (optional)") },
                    placeholder = { Text("New or existing folder") },
                    singleLine = true,
                )
                FolderPickChips(
                    selectedFolder = folder,
                    existingFolders = existingFolders,
                    onPick = { folder = it },
                )
                errorMessage?.let { message ->
                    Text(
                        message,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.error,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !submitting && url.isNotBlank(),
                onClick = {
                    submitting = true
                    errorMessage = null
                    scope.launch {
                        val result = onSubmit(url, title, folder)
                        submitting = false
                        result.fold(
                            onSuccess = { onDismiss() },
                            onFailure = { error ->
                                errorMessage = error.message ?: "Could not save bookmark."
                            },
                        )
                    }
                },
            ) {
                Text(confirmLabel)
            }
        },
        dismissButton = {
            TextButton(enabled = !submitting, onClick = onDismiss) {
                Text("Cancel")
            }
        },
    )
}

@Composable
private fun MoveBookmarkDialog(
    row: BookmarkRow,
    existingFolders: List<String>,
    onDismiss: () -> Unit,
    onSubmit: suspend (targetFolder: String) -> Result<Unit>,
) {
    val colors = MaterialTheme.colorScheme
    val scope = rememberCoroutineScope()
    var folder by remember { mutableStateOf(row.folder.orEmpty()) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    var submitting by remember { mutableStateOf(false) }

    val pendingMove = buildMoveBookmarkAction(row, folder, existingFolders)

    AlertDialog(
        onDismissRequest = { if (!submitting) onDismiss() },
        title = { Text("Move bookmark") },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    row.label,
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                OutlinedTextField(
                    value = folder,
                    onValueChange = {
                        folder = it
                        errorMessage = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Destination folder") },
                    placeholder = { Text("Leave blank for Unfiled") },
                    singleLine = true,
                )
                FolderPickChips(
                    selectedFolder = folder,
                    existingFolders = existingFolders,
                    onPick = { folder = it },
                )
                errorMessage?.let { message ->
                    Text(
                        message,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.error,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !submitting && pendingMove != null,
                onClick = {
                    submitting = true
                    errorMessage = null
                    scope.launch {
                        val result = onSubmit(folder)
                        submitting = false
                        result.fold(
                            onSuccess = { onDismiss() },
                            onFailure = { error ->
                                errorMessage = error.message ?: "Could not move bookmark."
                            },
                        )
                    }
                },
            ) {
                Text("Move")
            }
        },
        dismissButton = {
            TextButton(enabled = !submitting, onClick = onDismiss) {
                Text("Cancel")
            }
        },
    )
}

@Composable
private fun RenameFolderDialog(
    folder: String,
    onDismiss: () -> Unit,
    onSubmit: suspend (targetFolder: String) -> Result<Unit>,
) {
    val colors = MaterialTheme.colorScheme
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf(folder) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    var submitting by remember { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = { if (!submitting) onDismiss() },
        title = { Text("Rename folder") },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                OutlinedTextField(
                    value = name,
                    onValueChange = {
                        name = it
                        errorMessage = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text("Folder name") },
                    placeholder = { Text("Leave blank to unfile") },
                    singleLine = true,
                    isError = errorMessage != null,
                )
                Text(
                    "Leave blank to move bookmarks to Unfiled, or enter an existing folder name to merge.",
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                )
                errorMessage?.let { message ->
                    Text(
                        message,
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.error,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !submitting,
                onClick = {
                    submitting = true
                    errorMessage = null
                    scope.launch {
                        val result = onSubmit(name)
                        submitting = false
                        result.fold(
                            onSuccess = { onDismiss() },
                            onFailure = { error ->
                                errorMessage = error.message ?: "Could not rename folder."
                            },
                        )
                    }
                },
            ) {
                Text("Rename")
            }
        },
        dismissButton = {
            TextButton(enabled = !submitting, onClick = onDismiss) {
                Text("Cancel")
            }
        },
    )
}
