package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TabGroup
import uniffi.canopy_android.TabRow
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId

class OpenTabsTest {
    private fun group(name: String, vararg ids: String) = TabGroup(
        TreeBadge(TreeId(name), name, "example.org"),
        ids.map { id ->
            TabRow(PageBadge(PageId(id), id, "https://example.org/$id", "example.org"), pinned = false, waiting = false)
        },
    )

    private val valley = group("Kiso Valley", "guide", "bus", "inn")
    private val studio = group("Studio", "lamp", "desk")
    private val all = listOf(valley, studio)

    @Test
    fun firstOpenShowsEverySessionAndLocatesActiveTabBelowEarlierHeaders() {
        val sections = tabSections(all, emptySet(), searching = false)
        assertEquals(listOf(true, true), sections.map { it.expanded })
        assertEquals(1, sections.activeTabIndex(PageId("guide")))
        assertEquals(6, sections.activeTabIndex(PageId("desk")))
        assertNull(sections.activeTabIndex(null))
        assertNull(sections.activeTabIndex(PageId("closed")))
    }

    @Test
    fun searchShowsMatchingRowsWithoutChangingTheUsersFolds() {
        val folded = setOf(valley.tree.id)
        val match = valley.copy(rows = valley.rows.filter { it.page.id == PageId("bus") })
        val results = tabSections(listOf(match), folded, searching = true)
        assertEquals(1, results.activeTabIndex(PageId("bus")))
        val restored = tabSections(all, folded, searching = false)
        assertNull(restored.activeTabIndex(PageId("bus")))
        assertEquals(3, restored.activeTabIndex(PageId("desk")))
    }

    @Test
    fun changingScopeKeepsTheChosenSessionForSwitchingBack() {
        val request = StartRequest(StartMode.NewTab, studio.tree, ZoomLevel.Page, returnToTabs = true)
        assertEquals(AddressScope.Branch(studio.tree.id, null), request.addressScope(false, null))
        assertEquals(AddressScope.NewTree, request.addressScope(true, null))
        assertEquals(AddressScope.Branch(studio.tree.id, null), request.addressScope(false, null))
        assertEquals(AddressScope.NewTree, request.copy(target = null).addressScope(false, null))
    }

    @Test
    fun editingAndBranchingRemainDistinctFromCreatingATab() {
        val request = StartRequest(StartMode.Edit, valley.tree, ZoomLevel.Page, returnToTabs = false)
        assertEquals(AddressScope.ThisTree, request.addressScope(false, null))
        val branch = request.copy(mode = StartMode.Branch)
        assertEquals(AddressScope.Branch(valley.tree.id, PageId("guide")), branch.addressScope(false, "guide"))
    }
}
