package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.PageId
import uniffi.canopy_android.PaneAction
import uniffi.canopy_android.PaneAnchor
import uniffi.canopy_android.PaneEntry
import uniffi.canopy_android.PaneGap
import uniffi.canopy_android.PaneSession
import uniffi.canopy_android.TabGroup
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TabRow
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId

class PaneModelTest {
    private fun page(id: String) = PageId(id)
    private fun tree(id: String) = TreeId(id)

    private fun group(tree: String, vararg pages: String, folded: Boolean = false, rest: String = pages.last()) = TabGroup(
        TreeBadge(tree(tree), "Tree $tree", "example.org", TabKind.WEB), folded, page(rest),
        pages.map { TabRow(PageBadge(TabKind.WEB, page(it), it, "https://example.org/$it", "example.org"), false, false, null) },
    )

    private fun alone(tree: String, vararg pages: String, folded: Boolean = false, rest: String = pages.last()) =
        PaneEntry.Tree(group(tree, *pages, folded = folded, rest = rest))

    private fun session(id: String, vararg trees: TabGroup, folded: Boolean = false) =
        PaneEntry.Session(PaneSession(id, "Session $id", folded, false, trees.toList()))

    private fun keys(items: List<PaneItem>) = items.map { it.key }

    // A trip of two trees between two trees on their own.
    private val pane = listOf(
        alone("a", "a1", "a2", "a3"),
        session("trip", group("b", "b1", "b2"), group("c", "c1")),
        alone("d", "d1"),
    )

    @Test
    fun thePageBeingReadIsMarkedInItsTreeAndNowhereElse() {
        val pages = paneItems(pane, page("a2"), tree("a")).filterIsInstance<PaneItem.Page>()
        assertEquals(listOf("a2"), pages.filter { it.selected }.map { it.row.page.name })
        assertEquals(listOf("a1", "a2", "a3"), pages.filter { it.here }.map { it.row.page.name })
        assertEquals(listOf("a1", "b1", "c1", "d1"), pages.filter { it.whole }.map { it.row.page.name })
    }

    @Test
    fun aFoldedTreeShowsThePageItWasLeftOnAndStandsForAllOfThem() {
        val entries = listOf(alone("a", "a1", "a2", "a3", folded = true, rest = "a2"))
        val row = paneItems(entries, page("a3"), tree("a")).single() as PaneItem.Page
        assertEquals("a2", row.row.page.name)
        assertEquals(3, row.count)
        assertTrue(row.selected)
        assertEquals(Lifted.Tree(tree("a")), row.lifted)
    }

    @Test
    fun aFoldedTreeWithoutItsLastPageShowsTheFirst() {
        val row = paneItems(listOf(alone("a", "a1", "a2", folded = true, rest = "gone")), null, null).single() as PaneItem.Page
        assertEquals("a1", row.row.page.name)
    }

    @Test
    fun aSessionEndsWithItsNewBranchRow() {
        val items = paneItems(pane, page("c1"), tree("c"))
        assertEquals(listOf("p:a1", "p:a2", "p:a3", "s:trip", "p:b1", "p:b2", "p:c1", "b:trip", "e:trip", "p:d1"), keys(items))
        // The branch grows in the tree being read, or in the session's first.
        assertEquals(tree("c"), items.filterIsInstance<PaneItem.Branch>().single().tree.id)
        assertEquals(tree("b"), paneItems(pane, page("d1"), tree("d")).filterIsInstance<PaneItem.Branch>().single().tree.id)
    }

    @Test
    fun aFoldedSessionIsOneRowThatKnowsWhetherItHoldsThePageBeingRead() {
        val entries = listOf(session("trip", group("b", "b1", "b2"), group("c", "c1"), folded = true))
        assertEquals(listOf("s:trip", "e:trip"), keys(paneItems(entries, page("c1"), tree("c"))))
        assertTrue((paneItems(entries, page("c1"), tree("c")).first() as PaneItem.Folder).here)
        assertFalse((paneItems(entries, page("x"), tree("x")).first() as PaneItem.Folder).here)
    }

