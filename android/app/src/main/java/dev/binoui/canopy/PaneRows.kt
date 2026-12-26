package dev.binoui.canopy

import androidx.compose.animation.core.EaseOut
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt

/**
 * The rows of the pane. Holding one lifts it: let go for its menu, or take it to another tree,
 * session or place.
 */
@Composable
internal fun PaneRows(chrome: Chrome, items: List<PaneItem>, layout: PaneLayout, sessions: List<SessionName>) {
    val pane = chrome.pane
    val list = pane.list
    val haptics = LocalHapticFeedback.current
    val density = LocalDensity.current.density
    val rows by rememberUpdatedState(items)
    val places by rememberUpdatedState(layout)
    fun aim(lift: Lift) {
        val top = pane.viewTop(places, density)
        lift.aim(places, top + lift.at.y / density, top)
    }
    Box(
        Modifier.fillMaxSize().pointerInput(pane) {
            holdRows(
                pane,
                grip = { at -> pane.grip(rows, at / density, size.width / density) },
                feel = { haptics.performHapticFeedback(HapticFeedbackType.LongPress) },
                aim = ::aim,
                drop = { chrome.browser.arrange(it.action) },
            )
        },
    ) {
        LazyColumn(
            Modifier.fillMaxSize(), list, PaddingValues(start = 8.dp, top = PANE_TOP.dp, end = 8.dp, bottom = 12.dp),
        ) {
            for (item in items) when (item) {
                is PaneItem.Folder -> stickyHeader(item.key, "folder") { Moving { FolderHead(chrome, item) } }
                is PaneItem.End -> stickyHeader(item.key, "end") { Box(Modifier.height(item.height.dp)) }
                is PaneItem.Page -> item(item.key, "page") { Moving { PageRow(chrome, item, sessions) } }
                is PaneItem.Branch -> item(item.key, "branch") { Moving { BranchRow(chrome, item) } }
                is PaneItem.Draft -> item(item.key, "draft") { Moving { DraftRow(chrome, item) } }
                is PaneItem.DraftFolder -> item(item.key, "draft folder") { Moving { DraftFolderHead(item) } }
            }
        }
        val lift = pane.lift?.takeIf { it.moved } ?: return@Box
        lift.drop?.let { DropCue(it) { pane.viewTop(places, density) } }
        Chip(chrome.browser.pictures, lift)
        LaunchedEffect(lift) {
            // Held near an edge, it scrolls the list.
            var last = withFrameNanos { it }
            while (true) {
                val now = withFrameNanos { it }
                val step = 420f * density * (now - last) / 1e9f
                val edge = 34f * density
                val by = when {
                    lift.at.y < edge -> -step
                    lift.at.y > list.layoutInfo.viewportSize.height - edge -> step
                    else -> 0f
                }
                last = now
                if (by != 0f && list.scrollBy(by) != 0f) aim(lift)
            }
        }
    }
}

@Composable
private fun LazyItemScope.Moving(content: @Composable () -> Unit) {
    Box(Modifier.animateItem(tween(200), tween(260, easing = Settle), tween(120))) { content() }
}

/** The top of what the list shows, as [PaneLayout] counts. */
private fun PaneState.viewTop(layout: PaneLayout, density: Float): Float =
    layout.top(list.firstVisibleItemIndex) - PANE_TOP + list.firstVisibleItemScrollOffset / density

/** What a finger at [at] would lift, in dp. The buttons on a row are not part of it. */
private fun PaneState.grip(items: List<PaneItem>, at: Offset, width: Float): PaneItem? {
    if (renaming != null) return null
    val view = list.layoutInfo
    val density = view.viewportSize.width / width
    val y = at.y * density + view.viewportStartOffset
    val under = view.visibleItemsInfo.filter { y >= it.offset && y < it.offset + it.size }.mapNotNull { items.getOrNull(it.index) }
    // The head of a session lies over the rows it hides.
    return when (val item = under.find { it is PaneItem.Folder } ?: under.firstOrNull()) {
        is PaneItem.Folder -> item.takeIf { at.x < width - 52f }
        is PaneItem.Page -> {
            val side = if (item.session == null) 8f else 12f
            val arrow = if (item.whole && item.count > 1) 38f else 0f
            val buttons = if (item.folded) 0f else if (item.whole && item.here && item.session == null) 76f else 38f
            item.takeIf { at.x > side + arrow && at.x < width - side - buttons }
        }
        else -> null
    }
}

