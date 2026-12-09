package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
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
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.OmniboxGroup
import uniffi.canopy_android.OmniboxIcon
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.OmniboxQuery
import uniffi.canopy_android.OmniboxRow

internal val addressKeyboard = KeyboardOptions(
    autoCorrectEnabled = false,
    keyboardType = KeyboardType.Uri,
    imeAction = ImeAction.Go,
)

internal fun omniboxQueryText(url: String, edited: Boolean, currentText: String): String =
    if (edited || url.isEmpty()) currentText else ""

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AddressSheet(
    browser: BrowserController,
    url: String,
    newTreeOnly: Boolean,
    frameRevision: Long,
    dismiss: () -> Unit,
    onOpenBookmarks: () -> Unit,
    onPick: (OmniboxPick) -> Unit,
    onSubmit: (OmniboxQuery) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    var address by rememberSaveable(url, stateSaver = TextFieldValue.Saver) {
        mutableStateOf(TextFieldValue(url, TextRange(0, url.length)))
    }
    var edited by rememberSaveable(url) { mutableStateOf(url.isEmpty()) }
    var scope by rememberSaveable(newTreeOnly) {
        mutableStateOf(if (newTreeOnly) AddressScope.NEW_TREE else AddressScope.THIS_TREE)
    }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val liveQuery = OmniboxQuery(omniboxQueryText(url, edited, address.text), scope)
    val published by browser.omnibox.collectAsState()
    val result = published?.result

    LaunchedEffect(liveQuery, frameRevision) {
        browser.readOmnibox(liveQuery)
    }
    DisposableEffect(Unit) {
        onDispose { browser.clearOmnibox() }
    }

    val submit = {
        if (address.text.isNotBlank()) {
            keyboard?.hide()
            onSubmit(OmniboxQuery(address.text, scope))
        }
    }

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                Modifier.fillMaxWidth().padding(start = 4.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    if (newTreeOnly) "New tree" else "Search or go to",
                    style = MaterialTheme.typography.titleMedium,
                )
                TextButton(
                    onClick = {
                        keyboard?.hide()
                        onOpenBookmarks()
                    },
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text("Bookmarks")
                }
            }
            OutlinedTextField(
                value = address,
                onValueChange = { next ->
                    if (next.text != address.text) edited = true
                    address = next
                },
                modifier = Modifier.fillMaxWidth().focusRequester(focus),
                label = { Text("Search or type a web address") },
                singleLine = true,
                keyboardOptions = addressKeyboard,
                keyboardActions = KeyboardActions(onGo = { submit() }),
                shape = RoundedCornerShape(18.dp),
                trailingIcon = if (address.text.isNotEmpty()) {
                    {
                        Surface(
                            onClick = {
                                address = TextFieldValue("")
                                edited = true
                            },
                            modifier = Modifier.size(48.dp).semantics { contentDescription = "Clear address" },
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
            if (!newTreeOnly) {
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    SegmentedButton(
                        selected = scope == AddressScope.THIS_TREE,
                        onClick = { scope = AddressScope.THIS_TREE },
                        shape = SegmentedButtonDefaults.itemShape(index = 0, count = 2),
                        label = { Text("In this tree", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    )
                    SegmentedButton(
                        selected = scope == AddressScope.NEW_TREE,
                        onClick = { scope = AddressScope.NEW_TREE },
                        shape = SegmentedButtonDefaults.itemShape(index = 1, count = 2),
                        label = { Text("New tree", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    )
                }
            }
            result?.inputHint?.takeIf { it.isNotBlank() }?.let { hint ->
                Text(
                    hint,
                    modifier = Modifier.padding(horizontal = 4.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.error,
                )
            }
            val sections = result?.sections.orEmpty()
            if (sections.isNotEmpty()) {
                LazyColumn(
                    Modifier.fillMaxWidth().weight(1f, fill = false).heightIn(max = 360.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    sections.forEachIndexed { sectionIndex, section ->
                        item(key = "section:${section.group}:${section.heading}") {
                            Row(
                                Modifier.fillMaxWidth().padding(
                                    start = 4.dp,
                                    top = if (sectionIndex == 0) 2.dp else 8.dp,
                                    bottom = 2.dp,
                                ),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    section.heading,
                                    style = MaterialTheme.typography.labelLarge,
                                    fontWeight = FontWeight.SemiBold,
                                    color = colors.primary,
                                )
                                val showAllBookmarks = section.group == OmniboxGroup.BOOKMARKS &&
                                    (!edited || address.text.isBlank()) &&
                                    result != null &&
                                    result.bookmarkCount > section.rows.size.toUInt()
                                if (showAllBookmarks) {
                                    TextButton(
                                        onClick = {
                                            keyboard?.hide()
                                            onOpenBookmarks()
                                        },
                                        modifier = Modifier.heightIn(min = 48.dp),
                                        contentPadding = PaddingValues(horizontal = 8.dp),
                                    ) {
                                        Text("All (${result.bookmarkCount})")
                                    }
                                }
                            }
                        }
                        items(section.rows, key = { "${section.group}:${it.key}" }) { row ->
                            OmniboxRowItem(
                                row = row,
                                pictures = browser.pictures,
                                onClick = {
                                    keyboard?.hide()
                                    onPick(row.pick)
                                },
                            )
                        }
                    }
                }
            }
            Button(
                onClick = submit,
                enabled = address.text.isNotBlank(),
                modifier = Modifier.align(Alignment.End),
            ) {
                Text("Go")
            }
        }
        LaunchedEffect(Unit) { focus.requestFocus() }
    }
}

@Composable
private fun OmniboxRowItem(
    row: OmniboxRow,
    pictures: MapPictures,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val container = if (row.isDefault) colors.primaryContainer else colors.surfaceContainerLow
    val content = if (row.isDefault) colors.onPrimaryContainer else colors.onSurface
    val subtitleColor = if (row.isDefault) content.copy(alpha = 0.8f) else colors.onSurfaceVariant

    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
        color = container,
        contentColor = content,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OmniboxIconView(row.icon, pictures, 32.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    row.title,
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                row.subtitle?.takeIf { it.isNotBlank() }?.let { subtitle ->
                    Text(
                        subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = subtitleColor,
                        maxLines = if (row.icon is OmniboxIcon.Saved) 2 else 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
internal fun OmniboxIconView(
    icon: OmniboxIcon,
    pictures: MapPictures,
    size: Dp,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    when (icon) {
        is OmniboxIcon.Site -> Box(modifier.size(size)) {
            SiteIcon(pictures, icon.site, size)
            if (icon.waiting) {
                Box(
                    Modifier
                        .size(10.dp)
                        .align(Alignment.BottomEnd)
                        .clip(CircleShape)
                        .background(colors.primary)
                        .border(1.5.dp, colors.surface, CircleShape),
                )
            }
        }
        is OmniboxIcon.Path -> Box(modifier.size(size)) {
            val paired = size * 0.68f
            SiteIcon(pictures, icon.first, paired, Modifier.align(Alignment.TopStart))
            SiteIcon(pictures, icon.second, paired, Modifier.align(Alignment.BottomEnd))
        }
        OmniboxIcon.Web -> Surface(
            modifier.size(size),
            color = colors.surfaceContainerHigh,
            contentColor = colors.primary,
            shape = RoundedCornerShape(9.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text("↗", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
            }
        }
        OmniboxIcon.Search -> Surface(
            modifier.size(size),
            color = colors.surfaceContainerHigh,
            contentColor = colors.primary,
            shape = RoundedCornerShape(9.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text("⌕", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
            }
        }
        OmniboxIcon.Saved -> Surface(
            modifier.size(size),
            color = colors.surfaceContainerHigh,
            contentColor = colors.primary,
            shape = RoundedCornerShape(9.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text("¶", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
            }
        }
    }
}
