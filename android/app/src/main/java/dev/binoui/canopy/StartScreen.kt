package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.runtime.saveable.listSaver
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
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.NamedSession
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.OmniboxQuery
import uniffi.canopy_android.PageId
import uniffi.canopy_android.ShelfCard
import uniffi.canopy_android.Showing
import uniffi.canopy_android.StartScreenData
import uniffi.canopy_android.SuggestionCard
import uniffi.canopy_android.SuggestionKeep
import uniffi.canopy_android.SuggestionKey
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TreeAct
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.WorkspaceAction

private data class Shortcut(val url: String, val site: String, val title: String)

internal enum class StartMode { NewTab, NewTree, Branch, Edit }

internal data class StartRequest(
    val mode: StartMode,
    val target: TreeBadge?,
    val returnLevel: ZoomLevel,
    val returnToTabs: Boolean,
) {
    companion object {
        val saver = listSaver<StartRequest?, Any>(
            save = { request ->
                if (request == null) emptyList() else buildList {
                    add(request.mode.name)
                    add(request.returnLevel.name)
                    add(request.returnToTabs)
                    request.target?.let { add(it.id.rootUlid); add(it.name); add(it.site) }
                }
            },
            restore = { values ->
                StartRequest(
                    StartMode.valueOf(values[0] as String),
                    if (values.size > 3) TreeBadge(TreeId(values[3] as String), values[4] as String, values[5] as String) else null,
                    ZoomLevel.valueOf(values[1] as String),
                    values[2] as Boolean,
                )
            },
        )
    }
}

internal fun StartRequest?.addressScope(newSession: Boolean, from: String?): AddressScope {
    val tree = this?.target ?: return AddressScope.NewTree
    return when {
        newSession -> AddressScope.NewTree
        mode == StartMode.Edit -> AddressScope.ThisTree
        mode == StartMode.Branch -> AddressScope.Branch(tree.id, from?.let(::PageId))
        else -> AddressScope.Branch(tree.id, null)
    }
}