private suspend fun PointerInputScope.holdRows(
    pane: PaneState,
    grip: (Offset) -> PaneItem?,
    feel: () -> Unit,
    aim: (Lift) -> Unit,
    drop: (Drop) -> Unit,
) = awaitEachGesture {
    val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
    val item = grip(down.position) ?: return@awaitEachGesture
    val lifted = when (item) {
        is PaneItem.Folder -> Lifted.Session(item.session.id)
        is PaneItem.Page -> item.lifted
        else -> return@awaitEachGesture
    }
    val mouse = down.type == PointerType.Mouse
    val slop = (if (mouse) 6.dp else 9.dp).toPx()
    var menu = mouse && currentEvent.buttons.isSecondaryPressed
    var pulled = false
    if (!menu) {
        val before = withTimeoutOrNull(330L) {
            while (true) {
                val event = awaitPointerEvent(PointerEventPass.Initial)
                val change = event.changes.find { it.id == down.id }
                if (change == null || !change.pressed || event.changes.size > 1) break
                if ((change.position - down.position).getDistance() > slop) {
                    pulled = mouse
                    break
                }
            }
        }
        // It moved or let go before it was held, so this is a tap or a scroll.
        if (before != null && !pulled) return@awaitEachGesture
        // Places mean nothing among the results of a search.
        menu = pane.finding != null
    }
    if (!mouse) feel()
    val lift = Lift(item, lifted, down.position)
    lift.moved = pulled
    if (!menu) pane.lift = lift
    try {
        while (true) {
            val event = awaitPointerEvent(PointerEventPass.Initial)
            val change = event.changes.find { it.id == down.id }
            val taken = change == null || change.isConsumed
            event.changes.forEach { it.consume() }
            if (change == null || taken) break
            if (!change.pressed) {
                if (!lift.moved) pane.menu = item.key else lift.drop?.let(drop)
                break
            }
            if (menu) continue
            lift.at = change.position
            if (!lift.moved) lift.moved = (change.position - down.position).getDistance() > slop
            if (lift.moved) aim(lift)
        }
    } finally {
        pane.lift = null
    }
}

/** Shows where letting go would put what is held. */
@Composable
private fun DropCue(drop: Drop, viewTop: () -> Float) {
    val colors = palette
    Spacer(
        Modifier.fillMaxSize().clipToBounds().drawBehind {
            val top = (drop.top - viewTop()) * density
            val bottom = drop.bottom
            if (bottom == null) {
                val left = (14f + drop.inset).dp.toPx()
                drawLine(colors.green, Offset(left, top), Offset(size.width - left, top), 3.dp.toPx(), StrokeCap.Round)
                drawCircle(colors.green, 4.5.dp.toPx(), Offset(left, top))
            } else {
                val side = 8.dp.toPx()
                val line = 2.dp.toPx()
                val round = CornerRadius(14.dp.toPx())
                val box = Size(size.width - 2 * side, (bottom - drop.top) * density)
                drawRoundRect(colors.green, Offset(side, top), box, round, alpha = .13f)
                drawRoundRect(
                    colors.green, Offset(side + line / 2, top + line / 2), Size(box.width - line, box.height - line), round,
                    Stroke(line),
                )
            }
        },
    )
}

