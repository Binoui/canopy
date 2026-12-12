package dev.binoui.canopy

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.OutlinePage
import uniffi.canopy_android.PageId
import uniffi.canopy_android.Showing
import uniffi.canopy_android.TreeId

internal data class OutlineRow(
    val node: OutlinePage,
    val depth: Int,
    val last: Boolean,
    val rails: Int,
    val folded: Int = 0,
)

// Order by logical parent. A branch start is a peer of the root even though both
// share a tree in storage. Only fold unshared, archived steps, never a fork.
internal fun outlineRows(pages: List<OutlinePage>, current: PageId?, expanded: Boolean): List<OutlineRow> {
    val children = pages.groupBy { it.parent }
    val stack = ArrayDeque<OutlineRow>()
    fun push(parent: PageId?, depth: Int, rails: Int) {
        val siblings = children[parent].orEmpty()
        for (i in siblings.indices.reversed()) {
            stack.addLast(OutlineRow(siblings[i], depth, i == siblings.lastIndex, rails))
        }
    }
    push(null, 0, 0)
    return buildList {
        while (stack.isNotEmpty()) {
            val row = stack.removeLast()
            var node = row.node
            var count = 0
            while (!expanded && row.depth > 0 && node.trail && node.page.id != current) {
                val child = children[node.page.id]?.singleOrNull() ?: break
                node = child
                count++
            }
            if (count > 1) {
                add(row.copy(folded = count))
                stack.addLast(row.copy(node = node))
            } else {
                add(row)
                val rails = if (row.last || row.depth == 0) row.rails else row.rails or (1 shl row.depth)
                push(row.node.page.id, minOf(3, row.depth + 1), rails)
            }
        }
    }
}

