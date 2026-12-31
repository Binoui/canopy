package dev.binoui.canopy

import kotlin.math.roundToInt
import uniffi.canopy_android.PageId
import uniffi.canopy_android.PaneAction
import uniffi.canopy_android.PaneAnchor
import uniffi.canopy_android.PaneEntry
import uniffi.canopy_android.PaneGap
import uniffi.canopy_android.PaneSession
import uniffi.canopy_android.TabGroup
import uniffi.canopy_android.TabRow
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId

/** Sizes in the pane's list, in dp. The list draws with them and [PaneLayout] aims with them. */
internal const val PANE_ROW = 48f
internal const val PANE_GAP = 4f
internal const val PANE_TOP = 2f
internal const val PANE_SIDE = 8f
internal const val PREVIEW_COLUMNS = 3
internal const val PREVIEW_HEIGHT = 96f
internal const val PREVIEW_SIDE = 3f

/** What a session is known by before it exists. */
private const val NEW_SESSION = "new"

/** One item of the pane's list. */
internal sealed interface PaneItem {
    val key: String

    /** With the space around it, so that heights add up to positions. */
    val height: Float

    data class Pins(val pins: List<ShelfPin>, val columns: Int) : PaneItem {
        override val key get() = "pins:${pins.first().key}"
        override val height get() = 52f
    }

    /** A row, which may sit on the tile of a session and be the last one there. */
    sealed interface Row : PaneItem {
        val session: String?
        val ends: Boolean
        override val height get() = PANE_ROW + if (ends) PANE_GAP else 0f
    }

    /** The head of a session, below the space that sets its tile apart. */
    data class Folder(val session: PaneSession, val folded: Boolean, val here: Boolean) : PaneItem {
        override val key get() = "s:${session.id}"
        override val height get() = PANE_GAP + PANE_ROW
    }

    /** Ends a session, so that its head scrolls away with it. */
    data class End(val session: String, val apart: Boolean) : PaneItem {
        override val key get() = "e:$session"
        override val height get() = if (apart) PANE_GAP else 0f
    }

    /** An open page. A folded tree shows only the page it was left on. */
    data class Page(
        val group: TabGroup,
        val row: TabRow,
        val index: Int,
        /** Where the page being read is in the tree, or -1. */
        val at: Int,
        val folded: Boolean,
        /** Whether the page being read is in this tree. */
        val here: Boolean,
        override val session: String?,
        override val ends: Boolean,
    ) : Row {
        override val key get() = "p:${row.page.id.ulid}"

        /** How many pages of the tree are listed, or stand behind this row when [folded]. */
        val count get() = group.rows.size
        val selected get() = if (folded) at >= 0 else at == index

        /** The first row stands for its whole tree. */
        val whole get() = index == 0
        val lifted get() = if (whole) Lifted.Tree(group.tree.id) else Lifted.Tab(row.page.id, group.tree.id)
    }

    data class Previews(val tiles: List<Page>) : PaneItem {
        override val key get() = "tiles:${tiles.first().key}"
        override val height get() = PREVIEW_HEIGHT
        val selected get() = tiles.any { it.selected }

        fun tileAt(x: Float, width: Float): Page? {
            if (x < PANE_SIDE || x >= width - PANE_SIDE) return null
            val cell = (width - 2 * PANE_SIDE) / PREVIEW_COLUMNS
            val offset = (x - PANE_SIDE) % cell
            if (offset < PREVIEW_SIDE || offset >= cell - PREVIEW_SIDE) return null
            return tiles.getOrNull(column(x, width).toInt())
        }

        fun gapAt(x: Float, width: Float): Int = column(x, width).roundToInt().coerceIn(0, tiles.size)

        private fun column(x: Float, width: Float) = (x - PANE_SIDE) * PREVIEW_COLUMNS / (width - 2 * PANE_SIDE)
    }

    /** Starts another branch in [tree]. */
    data class Branch(override val session: String, val tree: TreeBadge) : Row {
        override val key get() = "b:$session"
        override val ends get() = true
    }

    /** The page the New page screen is about to make. */
    data class Draft(override val session: String?, override val ends: Boolean) : Row {
        override val key get() = "draft"
    }

    /** The session the New page screen is about to make. */
    data class DraftFolder(val title: String) : PaneItem {
        override val key get() = "s:$NEW_SESSION"
        override val height get() = PANE_GAP + PANE_ROW
    }
}

/**
 * The pane's list for [entries], with [page] of [tree] being read. While [finding], everything that
 * matches shows and folds wait.
 */