/** What is held, just above the finger, and what letting go on something would do. */
@Composable
private fun Chip(pictures: MapPictures, lift: Lift) {
    val colors = palette
    val shape = RoundedCornerShape(13.dp)
    Row(
        Modifier.layout { measurable, constraints ->
            val chip = measurable.measure(constraints.copy(minWidth = 0, minHeight = 0, maxWidth = minOf(constraints.maxWidth, 236.dp.roundToPx())))
            layout(0, 0) {
                val right = constraints.maxWidth - chip.width - 6.dp.toPx()
                val x = (lift.at.x - 60.dp.toPx()).coerceAtMost(right).coerceAtLeast(4.dp.toPx())
                chip.place(x.roundToInt(), (lift.at.y - chip.height - 26.dp.toPx()).roundToInt())
            }
        }.shadow(12.dp, shape).background(colors.menu, shape).border(1.5.dp, colors.green, shape).heightIn(min = 44.dp)
            .padding(start = 11.dp, top = 6.dp, end = 14.dp, bottom = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val item = lift.item
        if (item is PaneItem.Page) PageMark(pictures, item) else Mark(Glyph.Folder, 22.dp, colors.green)
        Column {
            Text(
                when (item) {
                    is PaneItem.Page -> item.row.page.displayName
                    is PaneItem.Folder -> item.session.title
                    else -> ""
                },
                color = colors.text, fontSize = 15.sp, lineHeight = 19.sp,
                fontWeight = if (item is PaneItem.Folder) FontWeight.SemiBold else FontWeight.Normal,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            lift.drop?.label?.let {
                Text(it, color = colors.ink, fontSize = 13.sp, lineHeight = 17.sp, fontWeight = FontWeight.Medium, maxLines = 1)
            }
        }
    }
}

private val Leaf by lazy(LazyThreadSafetyMode.NONE) { PathParser().parsePathString("M0 5Q2 -1 9 0Q7 6 0 5").toPath() }

/**
 * Draws the lines from a tree's first tab to its linked ones. The way to the page being read is
 * green and ends in a leaf. It grows with [grown], in milliseconds.
 */
internal fun Modifier.guides(item: PaneItem.Page, colors: Palette, grown: () -> Float): Modifier = drawWithCache {
    val index = item.index
    val last = index == item.count - 1
    val leaf = index > 0 && index == item.at
    val stem = Path().apply {
        moveTo(19f, if (index == 0) 35f else if (leaf) 14f else 0f)
        lineTo(19f, PANE_ROW)
    }
    val elbow = Path().apply {
        moveTo(19f, if (leaf || last) 0f else 14f)
        lineTo(19f, 14f)
        quadraticTo(19f, 24f, 30f, 24f)
        lineTo(if (leaf) 37f else 42f, 24f)
    }
    onDrawBehind {
        val lit = index < item.at
        val time = if (lit || leaf) grown() - 52f * index else 0f
        scale(density, Offset.Zero) {
            if (!last) guide(stem, colors, lit, time)
            if (index > 0) guide(elbow, colors, leaf, time)
            if (leaf) {
                val size = Settle.transform(((time - 260f) / 340f).coerceIn(0f, 1f))
                withTransform({
                    translate(36.5f, 17.5f)
                    scale(1.45f, 1.45f, Offset.Zero)
                    scale(size, size, Offset(0f, 5f))
                    rotate(35f * (1f - size), Offset(0f, 5f))
                }) { drawPath(Leaf, colors.green) }
            }
        }
    }
}

private fun DrawScope.guide(path: Path, colors: Palette, lit: Boolean, time: Float) {
    val drawn = if (lit) EaseOut.transform(((time - 90f) / 260f).coerceIn(0f, 1f)) else 1f
    if (drawn == 0f) return
    // Longer than any of the lines, so that sliding it uncovers one from its start.
    val growing = if (drawn < 1f) PathEffect.dashPathEffect(floatArrayOf(80f, 80f), 80f * (1f - drawn)) else null
    val stroke = Stroke(if (lit) 2.1f else 1.4f, cap = StrokeCap.Round, pathEffect = growing)
    drawPath(path, if (lit) colors.green else colors.guide, style = stroke)
}
