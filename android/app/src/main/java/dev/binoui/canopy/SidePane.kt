package dev.binoui.canopy

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animate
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
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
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

    /** Milliseconds since the pane came into view. The lines to the page being read grow with it. */
    var grown by mutableFloatStateOf(Float.MAX_VALUE)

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

    fun aim(layout: PaneLayout, y: Float, viewTop: Float) {
        drop = layout.aim(lifted, y, viewTop)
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
    val finding = found?.query?.isNotBlank() == true
    val draft = chrome.start?.takeIf { docked && it.mode != StartMode.Edit }
    val page = showing?.here?.takeIf { draft == null }
    val items = remember(found, page, showing?.tree?.id, draft) {
        found?.let { paneItems(it.entries, page, showing?.tree?.id, finding, draft) }
    }
    val layout = remember(items) { PaneLayout(items.orEmpty()) }
    val sessions = remember(found) {
        found?.entries.orEmpty().filterIsInstance<PaneEntry.Session>().map { SessionName(it.session.id, it.session.title) }
    }
    val density = LocalDensity.current

    LaunchedEffect(found) {
        val tree = pane.naming ?: return@LaunchedEffect
        val session = found?.entries?.filterIsInstance<PaneEntry.Session>()?.find { entry -> entry.session.trees.any { it.tree.id == tree } }
        if (session != null) {
            pane.naming = null
            pane.renaming = "s:${session.session.id}"
        }
    }
    LaunchedEffect(chrome.slide.visible) {
        if (!chrome.slide.visible || items == null) return@LaunchedEffect
        val view = with(density) { pane.list.layoutInfo.viewportSize.height.toDp().value }
        val current = items.indexOfFirst { it is PaneItem.Page && it.selected || it is PaneItem.Folder && it.here }
        if (current >= 0 && layout.top(current) > view - 100f) {
            pane.list.requestScrollToItem(current, -with(density) { (view / 2 - 24f).dp.roundToPx() })
        } else {
            pane.list.requestScrollToItem(0)
        }
        try {
            animate(0f, 1100f, animationSpec = tween(1100, easing = LinearEasing)) { value, _ -> pane.grown = value }
        } finally {
            pane.grown = Float.MAX_VALUE
        }
    }
    if (docked) LaunchedEffect(page, draft != null) {
        val current = items.orEmpty().indexOfFirst { it is PaneItem.Page && it.selected || it is PaneItem.Draft }
        val seen = pane.list.layoutInfo
        val row = seen.visibleItemsInfo.find { it.index == current }
        val clear = row != null && row.offset >= 0 && row.offset + row.size <= seen.viewportEndOffset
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
                else -> PaneRows(chrome, items, layout, sessions = sessions)
            }
        }
        if (!pane.typing) PaneFooter(chrome, chrome.place(showing).takeIf { docked }, showing?.tree != null, short)
    }
}

