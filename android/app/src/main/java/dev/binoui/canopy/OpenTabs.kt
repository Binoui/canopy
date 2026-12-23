package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.flow.first
import uniffi.canopy_android.NamedSession
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TabGroup
import uniffi.canopy_android.TabRow
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.WorkspaceAction

internal data class TabSection(val group: TabGroup, val expanded: Boolean, val heading: String?)

internal fun tabSections(
    groups: List<TabGroup>,
    folded: Set<TreeId>,
    searching: Boolean,
    sessions: List<NamedSession> = emptyList(),
) = sessionSections(groups, sessions) { it.tree.id }.flatMap { section ->
    section.trees.mapIndexed { index, group ->
        TabSection(group, searching || group.tree.id !in folded, section.heading?.takeIf { index == 0 })
    }
}

internal fun List<TabSection>.activeTabIndex(page: PageId?): Int? {
    if (page == null) return null
    var index = 0
    for ((group, expanded) in this) {
        index++
        if (!expanded) continue
        val row = group.rows.indexOfFirst { it.page.id == page }
        if (row >= 0) return index + row
        index += group.rows.size
    }
    return null
}

@Composable
internal fun OpenTabs(
    groups: List<TabGroup>?,
    sessions: List<NamedSession>,
    treeActions: (TreeId) -> Unit,
    updateSession: (WorkspaceAction) -> Unit,
    search: String?,
    active: PageId?,
    pictures: MapPictures,
    back: () -> Unit,
    onSearch: (String) -> Unit,
    open: (PageId) -> Unit,
    close: (PageId) -> Unit,
    newTab: (TreeBadge) -> Unit,
    newTree: () -> Unit,
    history: () -> Unit,
    elsewhere: () -> Unit,
    islands: () -> Unit,
    settings: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val searching = search != null
    var editing by remember { mutableStateOf<TreeBadge?>(null) }
    editing?.let { tree ->
        SessionEditor(tree, sessions, dismiss = { editing = null }) { action ->
            editing = null
            updateSession(action)
        }
    }
    var folded by remember { mutableStateOf(emptySet<TreeId>()) }
    val sections = remember(groups, folded, searching, sessions) { tabSections(groups.orEmpty(), folded, searching, sessions) }
    var revealed by remember { mutableStateOf(false) }
    val tabs = rememberLazyListState()
    val results = rememberLazyListState()
    LaunchedEffect(search) { if (searching) results.requestScrollToItem(0) }

    Column(Modifier.fillMaxSize().background(colors.surfaceContainerLow).semantics { paneTitle = "Open tabs" }) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 3.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MarkButton(Glyph.Back, if (searching) "Exit search" else "Back", back)
            if (search != null) {
                TabSearch(search, onSearch, Modifier.weight(1f).padding(end = 8.dp))
            } else {
                Text("Open tabs", Modifier.weight(1f), fontSize = 19.sp, fontWeight = FontWeight.SemiBold)
                MarkButton(Glyph.Search, "Find a tab or session", { onSearch("") })
                ProfileButton()
                Box {
                    var menu by remember { mutableStateOf(false) }
                    MarkButton(Glyph.More, "Open tabs menu", { menu = true })
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        if (sections.isNotEmpty()) {
                            val expand = sections.any { !it.expanded }
                            DropdownMenuItem(text = { Text(if (expand) "Expand all" else "Collapse all") }, onClick = {
                                menu = false
                                folded = if (expand) emptySet() else sections.mapTo(mutableSetOf()) { it.group.tree.id }
                                tabs.requestScrollToItem(0)
                            })
                        }
                        DropdownMenuItem(text = { Text("New tree") }, onClick = newTree)
                        DropdownMenuItem(text = { Text("Elsewhere") }, onClick = elsewhere)
                        DropdownMenuItem(text = { Text("History") }, onClick = history)
                        DropdownMenuItem(text = { Text("Islands") }, onClick = islands)
                        DropdownMenuItem(text = { Text("Settings") }, onClick = settings)
                    }
                }
            }
        }
        when {
            groups == null -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                CircularProgressIndicator()
            }
            groups.isEmpty() -> Column(
                Modifier.fillMaxSize(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Text(if (searching) "No matching tabs" else "No open tabs", color = colors.onSurfaceVariant)
                if (!searching) {
                    TextButton(onClick = newTree) { Text("New tree") }
                    TextButton(onClick = history) { Text("History") }
                }
            }
            else -> {
                LaunchedEffect(searching, active, sessions) {
                    if (searching || revealed) return@LaunchedEffect
                    val index = sections.activeTabIndex(active) ?: return@LaunchedEffect
                    revealed = true
                    val layout = snapshotFlow { tabs.layoutInfo }.first { it.totalItemsCount > 0 }
                    val row = layout.visibleItemsInfo.firstOrNull { it.index == index }
                    if (row == null || row.offset + row.size > layout.viewportEndOffset) {
                        tabs.scrollToItem(index, -layout.viewportEndOffset / 2)
                    }
                }
                LazyColumn(
                    state = if (searching) results else tabs,
                    modifier = Modifier.fillMaxSize().padding(horizontal = 10.dp),
                    contentPadding = PaddingValues(bottom = 12.dp),
                ) {
                    sections.forEach { (group, expanded, heading) ->
                        val tree = group.tree
                        stickyHeader(key = "session:${tree.id.rootUlid}") {
                            Column(Modifier.background(colors.surfaceContainerLow)) {
                                heading?.let { SessionTitle(it) }
                                TreeHeader(
                                    group, expanded, searching, group.rows.any { it.page.id == active },
                                    toggle = { folded = if (expanded) folded + tree.id else folded - tree.id },
                                    add = { newTab(tree) },
                                    session = { editing = tree },
                                    actions = { treeActions(tree.id) },
                                )
                            }
                        }
                        if (expanded) {
                            items(group.rows, key = { "tab:${it.page.id.ulid}" }) { tab ->
                                OpenTabRow(
                                    tab, tab.page.id == active, pictures,
                                    open = { open(tab.page.id) }, close = { close(tab.page.id) },
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun TabSearch(query: String, onChange: (String) -> Unit, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    val focus = remember { FocusRequester() }
    val label = "Find a tab or session"
    Row(modifier.background(colors.surface, CircleShape).padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        BasicTextField(
            value = query,
            onValueChange = onChange,
            modifier = Modifier.weight(1f).focusRequester(focus).semantics { contentDescription = label },
            textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
            cursorBrush = SolidColor(colors.primary),
            singleLine = true,
            decorationBox = { field ->
                Box {
                    if (query.isEmpty()) Text(label, color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    field()
                }
            },
        )
        MarkButton(Glyph.Close, "Clear search", {
            onChange("")
            focus.requestFocus()
        })
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
}

@Composable
private fun TreeHeader(
    group: TabGroup,
    expanded: Boolean,
    searching: Boolean,
    current: Boolean,
    toggle: () -> Unit,
    add: () -> Unit,
    session: () -> Unit,
    actions: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val tree = group.tree
    val ink = if (current) colors.primary else colors.onSurface
    val accent = if (tree.id.rootUlid.hashCode() % 2 == 0) colors.secondary else colors.tertiary
    Column(Modifier.background(colors.surfaceContainerLow)) {
        HorizontalDivider(color = colors.outlineVariant.copy(alpha = .55f))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier.weight(1f).heightIn(min = 50.dp)
                    .then(if (searching) Modifier else Modifier.clickable(role = Role.Button, onClick = toggle))
                    .semantics {
                        heading()
                        if (!searching) stateDescription = if (expanded) "Expanded" else "Collapsed"
                    }.padding(start = 7.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Box(
                    Modifier.size(25.dp).background(if (current) colors.primary else accent.copy(alpha = .13f), RoundedCornerShape(8.dp)),
                    contentAlignment = Alignment.Center,
                ) { Mark(Glyph.Session, 18.dp, if (current) colors.onPrimary else accent) }
                if (!searching) Mark(if (expanded) Glyph.Down else Glyph.Forward, 14.dp, colors.onSurfaceVariant)
                Text(
                    tree.name, Modifier.weight(1f, fill = false), color = ink, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    fontWeight = FontWeight.SemiBold, fontSize = 15.sp,
                )
                Text(group.rows.size.toString(), style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant)
            }
            MarkButton(Glyph.Plus, "New tab in ${tree.name}", add)
            Box {
                var menu by remember { mutableStateOf(false) }
                MarkButton(Glyph.More, "Tree and session actions for ${tree.name}", { menu = true })
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text("Manage session") }, onClick = { menu = false; session() })
                    DropdownMenuItem(text = { Text("Tree actions") }, onClick = { menu = false; actions() })
                }
            }
        }
    }
}

@Composable
private fun OpenTabRow(tab: TabRow, current: Boolean, pictures: MapPictures, open: () -> Unit, close: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val page = tab.page
    val ink = if (current) colors.primary else colors.onSurfaceVariant
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp))
            .background(if (current) colors.primaryContainer else Color.Transparent),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = 48.dp).clickable(role = Role.Button, onClick = open)
                .semantics { selected = current }.padding(start = 30.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            PageIcon(pictures, page, 21.dp)
            if (tab.waiting) {
                Box(Modifier.size(6.dp).background(waitingColor(), CircleShape).semantics { contentDescription = "Waiting" })
            }
            Text(
                page.displayName, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis,
                color = if (current) colors.onPrimaryContainer else colors.onSurface,
                fontSize = 14.sp, fontWeight = if (current) FontWeight.SemiBold else FontWeight.Medium,
            )
            if (tab.pinned) Box(Modifier.semantics { contentDescription = "Pinned" }) { Mark(Glyph.Pin, 16.dp, ink) }
            if (current) Mark(Glyph.Check, 16.dp, ink)
        }
        Box(
            Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = close)
                .semantics { contentDescription = "Close ${page.displayName}" },
            contentAlignment = Alignment.Center,
        ) { Mark(Glyph.Close, 16.dp, ink) }
    }
}