internal fun paneItems(
    entries: List<PaneEntry>,
    page: PageId?,
    tree: TreeId?,
    finding: Boolean = false,
    draft: StartRequest? = null,
    pins: List<ShelfPin> = emptyList(),
): List<PaneItem> = buildList {
    if (!finding) {
        val (sites, projects) = pins.partition { it is ShelfPin.Site }
        sites.chunked(4).forEach { add(PaneItem.Pins(it, 4)) }
        projects.chunked(2).forEach { add(PaneItem.Pins(it, 2)) }
    }
    val drafting = draft?.takeUnless { finding }

    fun rows(group: TabGroup, session: String?, last: Boolean) {
        val folded = group.folded && group.rows.size > 1 && !finding
        val shown = if (folded) listOf(group.rows.find { it.page.id == group.rest } ?: group.rows.first()) else group.rows
        val at = group.rows.indexOfFirst { it.page.id == page }
        val growing = drafting?.mode == StartMode.Branch && drafting.tree?.id == group.tree.id
        val pages = shown.mapIndexed { index, row ->
            val ends = last && !growing && index == shown.lastIndex
            PaneItem.Page(group, row, index, at, folded, group.tree.id == tree, session, ends)
        }
        if (finding) addAll(pages)
        else {
            add(pages.first())
            pages.drop(1).chunked(PREVIEW_COLUMNS).forEach { add(PaneItem.Previews(it)) }
        }
        if (growing) add(PaneItem.Draft(session, last))
    }

    var placed = drafting == null || drafting.mode == StartMode.Edit || drafting.mode == StartMode.Branch
    entries.forEachIndexed { index, entry ->
        when (entry) {
            is PaneEntry.Tree -> rows(entry.group, null, false)
            is PaneEntry.Session -> {
                val session = entry.session
                val folded = session.folded && !finding
                val current = session.trees.find { it.tree.id == tree }
                add(PaneItem.Folder(session, folded, here = folded && current != null))
                if (!folded) {
                    session.trees.forEach { rows(it, session.id, finding && it === session.trees.last()) }
                    if (drafting?.mode == StartMode.Tree && drafting.session?.id == session.id) {
                        add(PaneItem.Draft(session.id, false))
                        placed = true
                    }
                    if (!finding) add(PaneItem.Branch(session.id, session.branchTree(tree)))
                }
                add(PaneItem.End(session.id, apart = entries.getOrNull(index + 1) !is PaneEntry.Session))
            }
        }
    }
    if (!placed && drafting != null) {
        val session = drafting.mode == StartMode.Session
        if (session) add(PaneItem.DraftFolder(drafting.title.ifBlank { "New session" }))
        add(PaneItem.Draft(NEW_SESSION.takeIf { session }, session))
    }
}

/** The tree of a session that a new branch grows in: the one with [tree] being read, or the first. */
internal fun PaneSession.branchTree(tree: TreeId?): TreeBadge = (trees.find { it.tree.id == tree } ?: trees.first()).tree

/** What a finger holds. */
internal sealed interface Lifted {
    data class Session(val id: String) : Lifted
    data class Tree(val id: TreeId) : Lifted
    data class Tab(val page: PageId, val tree: TreeId) : Lifted
}

/**
 * What letting go would do, and where to show it: a line at [top], or with a [bottom] a box around
 * what it lands on, which says so with [label]. [inset] is from the sides of the rows.
 */
internal data class Drop(
    val action: PaneAction,
    val top: Float,
    val bottom: Float? = null,
    val inset: Float = 0f,
    val label: String? = null,
    val column: Int? = null,
)

/** Where everything in the pane's list is, in dp from the top of its content. */
internal class PaneLayout(private val items: List<PaneItem>) {
    private val tops = FloatArray(items.size + 1).also { tops ->
        tops[0] = PANE_TOP
        items.forEachIndexed { index, item -> tops[index + 1] = tops[index] + item.height }
    }

    private val firstRow = top(items.indexOfFirst { it !is PaneItem.Pins })

    /** The rows of one tree. */
    private class Rows(val tree: TreeId, val top: Float) {
        val pages = mutableListOf<PageId>()
        val previews = mutableListOf<PaneItem.Previews>()
        var bottom = top
    }

    /** A session, or a tree that is in none. [members] are its trees, also when it is folded. */
    private class Block(val session: String?, val members: List<TreeId>, val top: Float) {
        val trees = mutableListOf<Rows>()
        var bottom = top + PANE_ROW
    }

    private val blocks by lazy(LazyThreadSafetyMode.NONE) {
        buildList {
            items.forEachIndexed { index, item ->
                val top = tops[index]
                when (item) {
                    is PaneItem.Folder -> add(Block(item.session.id, item.session.trees.map { it.tree.id }, top + PANE_GAP))
                    is PaneItem.Page -> {
                        val tree = item.group.tree.id
                        if (item.whole) {
                            if (item.session == null) add(Block(null, listOf(tree), top))
                            last().trees += Rows(tree, top)
                        }
                        last().trees.last().pages += item.row.page.id
                        last().trees.last().bottom = top + PANE_ROW
                        last().bottom = tops[index + 1]
                    }
                    is PaneItem.Previews -> {
                        val rows = last().trees.last()
                        rows.previews += item
                        rows.pages += item.tiles.map { it.row.page.id }
                        rows.bottom = tops[index + 1]
                        last().bottom = rows.bottom
                    }
                    is PaneItem.Branch -> last().bottom = tops[index + 1]
                    is PaneItem.Draft -> if (item.session != null && item.session == lastOrNull()?.session) last().bottom = tops[index + 1]
                    is PaneItem.Pins, is PaneItem.End, is PaneItem.DraftFolder -> Unit
                }
            }
        }
    }

