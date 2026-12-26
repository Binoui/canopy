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
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BookmarkRow
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.ElsewhereTree
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.OmniboxQuery
import uniffi.canopy_android.Showing
import uniffi.canopy_android.StartScreenData
import uniffi.canopy_android.Subject
import uniffi.canopy_android.SuggestionCard
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.WorkspaceAction

internal enum class StartMode { Tree, Branch, Session, Edit }

internal data class SessionName(val id: String, val title: String)

/** Where the New page screen puts what it opens. */
internal data class StartRequest(
    val mode: StartMode,
    /** The tree a new branch grows in. */
    val tree: TreeBadge? = null,
    /** The session a new tree joins. */
    val session: SessionName? = null,
    /** What a new session will be called. */
    val title: String = "",
) {
    val scope: AddressScope
        get() = when (mode) {
            StartMode.Tree -> session?.let { AddressScope.InSession(it.id) } ?: AddressScope.NewTree
            StartMode.Branch -> tree?.let { AddressScope.Branch(it.id, null) } ?: AddressScope.NewTree
            StartMode.Session -> AddressScope.NewSession(title.trim())
            StartMode.Edit -> AddressScope.ThisTree
        }

    companion object {
        val saver = listSaver<StartRequest?, String?>(
            save = { request ->
                if (request == null) emptyList() else listOf(
                    request.mode.name, request.title,
                    request.tree?.id?.rootUlid, request.tree?.name, request.tree?.site,
                    request.session?.id, request.session?.title, request.tree?.kind?.name,
                )
            },
            restore = { saved ->
                val (mode, title, tree, name, site) = saved
                StartRequest(
                    StartMode.valueOf(checkNotNull(mode)),
                    tree?.let { TreeBadge(TreeId(it), name.orEmpty(), site.orEmpty(), TabKind.valueOf(checkNotNull(saved[7]))) },
                    saved[5]?.let { SessionName(it, saved[6].orEmpty()) },
                    title.orEmpty(),
                )
            },
        )
    }
}

private const val BOOKMARKS_SHOWN = 8
private const val BOOKMARKS_IN_ROW = 4
private const val DEVICE_TREES_SHOWN = 3

/** Opens an address, a note or an image in the place [Chrome.start] names. */
@Composable
internal fun NewPage(chrome: Chrome, data: StartScreenData?, showing: Showing?, revision: ULong) {
    val request = chrome.start ?: StartRequest(StartMode.Tree)
    // An open sheet borrows the shared panel.
    var last by remember { mutableStateOf<StartScreenData?>(null) }
    LaunchedEffect(data) { if (data != null) last = data }
    key(request.mode == StartMode.Edit) { NewPageForm(chrome, request, data ?: last, showing, revision) }
}