@Composable
internal fun TreeNavigator(
    request: Panel.Navigator,
    data: PanelData.Navigator?,
    showing: Showing?,
    count: Int,
    pictures: MapPictures,
    change: (Panel.Navigator) -> Unit,
    dismiss: () -> Unit,
    start: (StartMode) -> Unit,
    open: (TreeId, PageId?) -> Unit,
    pin: (PageId, Boolean) -> Unit,
    close: () -> Unit,
    next: (PageId) -> Unit,
    treeActions: (TreeId) -> Unit,
    pageActions: (PageId) -> Unit,
    map: () -> Unit,
    queue: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val tree = request.tree
    val active = tree != null && tree == showing?.tree?.id
    val snapshot = data?.takeIf { it.request.tree == tree }
    val card = data?.trees?.find { it.tree.id == tree }
    val waiting = if (active) showing?.next?.waiting else card?.waiting
    val title = if (tree == null) "Open trees · $count" else card?.tree?.name ?: showing?.tree?.name.orEmpty()
    val pages = snapshot?.pages.orEmpty()
    Surface(
        modifier = Modifier.fillMaxWidth().padding(top = 24.dp).semantics { paneTitle = title },
        color = colors.surfaceContainerLow,
        shape = RoundedCornerShape(topStart = 25.dp, topEnd = 25.dp),
    ) {
        val fixedDirectory = tree == null && count > 6
        Column(if (fixedDirectory) Modifier.fillMaxHeight(.9f) else Modifier) {
            Box(
                Modifier.fillMaxWidth().height(22.dp)
                    .pointerInput(Unit) {
                        var drag = 0f
                        detectVerticalDragGestures(
                            onDragStart = { drag = 0f },
                            onDragEnd = { if (drag > 24.dp.toPx()) dismiss() },
                        ) { change, delta -> change.consume(); drag += delta }
                    },
                contentAlignment = Alignment.Center,
            ) { Box(Modifier.size(36.dp, 4.dp).background(colors.onSurface.copy(alpha = .32f), CircleShape)) }
            Row(
                Modifier.fillMaxWidth().padding(start = 16.dp, end = 12.dp, bottom = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (tree != null) {
                    if (active) Mark(Glyph.Canopy, 23.dp, colors.primary)
                    else MarkButton(Glyph.Back, "All trees", { change(Panel.Navigator(null)) })
                }
                Column(
                    Modifier.weight(1f).then(if (tree != null) Modifier.clickable { treeActions(tree) } else Modifier),
                ) {
                    Text(title, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (tree != null) {
                        val detail = pageCount(pages.size) + if (waiting != null && waiting > 0u) " · $waiting waiting" else ""
                        Text(detail, color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
                    }
                }
                if (tree == null || active) {
                    Surface(
                        onClick = { start(if (active) StartMode.Branch else StartMode.NewTree) },
                        color = colors.primaryContainer, shape = CircleShape,
                    ) {
                        Row(Modifier.heightIn(min = 44.dp).padding(horizontal = 12.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            Mark(Glyph.Plus, 17.dp, colors.primary)
                            Text(if (active) "New branch" else "New tree", color = colors.primary, style = MaterialTheme.typography.labelLarge)
                        }
                    }
                } else MarkButton(Glyph.More, "Tree actions", { treeActions(tree) })
            }
            if (tree == null) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 14.dp).clip(CircleShape)
                        .background(colors.surfaceContainerHigh).padding(horizontal = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Mark(Glyph.Search, 19.dp, colors.onSurfaceVariant)
                    BasicTextField(
                        value = request.query,
                        onValueChange = { change(request.copy(query = it)) },
                        singleLine = true,
                        textStyle = MaterialTheme.typography.bodyMedium.copy(color = colors.onSurface),
                        cursorBrush = SolidColor(colors.primary),
                        modifier = Modifier.weight(1f).heightIn(min = 48.dp).semantics { contentDescription = "Find a tree or page" },
                        decorationBox = { field ->
                            Box(contentAlignment = Alignment.CenterStart) {
                                if (request.query.isEmpty()) Text("Find a tree or page", color = colors.onSurfaceVariant, fontSize = 14.sp)
                                field()
                            }
                        },
                    )
                    if (request.query.isNotEmpty()) MarkButton(Glyph.Close, "Clear search", { change(Panel.Navigator(null)) })
                }
            }
            Box(
                Modifier.weight(1f, fill = fixedDirectory).fillMaxWidth(),
                contentAlignment = if (snapshot == null) Alignment.Center else Alignment.TopCenter,
            ) {
                when {
                    snapshot == null -> CircularProgressIndicator(Modifier.padding(32.dp))
                    tree == null -> Directory(snapshot, pictures, open, change, treeActions)
                    else -> Outline(pages, showing?.page?.id, pictures, { open(tree, it) }, pin, pageActions)
                }
            }
            HorizontalDivider(color = colors.outlineVariant.copy(alpha = .45f))
            if (active && showing != null && tree != null) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val upNext = showing.next
                    if (showing.canCloseBranch) {
                        Surface(onClick = close, modifier = Modifier.weight(1f), color = colors.surfaceContainerHigh,
                            shape = RoundedCornerShape(15.dp)) {
                            Row(Modifier.heightIn(min = 52.dp), horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
                                verticalAlignment = Alignment.CenterVertically) {
                                Mark(Glyph.Close, 17.dp)
                                Text("Close branch", fontSize = 14.sp, fontWeight = FontWeight.Medium)
                            }
                        }
                    } else {
                        TextButton(onClick = map, modifier = Modifier.weight(1f)) { Text("Flow map") }
                    }
                    if (upNext != null) {
                        Row(Modifier.weight(1.15f).heightIn(min = 52.dp).clip(RoundedCornerShape(15.dp))
                            .background(colors.primaryContainer).combinedClickable(onClick = { next(upNext.page.id) }, onLongClick = queue)
                            .padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text("Next page", fontSize = 11.sp, lineHeight = 15.sp, color = colors.onPrimaryContainer)
                                Text(upNext.page.displayName, color = colors.primary, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                    fontSize = 13.sp, lineHeight = 17.sp, fontWeight = FontWeight.Medium)
                            }
                            Mark(Glyph.Arrow, 18.dp, colors.primary)
                        }
                    } else {
                        TextButton(onClick = { treeActions(tree) }, modifier = Modifier.weight(1f)) { Text("Tree actions") }
                    }
                }
            } else if (tree == null) {
                TextButton(onClick = map, modifier = Modifier.fillMaxWidth()) { Text("Islands, shelf and history") }
            }
        }
    }
}

