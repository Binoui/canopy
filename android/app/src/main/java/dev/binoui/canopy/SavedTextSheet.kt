package dev.binoui.canopy

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.CaptureId
import uniffi.canopy_android.CaptureKind
import uniffi.canopy_android.SavedCaptureSummary
import uniffi.canopy_android.SavedTextView

internal fun savedCaptureChipLabel(item: SavedCaptureSummary): String =
    if (item.kind == CaptureKind.SELECTION) "Selection · ${item.`when`}" else item.`when`

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SavedTextSheet(
    view: SavedTextView?,
    loading: Boolean,
    dismiss: () -> Unit,
    onSelectCapture: (CaptureId) -> Unit,
    onCopy: (String) -> Unit,
    onOpenLive: (CaptureId) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            when {
                loading -> {
                    Box(
                        Modifier.fillMaxWidth().heightIn(min = 160.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        CircularProgressIndicator()
                    }
                }
                view == null -> {
                    Text(
                        "Saved text",
                        style = MaterialTheme.typography.titleLarge,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        "This saved text is no longer available.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.onSurfaceVariant,
                    )
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                    ) {
                        TextButton(onClick = dismiss) { Text("Close") }
                    }
                }
                else -> {
                    val selected = view.selected
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            view.pageTitle,
                            style = MaterialTheme.typography.titleLarge,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        val kindPrefix = if (selected.kind == CaptureKind.SELECTION) "Selection · " else ""
                        Text(
                            "${view.site} · $kindPrefix${selected.`when`}",
                            style = MaterialTheme.typography.bodySmall,
                            color = colors.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (view.items.size > 1) {
                        LazyRow(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            items(view.items, key = { it.id.value }) { item ->
                                FilterChip(
                                    selected = item.id == selected.id,
                                    onClick = { if (item.id != selected.id) onSelectCapture(item.id) },
                                    label = { Text(savedCaptureChipLabel(item), maxLines = 1) },
                                )
                            }
                        }
                    }
                    HorizontalDivider()
                    SelectionContainer(
                        Modifier.fillMaxWidth().weight(1f, fill = false).heightIn(max = 420.dp),
                    ) {
                        Column(
                            Modifier.fillMaxWidth()
                                .verticalScroll(rememberScrollState())
                                .padding(vertical = 6.dp),
                        ) {
                            Text(
                                selected.text,
                                style = MaterialTheme.typography.bodyLarge,
                                color = colors.onSurface,
                            )
                        }
                    }
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        OutlinedButton(onClick = { onCopy(selected.text) }) {
                            Text("Copy")
                        }
                        Button(
                            onClick = {
                                dismiss()
                                onOpenLive(selected.id)
                            },
                        ) {
                            Text("Open live page")
                        }
                    }
                }
            }
        }
    }
}
