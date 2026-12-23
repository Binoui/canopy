package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.OutlinePage
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TreeId

class TreeNavigatorTest {
    private fun page(id: String, parent: String?, trail: Boolean = false) = OutlinePage(
        TreeId("a"), PageBadge(TabKind.WEB, PageId(id), id, "https://example.org/$id", "example.org"),
        parent?.let(::PageId), pinned = false, waiting = false, trail = trail,
    )

    @Test
    fun onlyLinearTrailsFoldAndIndependentBranchesStayAtTheTopLevel() {
        val pages = listOf(
            page("a", null), page("b", "a", true), page("c", "b", true),
            page("d", "c"), page("e", "a"), page("f", null),
        )
        val rows = outlineRows(pages, PageId("d"), expanded = false)
        assertEquals(listOf(0, 1, 1, 1, 0), rows.map { it.depth })
        assertEquals(2, rows[1].folded)
        assertEquals("d", rows[2].node.page.id.ulid)
        assertEquals(pages, outlineRows(pages, PageId("d"), expanded = true).map { it.node })
        assertTrue(outlineRows(pages, PageId("c"), false).none { it.folded > 0 })
        assertTrue(outlineRows(pages + page("g", "c"), null, false).none { it.folded > 0 })
    }

    @Test
    fun veryDeepTreesRemainReadableAndAllPagesCanBeRevealed() {
        val pages = List(1000) { i -> page(i.toString(), if (i > 0) (i - 1).toString() else null, true) }
        val folded = outlineRows(pages, PageId("999"), expanded = false)
        assertEquals(998, folded[1].folded)
        val expanded = outlineRows(pages, PageId("999"), expanded = true)
        assertEquals(1000, expanded.size)
        assertEquals(3, expanded.maxOf { it.depth })
    }

    @Test
    fun backClosesNavigatorThenStartBeforeTouchingWebHistory() {
        fun action(sheet: Boolean, start: Boolean) = decideBack(
            sheetOpen = sheet, moving = false, level = ZoomLevel.Page, forestTab = ForestTab.Open,
            hasShowing = true, libraryFromStart = false, startOpen = start,
        )
        assertEquals(BackAction.DismissSheet, action(true, true))
        assertEquals(BackAction.CancelStart, action(false, true))
        assertEquals(BackAction.PageBack, action(false, false))
    }
}
