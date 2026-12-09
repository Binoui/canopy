package dev.binoui.canopy

import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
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
import uniffi.canopy_android.LibraryList
import uniffi.canopy_android.LibraryPlace
import uniffi.canopy_android.LibraryRow

internal enum class ForestTab { Open, Shelf, History }

@Composable
internal fun ForestHeader(
    tab: ForestTab,
    openAsList: Boolean,
    onTab: (ForestTab) -> Unit,
    onToggleOpenList: (Boolean) -> Unit,
    onSettings: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Row(
        modifier.fillMaxWidth().height(MapHeaderHeight).padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        SingleChoiceSegmentedButtonRow(Modifier.weight(1f)) {
            ForestTab.entries.forEachIndexed { index, entry ->
                SegmentedButton(
                    selected = tab == entry,
                    onClick = { onTab(entry) },
                    shape = SegmentedButtonDefaults.itemShape(index = index, count = ForestTab.entries.size),
                    icon = {},
                    label = {
                        Text(
                            entry.name,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                )
            }
        }
        if (tab == ForestTab.Open) {
            val toggleDescription = if (openAsList) "Switch to map view" else "Switch to list view"
            Surface(
                onClick = { onToggleOpenList(!openAsList) },
                modifier = Modifier.heightIn(min = 48.dp).semantics { contentDescription = toggleDescription },
                color = colors.surfaceContainerHigh,
                contentColor = colors.onSurface,
                shape = RoundedCornerShape(14.dp),
            ) {
                Box(Modifier.padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                    Text(
                        if (openAsList) "Map" else "List",
                        style = MaterialTheme.typography.labelLarge,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
        Surface(
            onClick = onSettings,
            modifier = Modifier.size(48.dp).semantics { contentDescription = "Settings" },
            color = Color.Transparent,
            contentColor = colors.onSurface,
            shape = RoundedCornerShape(12.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text("⚙", style = MaterialTheme.typography.titleLarge)
            }
        }
    }
}

@Composable
internal fun LibraryScreen(
    library: LibraryList?,
    query: String,
    pictures: MapPictures,
    onQueryChange: (String) -> Unit,
    onMore: () -> Unit,
    onOpen: (LibraryRow) -> Unit,
    onActions: (LibraryRow) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val placeholderText = when (library?.place) {
        LibraryPlace.SHELF -> "Search saved trees"
        LibraryPlace.HISTORY -> "Search history"
        null -> "Search trees"
    }

    Column(modifier.fillMaxSize()) {
        OutlinedTextField(
            value = query,
            onValueChange = onQueryChange,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            placeholder = { Text(placeholderText) },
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
        Box(Modifier.weight(1f).fillMaxWidth()) {
            val emptyMessage = library?.empty
            when {
                library == null -> CircularProgressIndicator(Modifier.align(Alignment.Center))
                emptyMessage != null -> Text(
                    emptyMessage,
                    Modifier.align(Alignment.Center).padding(24.dp),
                    color = colors.onSurfaceVariant,
                )
                else -> LazyColumn(
                    Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 16.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    library.sections.forEachIndexed { sectionIndex, section ->
                        section.heading?.let { heading ->
                            item(key = "heading:${section.key}") {
                                Text(
                                    heading,
                                    Modifier.padding(
                                        top = if (sectionIndex == 0) 4.dp else 12.dp,
                                        bottom = 2.dp,
                                        start = 4.dp,
                                    ),
                                    style = MaterialTheme.typography.labelLarge,
                                    fontWeight = FontWeight.SemiBold,
                                    color = colors.primary,
                                )
                            }
                        }
                        items(section.rows, key = { "${section.key}:${it.tree.id.rootUlid}" }) { row ->
                            LibraryRowCard(
                                row = row,
                                place = library.place,
                                pictures = pictures,
                                onOpen = { onOpen(row) },
                                onActions = { onActions(row) },
                            )
                        }
                    }
                    if (library.more) {
                        item(key = "more") {
                            Box(Modifier.fillMaxWidth().padding(top = 8.dp), contentAlignment = Alignment.Center) {
                                OutlinedButton(onClick = onMore) {
                                    Text("Show more")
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
private fun LibraryRowCard(
    row: LibraryRow,
    place: LibraryPlace,
    pictures: MapPictures,
    onOpen: () -> Unit,
    onActions: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val pagesText = if (row.pages == 1u) "1 page" else "${row.pages} pages"
    val metadata = buildList {
        add(pagesText)
        if (place == LibraryPlace.SHELF && row.waiting > 0u) add("${row.waiting} waiting")
        if (row.sites.isNotBlank()) add(row.sites)
        if (row.`when`.isNotBlank()) add(row.`when`)
    }.joinToString(" · ")

    Surface(
        modifier = Modifier.fillMaxWidth(),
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
            SiteIcon(pictures, row.tree.site, 36.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    row.tree.name,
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
                if (place == LibraryPlace.SHELF) {
                    row.openOn?.takeIf { it.isNotBlank() }?.let { deviceName ->
                        OpenOnDeviceBadge(deviceName)
                    }
                }
                row.hit?.let { hit ->
                    Text(
                        "Match: ${hit.name.ifBlank { hit.site }}",
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.primary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Surface(
                onClick = onActions,
                modifier = Modifier.size(48.dp).semantics {
                    contentDescription = "Tree actions for ${row.tree.name}"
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