@Composable
private fun PaneHeader(chrome: Chrome, docked: Boolean) {
    val colors = palette
    val pane = chrome.pane
    Row(
        Modifier.fillMaxWidth().height(56.dp).padding(start = if (pane.finding == null) 16.dp else 8.dp, end = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (pane.finding != null) {
            FindPage(chrome)
            return@Row
        }
        Mark(Glyph.Sapling, 25.dp, colors.green)
        Text(
            "Canopy", Modifier.weight(1f).padding(start = 9.dp), color = colors.text, fontSize = 18.sp,
            fontWeight = FontWeight.SemiBold, maxLines = 1,
        )
        MarkButton(Glyph.Search, "Find an open page", { pane.finding = "" }, area = ButtonArea)
        AccountButton(chrome)
        if (docked) MarkButton(Glyph.Column, "Hide tabs and sessions", { chrome.paneHidden = true }, area = ButtonArea, size = 21.dp)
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
    Column(Modifier.padding(horizontal = 8.dp, vertical = if (short) 4.dp else 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            FooterButton(Glyph.Plus.takeUnless { short }, "New tree", colors.ink, true) { chrome.begin(StartRequest(StartMode.Tree)) }
            FooterButton(Glyph.Folder.takeUnless { short }, "New session", colors.text, true) { chrome.begin(StartRequest(StartMode.Session)) }
            if (short) {
                MarkButton(Glyph.Forest, "Map", map, area = ButtonArea, enabled = canMap)
                MarkButton(Glyph.History, "History", history, area = ButtonArea)
            }
        }
        if (!short) Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            FooterButton(Glyph.Forest, "Map", colors.muted, false, enabled = canMap, on = place == Place.Map, click = map)
            FooterButton(Glyph.History, "History", colors.muted, false, on = place == Place.History, click = history)
        }
    }
}

@Composable
private fun RowScope.FooterButton(
    glyph: Glyph?,
    label: String,
    ink: Color,
    strong: Boolean,
    enabled: Boolean = true,
    on: Boolean = false,
    click: () -> Unit,
) {
    val colors = palette
    val density = LocalDensity.current
    val tint = if (on) colors.ink else ink
    val fade = if (enabled) 1f else .38f
    Row(
        Modifier.weight(1f).height(48.dp).clip(RoundedCornerShape(14.dp))
            .background(if (on) colors.active else if (strong) colors.tile else Color.Transparent)
            .clickable(enabled = enabled, role = Role.Button, onClick = click).semantics { selected = on }.padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (glyph != null) Mark(glyph, 20.dp, (if (strong) colors.green else tint).copy(alpha = fade))
        val size = if (strong) 15.sp else 14.sp
        // A fitted size outlives a change of the system's text size, so that starts the text over.
        key(density.fontScale) {
            Text(
                label, color = tint.copy(alpha = fade), fontSize = size, autoSize = TextAutoSize.StepBased(with(density) { 12.dp.toSp() }, size, .5.sp),
                fontWeight = if (strong) FontWeight.Medium else FontWeight.Normal, maxLines = 1,
            )
        }
    }
}

/** The tile a session's rows sit on. */
@Composable
private fun Modifier.onTile(session: Boolean, ends: Boolean): Modifier =
    if (session) background(palette.tile, if (ends) RoundedCornerShape(bottomStart = 16.dp, bottomEnd = 16.dp) else RoundedCornerShape(0.dp))
        .padding(horizontal = 4.dp)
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
    // Rows pass under it, so what shows around its corners is the pane.
    Box(Modifier.fillMaxWidth().background(colors.chrome).padding(top = PANE_GAP.dp)) {
        Row(
            Modifier.fillMaxWidth().height(PANE_ROW.dp).held(pane, item).clip(shape).background(if (item.here) colors.active else colors.tile),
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
    Box(Modifier.fillMaxWidth().height(item.height.dp).onTile(item.session != null, item.ends)) {
        val base = Modifier.fillMaxWidth().height(PANE_ROW.dp).held(pane, item).clip(RoundedCornerShape(13.dp))
        val lines = if (linked && !item.folded) Modifier.guides(item, colors, pane::grown) else Modifier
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
                .clickable(onClickLabel = "Open", role = Role.Tab) { chrome.select(page.id) }
                .semantics {
                    selected = item.selected
                    if (row.waiting) stateDescription = "Not read yet"
                    customActions = listOf(CustomAccessibilityAction("More") { pane.menu = item.key; true })
                }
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
                ) { Mark(Glyph.Down, 19.dp, if (item.selected) ink else colors.muted, Modifier.graphicsLayer { rotationZ = turn }) }
            } else {
                Spacer(Modifier.width(inset))
            }
            PageMark(chrome.browser.pictures, item)
            if (row.waiting) Box(Modifier.padding(start = 11.dp).size(7.dp).background(colors.waiting, CircleShape))
            Text(
                page.displayName, Modifier.weight(1f).padding(start = if (row.waiting) 7.dp else 11.dp, end = 4.dp), color = ink,
                fontSize = 15.sp, fontWeight = if (item.selected) FontWeight.Medium else FontWeight.Normal,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            if (row.pinned) Mark(
                Glyph.Pin, 15.dp, if (item.selected) ink else colors.muted,
                Modifier.padding(end = 2.dp).semantics { contentDescription = "Pinned" },
            )
            if (item.folded) {
                Text(
                    item.count.toString(), Modifier.padding(start = 6.dp, end = 14.dp).semantics { contentDescription = pageCount(item.count) },
                    color = if (item.selected) ink else colors.muted, fontSize = 13.sp,
                )
            } else {
                val quiet = if (item.selected) ink else colors.faint
                if (item.whole && item.here && item.session == null) {
                    MarkButton(
                        Glyph.Plus, "New branch in ${item.group.tree.name}",
                        { chrome.begin(StartRequest(StartMode.Branch, item.group.tree)) }, area = RowButtonArea, size = 20.dp, tint = quiet,
                    )
                }
                MarkButton(Glyph.Close, "Close ${page.displayName}", { chrome.close(page.id) }, area = RowButtonArea, size = 18.dp, tint = quiet)
            }
        }
        PageMenu(chrome, item, sessions)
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
    Box(Modifier.fillMaxWidth().height(item.height.dp).onTile(true, item.ends)) {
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
    Box(Modifier.fillMaxWidth().height(item.height.dp).onTile(item.session != null, item.ends)) {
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
