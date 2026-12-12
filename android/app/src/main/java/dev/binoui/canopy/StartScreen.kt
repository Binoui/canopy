package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.OmniboxQuery
import uniffi.canopy_android.PageId
import uniffi.canopy_android.ShelfCard
import uniffi.canopy_android.Showing
import uniffi.canopy_android.StartScreenData
import uniffi.canopy_android.SuggestionCard
import uniffi.canopy_android.SuggestionKeep
import uniffi.canopy_android.SuggestionKey
import uniffi.canopy_android.TreeAct
import uniffi.canopy_android.TreeId

internal enum class StartMode { Branch, NewTree, Edit }

@Composable
internal fun StartScreen(
    data: StartScreenData?,
    browser: BrowserController,
    mode: StartMode,
    showing: Showing?,
    revision: ULong,
    onCancel: () -> Unit,
    onSubmit: (OmniboxQuery) -> Unit,
    onPick: (OmniboxPick) -> Unit,
    onOpenShelfTree: (TreeId) -> Unit,
    onShelfTreeActions: (TreeId) -> Unit,
    onContinueElsewhere: (TreeId) -> Unit,
    onOpenElsewherePage: (TreeId, PageId) -> Unit,
    onKeepSuggestion: (SuggestionKeep) -> Unit,
    onDeclineSuggestion: (SuggestionKey) -> Unit,
    onOpenShelf: () -> Unit,
    onOpenHistory: () -> Unit,
    onOpenBookmarks: (AddressScope) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val pictures = browser.pictures
    val keyboard = LocalSoftwareKeyboardController.current
    val focus = remember { FocusRequester() }
    val page = showing?.page
    val tree = showing?.tree
    val url = remember { if (mode == StartMode.Edit) activePageUrl(showing) else "" }
    var address by rememberSaveable(stateSaver = TextFieldValue.Saver) {
        mutableStateOf(TextFieldValue(url, TextRange(0, url.length)))
    }
    var edited by rememberSaveable { mutableStateOf(url.isEmpty()) }
    var newTree by rememberSaveable { mutableStateOf(mode == StartMode.NewTree) }
    var from by rememberSaveable { mutableStateOf(if (mode == StartMode.Edit) page?.id?.ulid else null) }
    var choosing by rememberSaveable { mutableStateOf(false) }
    // A sheet may temporarily borrow the shared panel while the draft remains open.
    var lastStart by remember { mutableStateOf<StartScreenData?>(null) }
    LaunchedEffect(data) { if (data != null) lastStart = data }
    val start = data ?: lastStart
    val pins = start?.pins.orEmpty().filter { it.id != page?.id }
    val source = if (from == page?.id?.ulid) page else pins.find { it.id.ulid == from }
    val scope = when {
        tree == null || newTree -> AddressScope.NewTree
        mode == StartMode.Edit && from != null && from == page?.id?.ulid -> AddressScope.ThisTree
        else -> AddressScope.Branch(tree.id, from?.let(::PageId))
    }
    val query = OmniboxQuery(omniboxQueryText(url, edited, address.text), scope)
    val published by browser.omnibox.collectAsState()
    val result = published?.takeIf { it.query == query }?.result
    val typing = query.text.isNotBlank()
    val list = rememberLazyListState()
    LaunchedEffect(query, revision) {
        if (typing) browser.readOmnibox(query) else browser.clearOmnibox()
    }
    LaunchedEffect(typing, choosing) { list.scrollToItem(0) }
    DisposableEffect(Unit) { onDispose { browser.clearOmnibox() } }
    fun submit() {
        if (address.text.isBlank()) {
            focus.requestFocus()
            keyboard?.show()
        } else {
            keyboard?.hide()
            onSubmit(OmniboxQuery(address.text, scope))
        }
    }
    fun navigate(target: String) {
        keyboard?.hide()
        onPick(OmniboxPick.Navigate(target, scope))
    }

    LazyColumn(
        state = list,
        modifier = Modifier.fillMaxSize().background(colors.surface),
        contentPadding = PaddingValues(horizontal = 18.dp, vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        item(key = "address") {
            Column(Modifier.widthIn(max = 540.dp).fillMaxWidth()) {
                if (showing != null) {
                    Row(
                        Modifier.heightIn(min = 48.dp).clickable(onClick = onCancel),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Mark(Glyph.Back, 20.dp, colors.onSurfaceVariant)
                        Text(page?.displayName ?: "Back", maxLines = 1, overflow = TextOverflow.Ellipsis,
                            color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
                    }
                }
                if (mode != StartMode.Edit || showing == null) {
                    Row(
                        Modifier.fillMaxWidth().padding(top = if (showing == null) 60.dp else 22.dp, bottom = 26.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Mark(Glyph.Canopy, 40.dp, colors.primary)
                        Text("Canopy", fontSize = 36.sp, letterSpacing = (-1.5).sp, fontWeight = FontWeight.SemiBold)
                    }
                }
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(CircleShape)
                        .background(colors.surfaceContainerHigh).padding(start = 16.dp, end = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Mark(Glyph.Search, 21.dp, colors.onSurfaceVariant)
                    BasicTextField(
                        value = address,
                        onValueChange = { next ->
                            if (next.text != address.text) { edited = true; choosing = false }
                            address = next
                        },
                        modifier = Modifier.weight(1f).focusRequester(focus).heightIn(min = 48.dp)
                            .semantics { contentDescription = "Search or type a web address" },
                        textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
                        cursorBrush = SolidColor(colors.primary),
                        singleLine = true,
                        keyboardOptions = addressKeyboard,
                        keyboardActions = KeyboardActions(onGo = { submit() }),
                        decorationBox = { field ->
                            Box(contentAlignment = Alignment.CenterStart) {
                                if (address.text.isEmpty()) Text("Search or type an address", color = colors.onSurfaceVariant,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 15.sp)
                                field()
                            }
                        },
                    )
                    if (address.text.isNotEmpty()) MarkButton(Glyph.Close, "Clear address", {
                        address = TextFieldValue()
                        edited = true
                        focus.requestFocus()
                    })
                    MarkButton(Glyph.Arrow, "Go", ::submit, selected = address.text.isNotBlank())
                }
                if (mode == StartMode.Edit) LaunchedEffect(Unit) { focus.requestFocus() }
                if (tree != null && page != null) {
                    Row(Modifier.fillMaxWidth().padding(top = 9.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ScopeButton(
                            source?.displayName ?: "New branch", Glyph.Branch, !newTree, Modifier.weight(1.3f),
                            if (choosing) Glyph.Up else Glyph.Down,
                        ) {
                            choosing = !newTree && !choosing
                            newTree = false
                            if (choosing) keyboard?.hide()
                        }
                        ScopeButton("New tree", Glyph.Tree, newTree, Modifier.weight(1f)) {
                            newTree = true
                            choosing = false
                        }
                    }
                }
            }
        }
        if (choosing && page != null && tree != null) {
            item {
                StartSectionHeading("Start in ${tree.name}")
                StartLink("New branch", "At the top of this tree", selected = from == null,
                    leading = { Mark(Glyph.Branch) }) { from = null; choosing = false }
                StartLink(page.displayName, "From this page", selected = from == page.id.ulid,
                    leading = { SiteIcon(pictures, page.site, 23.dp) }) { from = page.id.ulid; choosing = false }
                if (pins.isNotEmpty()) StartSectionHeading("From a pin")
            }
            items(pins, key = { "pin:${it.id.ulid}" }) { pin ->
                StartLink(pin.displayName, null, selected = from == pin.id.ulid,
                    leading = { SiteIcon(pictures, pin.site, 23.dp) }) { from = pin.id.ulid; choosing = false }
            }
            return@LazyColumn
        }
        if (typing) {
            result?.inputHint?.let { hint -> item { Text(hint, color = colors.error) } }
            result?.sections.orEmpty().forEach { section ->
                item { StartSectionHeading(section.heading) }
                items(section.rows, key = { "${section.group}:${it.key}" }) { row ->
                    OmniboxRowItem(row, pictures) { keyboard?.hide(); onPick(row.pick) }
                }
            }
            return@LazyColumn
        }
        val continuations = start?.continuations.orEmpty()
        if (continuations.isNotEmpty()) {
            item(key = "continue") {
                ContinueSection(
                    cards = continuations,
                    pictures = pictures,
                    open = { tree, id ->
                        keyboard?.hide()
                        onOpenElsewherePage(tree, id)
                    },
                    save = { tree, text -> browser.send(BrowserInput.TreeAct(tree, TreeAct.Note(text))) },
                )
            }
        }
        val bookmarks = start?.bookmarks.orEmpty()
        if (bookmarks.isNotEmpty()) {
            item {
                Column(Modifier.widthIn(max = 540.dp).padding(top = 12.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Text("Bookmarks", Modifier.weight(1f).padding(start = 4.dp), style = MaterialTheme.typography.labelLarge,
                            color = colors.onSurfaceVariant)
                        TextButton(onClick = { onOpenBookmarks(scope) }) { Text("All (${bookmarks.size})") }
                    }
                    Row(Modifier.fillMaxWidth()) {
                        bookmarks.take(4).forEach { bookmark ->
                            Column(
                                Modifier.weight(1f).clip(RoundedCornerShape(14.dp)).clickable { navigate(bookmark.url) }
                                    .padding(horizontal = 3.dp, vertical = 4.dp),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Box(Modifier.size(50.dp).background(colors.surfaceContainerHigh, CircleShape),
                                    contentAlignment = Alignment.Center) {
                                    SiteIcon(pictures, bookmark.site, 24.dp)
                                }
                                Text(bookmark.label, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                        if (bookmarks.size < 4) Spacer(Modifier.weight((4 - bookmarks.size).toFloat()))
                    }
                }
            }
        }
        val recent = start?.recent.orEmpty()
        if (recent.isNotEmpty()) {
            item { StartSectionHeading("Recently visited") }
            items(recent, key = { "recent:${it.id.ulid}" }) { row ->
                StartLink(row.displayName, row.site, leading = { SiteIcon(pictures, row.site, 23.dp) }) { navigate(row.url) }
            }
        }
        item {
            Row(Modifier.widthIn(max = 540.dp).fillMaxWidth().padding(top = 14.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
                if (bookmarks.isEmpty()) TextButton(onClick = { onOpenBookmarks(scope) }) { Text("Bookmarks") }
                TextButton(onClick = onOpenShelf) { Text("Shelf") }
                TextButton(onClick = onOpenHistory) { Text("History") }
            }
        }

        val elsewhere = start?.elsewhere.orEmpty()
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

        val shelf = start?.shelf.orEmpty()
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

        val suggestions = start?.suggestions.orEmpty()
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

    }
}

@Composable
private fun ScopeButton(
    name: String,
    glyph: Glyph,
    active: Boolean,
    modifier: Modifier,
    arrow: Glyph? = null,
    click: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val ink = if (active) colors.primary else colors.onSurface
    Row(
        modifier.heightIn(min = 48.dp).clip(CircleShape)
            .background(if (active) colors.primaryContainer else colors.surfaceContainerHigh)
            .clickable(onClick = click).semantics { selected = active }.padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(7.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(glyph, 18.dp, ink)
        Text(name, Modifier.weight(1f, fill = false), color = ink, maxLines = 1, overflow = TextOverflow.Ellipsis,
            fontWeight = FontWeight.Medium, fontSize = 14.sp)
        if (arrow != null) Mark(arrow, 15.dp, ink)
    }
}

@Composable
private fun StartLink(
    name: String,
    detail: String?,
    selected: Boolean? = null,
    leading: @Composable () -> Unit,
    click: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Row(
        Modifier.widthIn(max = 540.dp).fillMaxWidth().heightIn(min = 52.dp)
            .clip(RoundedCornerShape(12.dp)).clickable(onClick = click).padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        leading()
        ShortLabel(name, detail, Modifier.weight(1f))
        if (selected == true) Mark(Glyph.Check, 18.dp, colors.primary)
        if (selected == null) Mark(Glyph.Outward, 18.dp, colors.onSurfaceVariant)
    }
}

@Composable
private fun StartSectionHeading(title: String) {
    Text(
        title,
        modifier = Modifier.widthIn(max = 540.dp).fillMaxWidth().padding(top = 18.dp, start = 4.dp),
        style = MaterialTheme.typography.labelLarge,
        fontWeight = FontWeight.Medium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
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