    /** The top of the item at [index]. */
    fun top(index: Int): Float = tops[index.coerceIn(tops.indices)]

    /** Where [lifted] would go if it were let go at [y], while the list shows from [viewTop] down. */
    fun aim(lifted: Lifted, y: Float, viewTop: Float = 0f, x: Float = 0f, width: Float = 280f): Drop? {
        if (y < firstRow) return null
        val block = blocks.find { y < it.bottom } ?: blocks.lastOrNull() ?: return null
        if (y > block.bottom) return beside(lifted, block, after = true)
        if (lifted is Lifted.Session) {
            if (block.session == lifted.id) return null
            return beside(lifted, block, after = y >= (block.top + block.bottom) / 2)
        }
        if (block.session == null) {
            val edge = minOf(14f, (block.bottom - block.top) * .27f)
            if (y < block.top + edge) return beside(lifted, block, after = false)
            if (y > block.bottom - edge) return beside(lifted, block, after = true)
            val rows = block.trees.first()
            return when {
                lifted is Lifted.Tab -> onto(lifted, rows, x, y, width)
                lifted !is Lifted.Tree || lifted.id == rows.tree -> null
                else -> Drop(PaneAction.NewSession(lifted.id, rows.tree), rows.top, rows.bottom, label = "New session")
            }
        }
        if (y < block.top + 12f) return beside(lifted, block, after = false)
        // The head stays in view while its session scrolls under it.
        val head = (viewTop + PANE_GAP).coerceIn(block.top, block.bottom - PANE_ROW)
        if (block.trees.isEmpty() || y < head + PANE_ROW) {
            return within(lifted, block.members.first(), after = false, head)
                ?.copy(bottom = head + PANE_ROW, inset = 0f, label = "Move here")
        }
        for (rows in block.trees) {
            if (y >= rows.bottom) continue
            if (lifted is Lifted.Tab) return onto(lifted, rows, x, y, width)
            val after = y >= (rows.top + rows.bottom) / 2
            return within(lifted, rows.tree, after, if (after) rows.bottom else rows.top)
        }
        if (y > block.bottom - 10f) return beside(lifted, block, after = true)
        val last = block.trees.last()
        return within(lifted, last.tree, after = true, last.bottom)
    }

    /** Between two entries of the pane, in no session. */
    private fun beside(lifted: Lifted, block: Block, after: Boolean): Drop? {
        val held = (lifted as? Lifted.Tree)?.id
        val other = block.members.find { it != held }
        val action = when {
            other != null -> put(lifted, PaneGap(if (block.session == null) PaneAnchor.Tree(other) else PaneAnchor.Session(other), after))
            // The only tree of a session has nothing left to stand beside.
            block.session != null && held != null -> PaneAction.MoveTree(held, null)
            else -> return null
        }
        return Drop(action, if (after) block.bottom + 1f else block.top - 1f)
    }

    /** Next to [tree], in its session. */
    private fun within(lifted: Lifted, tree: TreeId, after: Boolean, top: Float): Drop? {
        if (lifted == Lifted.Tree(tree)) return null
        return Drop(put(lifted, PaneGap(PaneAnchor.Tree(tree), after)), top, inset = 10f)
    }

    /** A linked tab over a tree joins it, or takes another place in its own. */
    private fun onto(lifted: Lifted.Tab, rows: Rows, x: Float, y: Float, width: Float): Drop? {
        if (rows.tree != lifted.tree) {
            return Drop(PaneAction.MoveTab(lifted.page, rows.tree), rows.top, rows.bottom, label = "Join this tree")
        }
        val from = rows.pages.indexOf(lifted.page)
        val first = rows.top + PANE_ROW
        val line = ((y - first).coerceAtLeast(0f) / PREVIEW_HEIGHT).toInt()
        val previews = rows.previews.getOrNull(line)
        val column = if (y < first) 0 else previews?.gapAt(x, width)
        val to = if (previews == null || column == null) rows.pages.size else previews.tiles.first().index + column
        if (to == from || to == from + 1) return null
        return Drop(PaneAction.PlaceTab(lifted.page, rows.pages[to - 1], true), first + line * PREVIEW_HEIGHT, column = column)
    }

    private fun put(lifted: Lifted, gap: PaneGap): PaneAction = when (lifted) {
        is Lifted.Session -> PaneAction.PlaceSession(lifted.id, gap)
        is Lifted.Tree -> PaneAction.PlaceTree(lifted.id, gap)
        is Lifted.Tab -> PaneAction.DetachTab(lifted.page, gap)
    }
}