@Composable
private fun Directory(
    data: PanelData.Navigator,
    pictures: MapPictures,
    open: (TreeId, PageId?) -> Unit,
    change: (Panel.Navigator) -> Unit,
    actions: (TreeId) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val query = data.request.query.trim()
    val matches = remember(data.pages) { data.pages.groupBy { it.tree } }
    val trees = data.trees.filter { it.tree.name.contains(query, true) || it.tree.id in matches }
    val state = rememberLazyListState()
    LaunchedEffect(query) { state.scrollToItem(0) }
    LazyColumn(Modifier.fillMaxWidth(), state = state, contentPadding = PaddingValues(10.dp)) {
        if (trees.isEmpty()) item {
            Text(if (query.isBlank()) "No open trees" else "No trees or pages found", Modifier.padding(16.dp))
        }
        trees.forEach { card ->
            val id = card.tree.id
            item(key = id.rootUlid) {
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 60.dp).clip(RoundedCornerShape(13.dp))
                        .background(if (card.here) colors.primaryContainer else Color.Transparent)
                        .combinedClickable(onClick = { open(id, null) }, onLongClick = { actions(id) }).padding(start = 10.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Box(Modifier.size(32.dp)) {
                        SiteIcon(pictures, card.resting.site, 25.dp)
                        if (card.resting.site != card.tree.site) SiteIcon(pictures, card.tree.site, 17.dp, Modifier.align(Alignment.BottomEnd))
                    }
                    val detail = if (card.resting.displayName == card.tree.name) card.resting.site else card.resting.displayName
                    ShortLabel(card.tree.name, detail, Modifier.weight(1f), card.here)
                    if (card.waiting > 0u) Dot()
                    Text(card.pages.toString(), style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant)
                    MarkButton(Glyph.Forward, "Show pages in ${card.tree.name}", { change(Panel.Navigator(id)) })
                }
            }
            items(matches[id].orEmpty().filter { it.page.id != card.resting.id }, key = { "hit:${it.page.id.ulid}" }) { row ->
                Row(Modifier.fillMaxWidth().heightIn(min = 50.dp).clickable { open(id, row.page.id) }.padding(start = 50.dp, end = 10.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    SiteIcon(pictures, row.page.site, 20.dp)
                    ShortLabel(row.page.displayName, row.page.site, Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun Dot() = Box(Modifier.size(7.dp).background(MaterialTheme.colorScheme.primary, CircleShape))

@Composable
private fun Outline(
    pages: List<OutlinePage>,
    current: PageId?,
    pictures: MapPictures,
    open: (PageId) -> Unit,
    pin: (PageId, Boolean) -> Unit,
    actions: (PageId) -> Unit,
) {
    var expanded by remember(pages.firstOrNull()?.tree) { mutableStateOf(false) }
    val rows = remember(pages, current, expanded) { outlineRows(pages, current, expanded) }
    val colors = MaterialTheme.colorScheme
    val list = rememberLazyListState()
    LaunchedEffect(current, rows) {
        val index = rows.indexOfFirst { it.node.page.id == current }
        if (index >= 0 && list.layoutInfo.visibleItemsInfo.none { it.index == index }) list.scrollToItem((index - 2).coerceAtLeast(0))
    }
    LazyColumn(Modifier.fillMaxWidth(), state = list, contentPadding = PaddingValues(horizontal = 10.dp, vertical = 6.dp)) {
        items(rows, key = { it.node.page.id.ulid }) { row ->
            val node = row.node
            val page = node.page
            val active = page.id == current
            val branch = if (active) colors.primary else colors.onSurfaceVariant.copy(alpha = .5f)
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp))
                    .background(if (active) colors.primaryContainer else Color.Transparent)
                    .combinedClickable(onClick = { if (row.folded > 0) expanded = true else open(page.id) },
                        onLongClick = { if (row.folded > 0) expanded = true else actions(page.id) }),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Canvas(Modifier.width((10 + 21 * row.depth).dp).height(48.dp)) {
                    val stroke = 1.4.dp.toPx()
                    for (i in 1 until row.depth) if (row.rails and (1 shl i) != 0) {
                        val x = (21 * i).dp.toPx()
                        drawLine(branch, Offset(x, 0f), Offset(x, size.height), stroke)
                    }
                    if (row.depth > 0) {
                        val x = size.width - 10.dp.toPx()
                        val y = size.height / 2
                        drawPath(Path().apply {
                            moveTo(x, 0f)
                            lineTo(x, y - 5.dp.toPx())
                            quadraticTo(x, y, x + 5.dp.toPx(), y)
                            lineTo(size.width - 2.dp.toPx(), y)
                        }, branch, style = Stroke(stroke))
                        if (!row.last || row.folded > 0) drawLine(branch, Offset(x, y), Offset(x, size.height), stroke)
                    }
                }
                if (row.folded > 0) {
                    Mark(Glyph.Down, 16.dp, colors.onSurfaceVariant)
                    Text("Show ${row.folded} steps", Modifier.padding(start = 8.dp), color = colors.onSurfaceVariant, fontSize = 12.sp)
                } else {
                    SiteIcon(pictures, page.site, 21.dp)
                    Text(page.displayName, Modifier.weight(1f).padding(horizontal = 10.dp),
                        fontSize = 14.sp, color = if (active) colors.primary else colors.onSurface,
                        maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal)
                    when {
                        node.waiting -> {
                            Dot()
                            Text("Waiting", Modifier.padding(horizontal = 10.dp), style = MaterialTheme.typography.labelSmall,
                                color = colors.onSurfaceVariant)
                        }
                        active -> Text(if (node.pinned) "Pinned · Now" else "Now", Modifier.padding(end = 10.dp),
                            color = colors.primary, style = MaterialTheme.typography.labelMedium)
                        else -> MarkButton(Glyph.Pin, if (node.pinned) "Unpin ${page.displayName}" else "Pin ${page.displayName}",
                            { pin(page.id, !node.pinned) }, selected = node.pinned)
                    }
                }
            }
        }
        if (expanded) item { TextButton(onClick = { expanded = false }) { Text("Fold steps") } }
    }
}
