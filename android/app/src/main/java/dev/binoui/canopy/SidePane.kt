package dev.binoui.canopy

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import uniffi.canopy_android.PaneAction
import uniffi.canopy_android.PaneEntry
import uniffi.canopy_android.Showing
import uniffi.canopy_android.TreeId

/** What the pane is doing besides listing the open pages. */
@Stable
internal class PaneState {
    val list = LazyListState()

    /** What is being looked for, or null. */
    var finding by mutableStateOf<String?>(null)

    /** The item whose name is being typed. */
    var renaming by mutableStateOf<String?>(null)

    /** The item whose menu is open. */
    var menu by mutableStateOf<String?>(null)

    /** A tree that is getting a session of its own, which then asks for a name. */
    var naming by mutableStateOf<TreeId?>(null)
    var lift by mutableStateOf<Lift?>(null)

    val typing get() = finding != null || renaming != null

    fun stopTyping() {
        finding = null
        renaming = null
    }
}

/** An item held by a finger, which is [at] a place in the list's view. */
@Stable
internal class Lift(val item: PaneItem, private val lifted: Lifted, at: Offset) {
    var at by mutableStateOf(at)
    var moved by mutableStateOf(false)
    var drop by mutableStateOf<Drop?>(null)

    fun aim(layout: PaneLayout, viewTop: Float, density: Float, width: Float) {
        drop = layout.aim(lifted, viewTop + at.y / density, viewTop, at.x / density, width / density)
    }

    fun holds(item: PaneItem): Boolean = when (lifted) {
        is Lifted.Session -> (item as? PaneItem.Folder)?.session?.id == lifted.id || (item as? PaneItem.Row)?.session == lifted.id
        is Lifted.Tree -> (item as? PaneItem.Page)?.group?.tree?.id == lifted.id
        is Lifted.Tab -> (item as? PaneItem.Page)?.row?.page?.id == lifted.page
    }
}

private val ButtonArea = DpSize(44.dp, 48.dp)
private val RowButtonArea = DpSize(38.dp, 48.dp)

/** Every open page, in its session and under its tree. A [short] pane keeps more of its height for them. */
@Composable
internal fun SidePane(chrome: Chrome, showing: Showing?, docked: Boolean, short: Boolean) {
    val pane = chrome.pane
    val found by chrome.browser.pane.collectAsState()
    val finding = pane.finding != null || found?.query?.isNotBlank() == true
    val draft = chrome.start?.takeIf { docked && it.mode != StartMode.Edit }
    val note = chrome.split?.takeIf { it.focus == Side.Note && chrome.place(showing) == Place.Page }
        ?.let { split -> found?.full?.notes?.find { it.page.id == split.page } }
    val page = (note?.page?.id ?: showing?.here).takeIf { draft == null }
    val tree = note?.tree ?: showing?.tree?.id
    val pins = chrome.browser.shelf.pins
    val items = remember(found, page, tree, draft, pins, finding) {
        found?.let { paneItems(it.entries, page, tree, finding, draft, pins) }
    }
    val layout = remember(items) { PaneLayout(items.orEmpty()) }
    val density = LocalDensity.current

    LaunchedEffect(found) {
        val tree = pane.naming ?: return@LaunchedEffect
        val session = found?.entries?.filterIsInstance<PaneEntry.Session>()?.find { entry -> entry.session.trees.any { it.tree.id == tree } }
        if (session != null) {
            pane.naming = null
            pane.renaming = "s:${session.session.id}"
        }
    }
    val current = items.orEmpty().indexOfFirst {
        when (it) {
            is PaneItem.Page -> it.selected
            is PaneItem.Previews -> it.selected
            is PaneItem.Folder -> it.here
            is PaneItem.Draft -> true
            else -> false
        }
    }
    LaunchedEffect(chrome.slide.visible, items == null) {
        if (!chrome.slide.visible || items == null || pane.typing || pane.lift != null) return@LaunchedEffect
        val view = with(density) { pane.list.layoutInfo.viewportSize.height.toDp().value }
        if (current >= 0 && layout.top(current) > view - 100f) {
            pane.list.requestScrollToItem(current, -with(density) { (view / 2 - 24f).dp.roundToPx() })
        } else {
            pane.list.requestScrollToItem(0)
        }
    }
    if (docked) LaunchedEffect(page, current, draft != null, chrome.paneHidden) {
        if (chrome.paneHidden || pane.typing || pane.lift != null) return@LaunchedEffect
        val seen = pane.list.layoutInfo
        val row = seen.visibleItemsInfo.find { it.index == current }
        val clear = row != null && row.offset >= with(density) { (PANE_ROW + PANE_GAP).dp.roundToPx() } && row.offset + row.size <= seen.viewportEndOffset
        if (current >= 0 && !clear) pane.list.animateScrollToItem(current, -seen.viewportSize.height / 3)
    }

    Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Start + WindowInsetsSides.Vertical))) {
        PaneHeader(chrome, docked)
        Box(Modifier.weight(1f).zIndex(1f)) {
            when {
                items == null -> Unit
                items.isEmpty() -> Text(
                    if (finding) "No open page matches “${found?.query?.trim()}”." else "No open pages.",
                    Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 36.dp),
                    color = palette.muted, fontSize = 15.sp, textAlign = TextAlign.Center,
                )
                else -> PaneRows(chrome, items, layout, checkNotNull(found).full, showing)
            }
        }
        if (!pane.typing) PaneFooter(chrome, chrome.place(showing).takeIf { docked }, showing?.tree != null, short)
    }
}