@Composable
private fun NewPageForm(chrome: Chrome, request: StartRequest, data: StartScreenData?, showing: Showing?, revision: ULong) {
    val browser = chrome.browser
    val pictures = browser.pictures
    val keyboard = LocalSoftwareKeyboardController.current
    val field = remember { FocusRequester() }
    val editing = request.mode == StartMode.Edit
    val url = remember { if (editing) activePageUrl(showing) else "" }
    var address by rememberSaveable(stateSaver = TextFieldValue.Saver) { mutableStateOf(TextFieldValue(url, TextRange(0, url.length))) }
    var edited by rememberSaveable { mutableStateOf(url.isEmpty()) }
    var unfolded by remember { mutableStateOf(emptySet<String>()) }
    val query = OmniboxQuery(omniboxQueryText(url, edited, address.text), request.scope)
    val typing = query.text.isNotBlank()
    val published by browser.omnibox.collectAsState()
    val result = published?.takeIf { it.query == query }?.result
    val list = rememberLazyListState()
    LaunchedEffect(query, revision) { if (typing) browser.readOmnibox(query) else browser.clearOmnibox() }
    LaunchedEffect(typing) { list.scrollToItem(0) }
    DisposableEffect(Unit) { onDispose { browser.clearOmnibox() } }

    fun open(pick: OmniboxPick) {
        keyboard?.hide()
        browser.send(BrowserInput.Pick(pick.into(request.scope)))
    }
    LazyColumn(
        Modifier.fillMaxSize().background(palette.bg),
        state = list,
        contentPadding = PaddingValues(start = 14.dp, end = 14.dp, top = 14.dp, bottom = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        item(key = "address") {
            Column(Modifier.page(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                when (request.mode) {
                    StartMode.Tree, StartMode.Branch -> Destination(request, request.tree ?: showing?.tree) { chrome.start = it }
                    StartMode.Session -> SessionField(request, next = { field.requestFocus() }) { chrome.start = it }
                    StartMode.Edit -> Unit
                }
                AddressField(address, field, change = { next ->
                    if (next.text != address.text) edited = true
                    address = next
                }) {
                    if (address.text.isBlank()) {
                        keyboard?.show()
                    } else {
                        keyboard?.hide()
                        browser.submitOmnibox(OmniboxQuery(address.text, request.scope))
                    }
                }
                if (chrome.start != null && request.mode != StartMode.Session) LaunchedEffect(Unit) { field.requestFocus() }
            }
        }
        if (typing) {
            result?.inputHint?.let { hint ->
                item(key = "hint") { Text(hint, Modifier.page().padding(horizontal = 4.dp, vertical = 12.dp), color = palette.danger, fontSize = 14.sp) }
            }
            result?.sections.orEmpty().forEach { section ->
                item(key = "heading:${section.group}") { SectionTitle(section.heading) }
                items(section.rows, key = { "${section.group}:${it.key}" }) { row ->
                    Box(Modifier.page()) { OmniboxRowItem(row, pictures) { open(row.pick) } }
                }
            }
            return@LazyColumn
        }
        if (!editing) item(key = "native") {
            Row(Modifier.page().padding(top = 6.dp).offset((-6).dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                MakeButton(Glyph.Note, "Note") {
                    keyboard?.hide()
                    browser.workspace(WorkspaceAction.CreateNote(request.scope))
                }
                MakeButton(Glyph.Image, "Image") {
                    keyboard?.hide()
                    chrome.pickImage(request.scope)
                }
                MakeButton(Glyph.Paste, "Paste") {
                    keyboard?.hide()
                    chrome.paste(request.scope) { address = TextFieldValue(it, TextRange(it.length)) }
                }
            }
        }
        if (!editing) data?.elsewhere.orEmpty().forEach { group ->
            item(key = "device:${group.deviceId}") { SectionTitle("Open on ${group.deviceName}") }
            val shown = if (group.deviceId in unfolded) group.trees else group.trees.take(DEVICE_TREES_SHOWN)
            items(shown, key = { "device:${group.deviceId}:${it.tree.id.rootUlid}" }) { tree ->
                DeviceTree(tree, pictures, actions = { browser.send(BrowserInput.ShowActions(Subject.Tree(tree.tree.id))) }) {
                    keyboard?.hide()
                    browser.send(BrowserInput.ContinueTree(tree.tree.id))
                }
            }
            val more = group.trees.size - shown.size
            if (more > 0) item(key = "more:${group.deviceId}") {
                Box(Modifier.page()) { MakeButton(Glyph.Down, "Show $more more") { unfolded += group.deviceId } }
            }
        }
        val bookmarks = data?.bookmarks.orEmpty()
        if (bookmarks.isNotEmpty()) {
            item(key = "bookmarks") {
                SectionTitle("Bookmarks") {
                    if (bookmarks.size > BOOKMARKS_SHOWN) TextButton(onClick = {
                        keyboard?.hide()
                        chrome.openBookmarks(request.scope)
                    }) { Text("All ${bookmarks.size}") }
                }
            }
            items(bookmarks.take(BOOKMARKS_SHOWN).chunked(BOOKMARKS_IN_ROW), key = { "bookmarks:${it.first().id.value}" }) { row ->
                Row(Modifier.page().padding(bottom = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    row.forEach { bookmark ->
                        BookmarkTile(bookmark, pictures) { open(OmniboxPick.Navigate(bookmark.url, request.scope)) }
                    }
                    if (row.size < BOOKMARKS_IN_ROW) Spacer(Modifier.weight((BOOKMARKS_IN_ROW - row.size).toFloat()))
                }
            }
        }
        val suggestions = data?.suggestions.orEmpty()
        if (!editing && suggestions.isNotEmpty()) {
            item(key = "suggestions") { SectionTitle("Suggested") }
            items(suggestions, key = { "suggestion:${it.key.key}" }) { card ->
                Suggestion(
                    card, pictures,
                    keep = { browser.send(BrowserInput.KeepSuggestion(card.keep)) },
                    decline = { browser.send(BrowserInput.DeclineSuggestion(card.key)) },
                ) { open(card.open) }
            }
        }
    }
}

/** The same pick in the place that was asked for. */
private fun OmniboxPick.into(scope: AddressScope): OmniboxPick = if (this is OmniboxPick.Navigate) copy(scope = scope) else this

private fun Modifier.page() = widthIn(max = 600.dp).fillMaxWidth()

@Composable
internal fun SectionTitle(text: String, modifier: Modifier = Modifier, end: @Composable () -> Unit = {}) {
    Row(modifier.page().padding(top = 8.dp).heightIn(min = 44.dp).padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            text, Modifier.weight(1f).semantics { heading() }, color = palette.text, fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
            maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
        end()
    }
}

/** Chooses between a tree of its own and another branch of [tree]. */
@Composable
private fun Destination(request: StartRequest, tree: TreeBadge?, change: (StartRequest) -> Unit) {
    val colors = palette
    Row(
        Modifier.fillMaxWidth().background(colors.chrome, RoundedCornerShape(16.dp)).border(1.dp, colors.line, RoundedCornerShape(16.dp))
            .padding(4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Choice("New tree", request.session?.let { "in ${it.title}" } ?: "on its own", request.mode == StartMode.Tree) {
            change(request.copy(mode = StartMode.Tree))
        }
        Choice("New branch", tree?.let { "in ${it.name}" } ?: "No tree is open", request.mode == StartMode.Branch, enabled = tree != null) {
            change(request.copy(mode = StartMode.Branch, tree = tree))
        }
    }
}

@Composable
private fun RowScope.Choice(title: String, detail: String, on: Boolean, enabled: Boolean = true, click: () -> Unit) {
    val colors = palette
    val fade = if (enabled) 1f else .5f
    Column(
        Modifier.weight(1f).heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp))
            .then(if (on) Modifier.background(colors.active) else Modifier)
            .selectable(on, enabled, Role.RadioButton, onClick = click).padding(horizontal = 12.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        Text(title, color = (if (on) colors.ink else colors.text).copy(alpha = fade), fontSize = 15.sp, lineHeight = 19.sp, fontWeight = FontWeight.Medium, maxLines = 1)
        Text(
            detail, color = (if (on) colors.ink else colors.muted).copy(alpha = fade), fontSize = 12.5.sp, lineHeight = 16.sp, maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** What a text field lies on. Its edge is green while something is typed in it. */
@Composable
private fun Modifier.field(): Modifier {
    val colors = palette
    val shape = RoundedCornerShape(16.dp)
    var typing by remember { mutableStateOf(false) }
    return onFocusChanged { typing = it.hasFocus }.background(colors.tile, shape)
        .border(1.5.dp, if (typing) colors.green else colors.line, shape)
}

@Composable
private fun SessionField(request: StartRequest, next: () -> Unit, change: (StartRequest) -> Unit) {
    val colors = palette
    val focus = remember { FocusRequester() }
    Row(
        Modifier.fillMaxWidth().height(54.dp).field().padding(horizontal = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(Glyph.Folder, 22.dp, colors.green)
        BasicTextField(
            value = request.title,
            onValueChange = { change(request.copy(title = it)) },
            modifier = Modifier.weight(1f).focusRequester(focus).semantics { contentDescription = "Session name" },
            textStyle = TextStyle(color = colors.text, fontSize = 15.sp, fontWeight = FontWeight.SemiBold),
            cursorBrush = SolidColor(colors.green),
            singleLine = true,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Next),
            keyboardActions = KeyboardActions(onNext = { next() }),
            decorationBox = { text ->
                if (request.title.isEmpty()) Text("New session", color = colors.muted, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
                text()
            },
        )
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
}

@Composable
private fun AddressField(value: TextFieldValue, focus: FocusRequester, change: (TextFieldValue) -> Unit, submit: () -> Unit) {
    val colors = palette
    val label = "Search or enter an address"
    Row(
        Modifier.fillMaxWidth().height(54.dp).field().padding(start = 14.dp, end = 3.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(Glyph.Search, 21.dp, colors.green)
        BasicTextField(
            value = value,
            onValueChange = change,
            modifier = Modifier.weight(1f).focusRequester(focus).semantics { contentDescription = label },
            textStyle = TextStyle(color = colors.text, fontSize = 16.sp),
            cursorBrush = SolidColor(colors.green),
            singleLine = true,
            keyboardOptions = addressKeyboard,
            keyboardActions = KeyboardActions(onGo = { submit() }),
            decorationBox = { text ->
                if (value.text.isEmpty()) Text(label, color = colors.muted, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                text()
            },
        )
        if (value.text.isNotEmpty()) MarkButton(Glyph.Close, "Clear address", {
            change(TextFieldValue())
            focus.requestFocus()
        }, size = 19.dp)
    }
}

@Composable
private fun MakeButton(glyph: Glyph, label: String, click: () -> Unit) {
    val colors = palette
    Row(
        Modifier.height(48.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button, onClick = click).padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(glyph, 21.dp, colors.ink)
        Text(label, color = colors.ink, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1)
    }
}

@Composable
private fun DeviceTree(tree: ElsewhereTree, pictures: MapPictures, actions: () -> Unit, open: () -> Unit) {
    val colors = palette
    Row(
        Modifier.page().padding(bottom = 6.dp).clip(RoundedCornerShape(16.dp)).background(colors.tile)
            .combinedClickable(role = Role.Button, onLongClickLabel = "More", onLongClick = actions, onClick = open)
            .heightIn(min = 60.dp).padding(horizontal = 14.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TreeIcon(pictures, tree.tree, 24.dp)
        Column(Modifier.weight(1f)) {
            Text(tree.tree.name, color = colors.text, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val waiting = if (tree.waiting > 0u) " · ${tree.waiting} waiting" else ""
            Text(pageCount(tree.pages.toInt()) + waiting, color = colors.muted, fontSize = 13.sp, maxLines = 1)
        }
        Text("Continue here", color = colors.ink, fontSize = 14.5.sp, fontWeight = FontWeight.Medium, maxLines = 1)
    }
}

@Composable
private fun RowScope.BookmarkTile(bookmark: BookmarkRow, pictures: MapPictures, open: () -> Unit) {
    val colors = palette
    Column(
        Modifier.weight(1f).clip(RoundedCornerShape(14.dp)).clickable(role = Role.Button, onClick = open).padding(horizontal = 2.dp, vertical = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(Modifier.size(44.dp).background(colors.tile, RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) {
            SiteIcon(pictures, bookmark.site, 26.dp)
        }
        Text(bookmark.label, color = colors.text, fontSize = 13.sp, lineHeight = 17.sp, textAlign = TextAlign.Center, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun Suggestion(card: SuggestionCard, pictures: MapPictures, keep: () -> Unit, decline: () -> Unit, open: () -> Unit) {
    val colors = palette
    Row(
        Modifier.page().padding(bottom = 6.dp).clip(RoundedCornerShape(16.dp)).background(colors.tile)
            .clickable(role = Role.Button, onClick = open).heightIn(min = 60.dp).padding(start = 14.dp, end = 2.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        OmniboxIconView(card.icon, pictures, 24.dp)
        Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
            Text(card.title, color = colors.text, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (card.why.isNotBlank()) Text(card.why, color = colors.muted, fontSize = 13.sp, lineHeight = 17.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            TextButton(keep, Modifier.heightIn(min = 48.dp).semantics { contentDescription = "${card.keepLabel} ${card.title}" }) { Text(card.keepLabel) }
            MarkButton(Glyph.Close, "Decline ${card.title}", decline, size = 18.dp, tint = colors.muted)
        }
    }
}