@Composable
internal fun StartScreen(
    data: StartScreenData?,
    sessions: List<NamedSession>,
    browser: BrowserController,
    request: StartRequest?,
    showing: Showing?,
    revision: ULong,
    onCancel: () -> Unit,
    onAddImage: (AddressScope) -> Unit,
    onSettings: () -> Unit,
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
    val mode = request?.mode
    val launcher = mode == StartMode.NewTab || mode == StartMode.NewTree
    val tree = request?.target
    val url = remember { if (mode == StartMode.Edit) activePageUrl(showing) else "" }
    var address by rememberSaveable(stateSaver = TextFieldValue.Saver) {
        mutableStateOf(TextFieldValue(url, TextRange(0, url.length)))
    }
    var edited by rememberSaveable { mutableStateOf(url.isEmpty()) }
    var newTree by rememberSaveable { mutableStateOf(mode == StartMode.NewTree || tree == null) }
    var from by rememberSaveable { mutableStateOf<String?>(null) }
    var choosing by rememberSaveable { mutableStateOf(false) }
    // A sheet may temporarily borrow the shared panel while the draft remains open.
    var lastStart by remember { mutableStateOf<StartScreenData?>(null) }
    LaunchedEffect(data) { if (data != null) lastStart = data }
    val start = data ?: lastStart
    val pins = start?.pins.orEmpty().filter { it.id != page?.id }
    val source = if (from == page?.id?.ulid) page else pins.find { it.id.ulid == from }
    val scope = request.addressScope(newTree, from)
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
        modifier = Modifier.fillMaxSize().background(if (launcher) colors.surfaceContainerLow else colors.surface),
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        item(key = "address") {
            Column(Modifier.widthIn(max = 540.dp).fillMaxWidth()) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    if (request != null) {
                        MarkButton(Glyph.Back, "Back", onCancel)
                        val title = when (mode) {
                            StartMode.Edit -> "Edit address"
                            StartMode.Branch -> "New branch"
                            else -> if (newTree) "New tree" else "New tab"
                        }
                        Text(title, fontSize = 19.sp, fontWeight = FontWeight.SemiBold)
                    }
                    Spacer(Modifier.weight(1f))
                    ProfileButton()
                    MarkButton(Glyph.More, "Settings", onSettings)
                }
                if (launcher && tree != null) {
                    Row(
                        Modifier.fillMaxWidth().padding(vertical = 8.dp).background(colors.surface, RoundedCornerShape(12.dp))
                            .padding(3.dp),
                    ) {
                        ScopeButton("New tab", Glyph.Plus, !newTree, Modifier.weight(1f)) {
                            newTree = false
                            focus.requestFocus()
                            keyboard?.show()
                        }
                        ScopeButton("New tree", Glyph.Session, newTree, Modifier.weight(1f)) {
                            newTree = true
                            focus.requestFocus()
                            keyboard?.show()
                        }
                    }
                }
                if (request == null) {
                    Row(
                        Modifier.fillMaxWidth().padding(top = 22.dp, bottom = 26.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Mark(Glyph.Canopy, 40.dp, colors.primary)
                        Text("Canopy", fontSize = 36.sp, letterSpacing = (-1.5).sp, fontWeight = FontWeight.SemiBold)
                    }
                }
                val fieldShape = if (launcher) RoundedCornerShape(13.dp) else CircleShape
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(fieldShape)
                        .then(if (launcher) Modifier.border(1.dp, colors.primary, fieldShape) else Modifier)
                        .background(if (launcher) colors.surface else colors.surfaceContainerHigh)
                        .padding(start = 14.dp, end = 4.dp),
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
                    if (address.text.isNotBlank()) MarkButton(Glyph.Arrow, "Go", ::submit, selected = true)
                }
                if (launcher || mode == StartMode.Edit) LaunchedEffect(Unit) { focus.requestFocus() }
                if (launcher) {
                    Text(
                        if (tree == null || newTree) "Start a separate tree" else "In ${tree.name}",
                        Modifier.padding(start = 5.dp, top = 10.dp), style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                }
                if (mode == StartMode.Branch && tree != null && page != null) {
                    Row(Modifier.fillMaxWidth().padding(top = 9.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ScopeButton(
                            source?.displayName ?: "New branch", Glyph.Branch, !newTree, Modifier.weight(1.3f),
                            if (choosing) Glyph.Up else Glyph.Down,
                        ) {
                            choosing = !newTree && !choosing
                            newTree = false
                            if (choosing) keyboard?.hide()
                        }
                        ScopeButton("New tree", Glyph.Session, newTree, Modifier.weight(1f)) {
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
                    leading = { PageIcon(pictures, page, 23.dp) }) { from = page.id.ulid; choosing = false }
                if (pins.isNotEmpty()) StartSectionHeading("From a pin")
            }
            items(pins, key = { "pin:${it.id.ulid}" }) { pin ->
                StartLink(pin.displayName, null, selected = from == pin.id.ulid,
                    leading = { PageIcon(pictures, pin, 23.dp) }) { from = pin.id.ulid; choosing = false }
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
        if (mode != StartMode.Edit) {
            item(key = "native-tabs") {
                Row(Modifier.widthIn(max = 540.dp).fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                    TextButton(onClick = {
                        keyboard?.hide()
                        browser.workspace(WorkspaceAction.CreateNote(scope))
                    }) {
                        Mark(Glyph.Note, 18.dp, colors.primary)
                        Text("New note", Modifier.padding(start = 6.dp))
                    }
                    TextButton(onClick = { keyboard?.hide(); onAddImage(scope) }) {
                        Mark(Glyph.Image, 18.dp, colors.primary)
                        Text("Add image", Modifier.padding(start = 6.dp))
                    }
                }
            }
        }
        val bookmarks = start?.bookmarks.orEmpty()
        val recent = start?.recent.orEmpty()
        if (launcher) {
            val shortcuts = (recent.filter { it.kind == TabKind.WEB }.map { Shortcut(it.url, it.site, it.displayName) } +
                bookmarks.map { Shortcut(it.url, it.site, it.label) }).distinctBy { it.url }.take(6)
            if (shortcuts.isNotEmpty()) {
                item { StartSectionHeading("Shortcuts") }
                items(shortcuts.chunked(3)) { row ->
                    Row(Modifier.widthIn(max = 540.dp).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        row.forEach { shortcut ->
                            Surface(
                                onClick = { navigate(shortcut.url) }, modifier = Modifier.weight(1f),
                                shape = RoundedCornerShape(11.dp), color = colors.surface,
                            ) {
                                Column(
                                    Modifier.padding(8.dp), horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    SiteIcon(pictures, shortcut.site, 28.dp)
                                    Text(shortcut.title, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                            }
                        }
                        if (row.size < 3) Spacer(Modifier.weight((3 - row.size).toFloat()))
                    }
                }
            }
            item {
                Row(Modifier.widthIn(max = 540.dp).fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("Bookmarks", Modifier.weight(1f).padding(start = 4.dp),
                        style = MaterialTheme.typography.labelLarge, color = colors.onSurfaceVariant)
                    TextButton(onClick = { onOpenBookmarks(scope) }) { Text("All (${bookmarks.size})") }
                }
            }
            items(bookmarks, key = { "bookmark:${it.id.value}" }) { bookmark ->
                StartLink(bookmark.label, bookmark.site, leading = { SiteIcon(pictures, bookmark.site, 28.dp) }) {
                    navigate(bookmark.url)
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
        if (recent.isNotEmpty()) {
            item { StartSectionHeading("Recently visited") }
            items(recent, key = { "recent:${it.id.ulid}" }) { row ->
                StartLink(row.displayName, row.site, leading = { PageIcon(pictures, row, 23.dp) }) {
                    if (row.kind == TabKind.WEB) navigate(row.url) else onPick(OmniboxPick.Visit(row.id))
                }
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
                sessions = sessions,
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
        modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(9.dp))
            .background(if (active) colors.primaryContainer else colors.surface)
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