    @Test
    fun findingShowsWhatFoldsHide() {
        val entries = listOf(
            alone("a", "a1", "a2", folded = true),
            session("trip", group("b", "b1", "b2", folded = true), group("c", "c1"), folded = true),
        )
        assertEquals(
            listOf("p:a1", "p:a2", "s:trip", "p:b1", "p:b2", "p:c1", "e:trip"),
            keys(paneItems(entries, null, null, finding = true, draft = StartRequest(StartMode.Tree))),
        )
    }

    @Test
    fun aPageAboutToBeMadeShowsWhereItWillGo() {
        fun at(request: StartRequest) = keys(paneItems(pane, page("a1"), tree("a"), draft = request))
        val alone = at(StartRequest(StartMode.Tree))
        assertEquals("draft", alone.last())
        val joining = at(StartRequest(StartMode.Tree, session = SessionName("trip", "Trip")))
        assertEquals(listOf("p:c1", "draft", "b:trip", "e:trip"), joining.subList(6, 10))
        val branch = at(StartRequest(StartMode.Branch, TreeBadge(tree("a"), "Tree a", "", TabKind.WEB)))
        assertEquals(listOf("p:a3", "draft", "s:trip"), branch.subList(2, 5))
        val session = paneItems(pane, null, null, draft = StartRequest(StartMode.Session, title = " "))
        assertEquals(listOf("s:new", "draft"), keys(session).takeLast(2))
        assertEquals("New session", (session[session.size - 2] as PaneItem.DraftFolder).title)
        assertFalse("draft" in at(StartRequest(StartMode.Edit)))
    }

    @Test
    fun aPageForAFoldedSessionStillShows() {
        val entries = listOf(session("trip", group("b", "b1"), folded = true))
        val items = paneItems(entries, null, null, draft = StartRequest(StartMode.Tree, session = SessionName("trip", "Trip")))
        assertEquals(1, items.count { it is PaneItem.Draft })
    }

    // Where things are when all of [pane] shows: 2 above, 48 a row, 4 before a session's head and
    // after its last row.
    private val layout = PaneLayout(paneItems(pane, page("a1"), tree("a")))
    private val head = 2f + 3 * 48 + 4
    private val b = head + 48
    private val c = b + 2 * 48
    private val branch = c + 48
    private val d = branch + 48 + 4 + 4

    @Test
    fun rowsAreWhereTheListDrawsThem() {
        assertEquals(2f, layout.top(0))
        assertEquals(head - 4, layout.top(3))
        assertEquals(b, layout.top(4))
        assertEquals(d, layout.top(9))
        assertEquals(d + 48, layout.top(99))
    }

    private fun aim(lifted: Lifted, y: Float) = layout.aim(lifted, y)

    @Test
    fun aTreeDroppedOnATreeMakesASessionOfBoth() {
        val drop = aim(Lifted.Tree(tree("d")), 2f + 72)
        assertEquals(PaneAction.NewSession(tree("d"), tree("a")), drop?.action)
        assertEquals("New session", drop?.label)
        assertEquals(2f, drop?.top)
        assertEquals(2f + 3 * 48, drop?.bottom)
        assertNull(aim(Lifted.Tree(tree("a")), 2f + 72))
    }

    @Test
    fun aTreeAtTheEdgeOfAnotherGoesBesideIt() {
        val before = aim(Lifted.Tree(tree("d")), 4f)
        assertEquals(PaneAction.PlaceTree(tree("d"), PaneGap(PaneAnchor.Tree(tree("a")), false)), before?.action)
        assertNull(before?.bottom)
        val after = aim(Lifted.Tree(tree("d")), 2f + 3 * 48 - 4)
        assertEquals(PaneAction.PlaceTree(tree("d"), PaneGap(PaneAnchor.Tree(tree("a")), true)), after?.action)
        // Its own edge is where it already is.
        assertNull(aim(Lifted.Tree(tree("a")), 4f))
    }

    @Test
    fun aTreeDroppedOnASessionsNameJoinsIt() {
        val drop = aim(Lifted.Tree(tree("a")), head + 24)
        assertEquals(PaneAction.PlaceTree(tree("a"), PaneGap(PaneAnchor.Tree(tree("b")), false)), drop?.action)
        assertEquals("Move here", drop?.label)
        assertEquals(head to head + 48, drop?.top to drop?.bottom)
    }