@Composable
private fun PaneHeader(chrome: Chrome, docked: Boolean) {
    val pane = chrome.pane
    Row(
        Modifier.fillMaxWidth().height(TopBarHeight).padding(horizontal = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (pane.finding != null) {
            FindPage(chrome)
            return@Row
        }
        MarkButton(Glyph.Column, "Hide tabs and sessions", {
            if (docked) chrome.paneHidden = true else chrome.closePane()
        }, area = ButtonArea, size = 21.dp)
        Image(painterResource(R.drawable.ic_launcher_tree), "Canopy", Modifier.size(44.dp))
        Spacer(Modifier.weight(1f))
        MarkButton(Glyph.Bookmark, "Bookmarks", { chrome.openBookmarks(null) }, area = ButtonArea, size = 20.dp)
        MarkButton(Glyph.Search, "Find an open page", { pane.finding = "" }, area = ButtonArea, size = 20.dp)
        Box {
            var adding by remember { mutableStateOf(false) }
            MarkButton(Glyph.Plus, "New tree or session", { adding = true }, area = ButtonArea, size = 24.dp)
            PopupMenu(adding, { adding = false }) {
                fun start(request: StartRequest) {
                    adding = false
                    chrome.begin(request)
                }
                MenuItem(Glyph.Plus, "New tree") { start(StartRequest(StartMode.Tree)) }
                chrome.showing?.tree?.let { tree ->
                    MenuItem(Glyph.Branch, "New branch") { start(StartRequest(StartMode.Branch, tree)) }
                }
                MenuItem(Glyph.Folder, "New session") { start(StartRequest(StartMode.Session)) }
            }
        }
    }
}

@Composable
private fun FindPage(chrome: Chrome) {
    val pane = chrome.pane
    val focus = remember { FocusRequester() }
    SearchField(
        pane.finding.orEmpty(), { pane.finding = it }, "Find an open page", Modifier.fillMaxWidth().height(44.dp).focusRequester(focus),
        clearLabel = "Close search", clear = { pane.finding = null },
    )
    LaunchedEffect(Unit) { focus.requestFocus() }
}

/** Ways to somewhere else. [place] is what already stands beside the pane. */
@Composable
private fun PaneFooter(chrome: Chrome, place: Place?, canMap: Boolean, short: Boolean) {
    val colors = palette
    val map = { if (place == Place.Map) chrome.goTo(ZoomLevel.Page) else chrome.showMap() }
    val history = { if (place == Place.History) chrome.history = false else chrome.showHistory() }
    HorizontalDivider(color = colors.line)
    Row(Modifier.padding(horizontal = 8.dp, vertical = if (short) 0.dp else 4.dp), verticalAlignment = Alignment.CenterVertically) {
        FooterButton(Glyph.Forest, "Map", place == Place.Map, canMap, map)
        FooterButton(Glyph.History, "History", place == Place.History, true, history)
        MarkButton(Glyph.Settings, "Settings", { chrome.sheet = ChromeSheet.Settings }, area = ButtonArea, size = 20.dp)
        AccountButton(chrome)
    }
}

@Composable
private fun RowScope.FooterButton(glyph: Glyph, label: String, on: Boolean, enabled: Boolean, click: () -> Unit) {
    val colors = palette
    val tint = (if (on) colors.ink else colors.muted).copy(alpha = if (enabled) 1f else .38f)
    Row(
        Modifier.weight(1f).height(48.dp).clip(RoundedCornerShape(12.dp))
            .clickable(enabled = enabled, role = Role.Button, onClick = click).semantics { selected = on },
        horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(glyph, 18.dp, tint)
        LimitText(1.15f) { Text(label, color = tint, fontSize = 13.sp, maxLines = 1) }
    }
}

private fun Modifier.inSession(session: Boolean): Modifier =
    if (session) padding(horizontal = 4.dp)
    else this

/** How an item looks while a finger holds it: raised at first, then faded where it was. */
@Composable
internal fun Modifier.held(pane: PaneState, item: PaneItem): Modifier {
    val lift = pane.lift ?: return this
    val raised = !lift.moved && lift.item.key == item.key
    val scale by animateFloatAsState(if (raised) 1.025f else 1f, tween(140))
    return when {
        raised -> graphicsLayer {
            scaleX = scale
            scaleY = scale
        }.background(palette.hover, RoundedCornerShape(13.dp)).border(1.5.dp, palette.green, RoundedCornerShape(13.dp))
        lift.moved && lift.holds(item) -> graphicsLayer { alpha = .28f }
        else -> this
    }
}

@Composable
internal fun FolderHead(chrome: Chrome, item: PaneItem.Folder) {
    val colors = palette
    val pane = chrome.pane
    val session = item.session
    val shape = if (item.folded) RoundedCornerShape(16.dp) else RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)
    val ink = if (item.here) colors.ink else colors.text
    Box(Modifier.fillMaxWidth().background(colors.chrome).padding(top = PANE_GAP.dp)) {
        Row(
            Modifier.fillMaxWidth().height(PANE_ROW.dp).held(pane, item).clip(shape).background(if (item.here) colors.active else colors.chrome),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (pane.renaming == item.key) {
                Mark(Glyph.Folder, 22.dp, colors.green, Modifier.padding(start = 12.dp))
                NameField(chrome, item.key, session.title, "Session name", FontWeight.SemiBold) { name ->
                    chrome.browser.arrange(PaneAction.RenameSession(session.id, name))
                }
                return@Row
            }
            val turn by animateFloatAsState(if (item.folded) -90f else 0f, tween(220, easing = Settle))
            val fold = { chrome.browser.arrange(PaneAction.FoldSession(session.id, !item.folded)) }
            Row(
                Modifier.weight(1f).fillMaxHeight().clickable(
                    onClickLabel = if (item.folded) "Unfold" else "Fold", role = Role.Button, onClick = fold,
                ).semantics {
                    stateDescription = if (item.folded) "Folded" else "Unfolded"
                    customActions = listOf(CustomAccessibilityAction("More") { pane.menu = item.key; true })
                }.padding(start = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(9.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Mark(Glyph.Folder, 22.dp, colors.green)
                Text(
                    session.title, Modifier.weight(1f, fill = false), color = ink, fontSize = 15.5.sp,
                    fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                Mark(Glyph.Down, 18.dp, if (item.here) ink else colors.muted, Modifier.graphicsLayer { rotationZ = turn })
            }
            if (item.folded) {
                val trees = session.trees.size
                Text(
                    trees.toString(),
                    Modifier.padding(horizontal = 6.dp).semantics { contentDescription = if (trees == 1) "1 tree" else "$trees trees" },
                    color = if (item.here) ink else colors.muted, fontSize = 13.sp,
                )
            }
            Box {
                MarkButton(
                    Glyph.More, "More for ${session.title}", { pane.menu = item.key }, area = ButtonArea, size = 20.dp,
                    tint = if (item.here) ink else colors.muted,
                )
                SessionMenu(chrome, item)
            }
        }
    }
}

@Composable
internal fun PageRow(chrome: Chrome, item: PaneItem.Page, sessions: List<SessionName>) {
    val colors = palette
    val pane = chrome.pane
    val row = item.row
    val page = row.page
    val linked = item.count > 1
    val ink = if (item.selected) colors.ink else colors.text
    Box(Modifier.fillMaxWidth().height(item.height.dp).inSession(item.session != null)) {
        val base = Modifier.fillMaxWidth().height(PANE_ROW.dp).held(pane, item).clip(RoundedCornerShape(13.dp))
        val lines = if (linked && !item.folded && pane.finding != null) Modifier.guides(item, colors) else Modifier
        val inset = if (item.whole) 38.dp else 55.dp
        if (pane.renaming == item.key) {
            Row(base.then(lines), verticalAlignment = Alignment.CenterVertically) {
                PageMark(chrome.browser.pictures, item, Modifier.padding(start = inset))
                NameField(chrome, item.key, page.displayName, "Page name", FontWeight.Normal) { name ->
                    chrome.browser.arrange(PaneAction.RenameTab(page.id, name))
                }
            }
            return@Box
        }
        Row(
            base.background(if (item.selected) colors.active else Color.Transparent)
                .pageActions(chrome, item)
                .then(lines),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (item.whole && linked) {
                val turn by animateFloatAsState(if (item.folded) -90f else 0f, tween(220, easing = Settle))
                Box(
                    Modifier.size(RowButtonArea).clip(RoundedCornerShape(12.dp))
                        .clickable(role = Role.Button) { chrome.browser.arrange(PaneAction.FoldTree(item.group.tree.id, !item.folded)) }
                        .semantics { contentDescription = if (item.folded) "Show linked tabs" else "Hide linked tabs" },
                    contentAlignment = Alignment.Center,
                ) { Mark(Glyph.Down, 19.dp, if (item.here) colors.green else colors.muted, Modifier.graphicsLayer { rotationZ = turn }) }
            } else {
                Spacer(Modifier.width(inset))
            }
            PageMark(chrome.browser.pictures, item)
            Text(
                page.displayName, Modifier.weight(1f).padding(start = 11.dp, end = 4.dp), color = ink,
                fontSize = 15.sp, fontWeight = if (item.selected) FontWeight.Medium else FontWeight.Normal,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            if (row.waiting) Box(Modifier.padding(end = 10.dp).size(6.dp).background(colors.waiting, CircleShape))
            if (row.pinned) Mark(
                Glyph.Pin, 15.dp, if (item.selected) ink else colors.muted,
                Modifier.padding(end = 2.dp).semantics { contentDescription = "Pinned" },
            )
            if (item.folded) {
                Text(
                    item.count.toString(), Modifier.padding(start = 6.dp, end = 14.dp).semantics { contentDescription = pageCount(item.count) },
                    color = if (item.selected) ink else colors.muted, fontSize = 13.sp,
                )
            }
        }
        PageMenu(chrome, item, sessions)
    }
}

private fun Modifier.pageActions(chrome: Chrome, item: PaneItem.Page): Modifier {
    val page = item.row.page
    return clickable(onClickLabel = "Open", role = Role.Tab) { chrome.select(page.id) }.semantics {
        selected = item.selected
        if (item.row.waiting) stateDescription = "Not read yet"
        customActions = listOf(
            CustomAccessibilityAction("More") { chrome.pane.menu = item.key; true },
            CustomAccessibilityAction("Close page") { chrome.close(page.id); true },
        )
    }
}

@Composable
internal fun LinkedPreviews(chrome: Chrome, item: PaneItem.Previews, sessions: List<SessionName>) {
    val colors = palette
    val pictures = chrome.browser.pictures
    val shape = RoundedCornerShape(9.dp)
    Row(Modifier.fillMaxWidth().height(item.height.dp)) {
        item.tiles.forEach { tile ->
            val page = tile.row.page
            key(tile.key) {
                Box(Modifier.weight(1f).padding(horizontal = PREVIEW_SIDE.dp).held(chrome.pane, tile)) {
                    if (chrome.pane.renaming == tile.key) {
                        Row(Modifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
                            NameField(chrome, tile.key, page.displayName, "Page name", FontWeight.Normal) {
                                chrome.browser.arrange(PaneAction.RenameTab(page.id, it))
                            }
                        }
                    } else Column(Modifier.fillMaxSize().clip(shape).pageActions(chrome, tile)) {
                        val picture = tile.row.picture?.let { pictures.thumbnail(it) } ?: pictures.page(page.id)
                        val frame = Modifier.fillMaxWidth().height(64.dp).clip(shape).background(colors.tile)
                        Box(if (tile.selected) frame.border(2.dp, colors.green, shape) else frame, contentAlignment = Alignment.Center) {
                            if (picture == null) PageIcon(pictures, page, 26.dp)
                            else Image(picture.asImageBitmap(), null, Modifier.fillMaxSize(), Alignment.TopCenter, ContentScale.Crop)
                            if (tile.row.waiting) Box(
                                Modifier.align(Alignment.TopEnd).padding(4.dp).size(10.dp)
                                    .background(colors.waiting, CircleShape).border(2.dp, colors.chrome, CircleShape),
                            )
                            if (tile.row.pinned) Mark(
                                Glyph.Pin, 16.dp, colors.text, Modifier.align(Alignment.TopStart).padding(4.dp)
                                    .background(colors.chrome, CircleShape).semantics { contentDescription = "Pinned" },
                            )
                        }
                        LimitText(1.3f) {
                            Text(
                                page.displayName, Modifier.padding(top = 4.dp), color = if (tile.selected) colors.ink else colors.muted,
                                fontSize = 12.sp, lineHeight = 16.sp, fontWeight = if (tile.selected) FontWeight.Medium else FontWeight.Normal,
                                maxLines = 1, overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    PageMenu(chrome, tile, sessions)
                }
            }
        }
        repeat(PREVIEW_COLUMNS - item.tiles.size) { Spacer(Modifier.weight(1f)) }
    }
}

/** A page's icon, or its picture when it is an image. */
@Composable
internal fun PageMark(pictures: MapPictures, item: PaneItem.Page, modifier: Modifier = Modifier) {
    val page = item.row.page
    val picture = item.row.picture?.let { pictures.thumbnail(it) }
    if (picture == null) PageIcon(pictures, page.kind, page.site, 22.dp, modifier)
    else Image(
        picture.asImageBitmap(), null, modifier.size(22.dp).clip(RoundedCornerShape(6.dp)), contentScale = ContentScale.Crop,
    )
}

@Composable
internal fun BranchRow(chrome: Chrome, item: PaneItem.Branch) {
    val colors = palette
    Box(Modifier.fillMaxWidth().height(item.height.dp).inSession(true)) {
        Row(
            Modifier.fillMaxWidth().height(PANE_ROW.dp).clip(RoundedCornerShape(13.dp))
                .clickable(role = Role.Button) { chrome.begin(StartRequest(StartMode.Branch, item.tree)) }.padding(start = 38.dp),
            horizontalArrangement = Arrangement.spacedBy(11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Mark(Glyph.Plus, 21.dp, colors.muted)
            Text("New branch", color = colors.muted, fontSize = 14.5.sp, maxLines = 1)
        }
    }
}

@Composable
internal fun DraftRow(chrome: Chrome, item: PaneItem.Draft) {
    val colors = palette
    Box(Modifier.fillMaxWidth().height(item.height.dp).inSession(item.session != null)) {
        Row(
            Modifier.fillMaxWidth().height(PANE_ROW.dp).background(colors.active, RoundedCornerShape(13.dp)).padding(start = 39.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Mark(Glyph.File, 20.dp, colors.ink)
            Text("New page", Modifier.weight(1f), color = colors.ink, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1)
            MarkButton(Glyph.Close, "Cancel new page", chrome::cancelStart, area = RowButtonArea, size = 18.dp, tint = colors.ink)
        }
    }
}

@Composable
internal fun DraftFolderHead(item: PaneItem.DraftFolder) {
    val colors = palette
    Row(
        Modifier.fillMaxWidth().padding(top = PANE_GAP.dp).height(PANE_ROW.dp)
            .background(colors.tile, RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)).padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(Glyph.Folder, 22.dp, colors.green)
        Text(item.title, color = colors.text, fontSize = 15.5.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** Types a new name in place of the old one. Leaving the field keeps it, Back does not. */
@Composable
private fun RowScope.NameField(chrome: Chrome, key: String, name: String, label: String, weight: FontWeight, save: (String) -> Unit) {
    val colors = palette
    val pane = chrome.pane
    val focus = remember { FocusRequester() }
    var text by remember { mutableStateOf(TextFieldValue(name, TextRange(0, name.length))) }
    var typing by remember { mutableStateOf(false) }
    fun done() {
        if (pane.renaming != key) return
        pane.renaming = null
        if (text.text.trim() != name) save(text.text)
    }
    BasicTextField(
        value = text,
        onValueChange = { text = it },
        modifier = Modifier.weight(1f).padding(start = 9.dp, end = 8.dp).height(36.dp)
            .background(colors.bg, RoundedCornerShape(9.dp)).border(1.5.dp, colors.green, RoundedCornerShape(9.dp))
            .padding(horizontal = 10.dp).focusRequester(focus)
            .onFocusChanged { if (typing && !it.isFocused) done() else typing = it.isFocused }
            .semantics { contentDescription = label },
        textStyle = TextStyle(color = colors.text, fontSize = 15.sp, fontWeight = weight),
        cursorBrush = SolidColor(colors.green),
        singleLine = true,
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { done() }),
        decorationBox = { field -> Box(contentAlignment = Alignment.CenterStart) { field() } },
    )
    LaunchedEffect(Unit) { focus.requestFocus() }
}