    @Test
    fun aTreeInsideASessionGoesBetweenItsTrees() {
        val moved = Lifted.Tree(tree("a"))
        assertEquals(PaneAction.PlaceTree(tree("a"), PaneGap(PaneAnchor.Tree(tree("b")), false)), aim(moved, b + 10)?.action)
        assertEquals(PaneAction.PlaceTree(tree("a"), PaneGap(PaneAnchor.Tree(tree("b")), true)), aim(moved, b + 90)?.action)
        assertEquals(PaneAction.PlaceTree(tree("a"), PaneGap(PaneAnchor.Tree(tree("c")), true)), aim(moved, branch + 20)?.action)
    }

    @Test
    fun aTreeLeavesItsSessionAtTheSessionsEdges() {
        val above = aim(Lifted.Tree(tree("b")), head + 4)
        assertEquals(PaneAction.PlaceTree(tree("b"), PaneGap(PaneAnchor.Session(tree("c")), false)), above?.action)
        val below = aim(Lifted.Tree(tree("b")), branch + 48)
        assertEquals(PaneAction.PlaceTree(tree("b"), PaneGap(PaneAnchor.Session(tree("c")), true)), below?.action)
    }

    @Test
    fun theOnlyTreeOfASessionCanLeaveIt() {
        val layout = PaneLayout(paneItems(listOf(session("trip", group("b", "b1")), alone("d", "d1")), null, null))
        assertEquals(PaneAction.MoveTree(tree("b"), null), layout.aim(Lifted.Tree(tree("b")), 6f + 4)?.action)
    }

    @Test
    fun aSessionMovesPastWhatIsBesideItAndNeverIntoIt() {
        val lifted = Lifted.Session("trip")
        assertEquals(PaneAction.PlaceSession("trip", PaneGap(PaneAnchor.Tree(tree("a")), false)), aim(lifted, 30f)?.action)
        assertEquals(PaneAction.PlaceSession("trip", PaneGap(PaneAnchor.Tree(tree("a")), true)), aim(lifted, 120f)?.action)
        assertNull(aim(lifted, b + 10))
        assertEquals(PaneAction.PlaceSession("trip", PaneGap(PaneAnchor.Tree(tree("d")), true)), aim(lifted, d + 300)?.action)
    }

    @Test
    fun aLinkedTabReordersInItsTreeBelowTheFirstPage() {
        val lifted = Lifted.Tab(page("a2"), tree("a"))
        assertEquals(PaneAction.PlaceTab(page("a2"), page("a3"), true), aim(lifted, 2f + 125)?.action)
        // Next to itself, or above the tree's first page, there is nothing to do.
        assertNull(aim(lifted, 2f + 60))
        assertNull(aim(lifted, 2f + 20))
        assertEquals(PaneAction.PlaceTab(page("a3"), page("a1"), true), aim(Lifted.Tab(page("a3"), tree("a")), 2f + 20)?.action)
    }

    @Test
    fun aLinkedTabJoinsAnotherTreeOrBecomesOne() {
        val lifted = Lifted.Tab(page("a2"), tree("a"))
        val join = aim(lifted, b + 40)
        assertEquals(PaneAction.MoveTab(page("a2"), tree("b")), join?.action)
        assertEquals("Join this tree", join?.label)
        assertEquals(PaneAction.DetachTab(page("a2"), PaneGap(PaneAnchor.Tree(tree("d")), true)), aim(lifted, d + 300)?.action)
        assertEquals(PaneAction.DetachTab(page("a2"), PaneGap(PaneAnchor.Tree(tree("a")), false)), aim(lifted, 3f)?.action)
    }

    @Test
    fun aHeadThatStaysInViewIsStillWhereToDrop() {
        // The list has scrolled into the session, whose head stays at the top of it.
        val drop = layout.aim(Lifted.Tree(tree("a")), b + 40, viewTop = b)
        assertEquals("Move here", drop?.label)
        assertEquals(b + 4, drop?.top)
    }

    @Test
    fun anEmptyPaneTakesNothing() {
        assertNull(PaneLayout(emptyList()).aim(Lifted.Tree(tree("a")), 10f))
    }
}
