package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.NamedSession
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TabGroup
import uniffi.canopy_android.TabRow
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId

class OpenTabsTest {
    private fun group(name: String, vararg ids: String) = TabGroup(
        TreeBadge(TreeId(name), name, "example.org"),
        ids.map { id ->
            TabRow(PageBadge(TabKind.WEB, PageId(id), id, "https://example.org/$id", "example.org"), pinned = false, waiting = false)
        },
    )

    private val valley = group("Kiso Valley", "guide", "bus", "inn")
    private val studio = group("Studio", "lamp", "desk")
    private val all = listOf(valley, studio)

    @Test
    fun namedSessionsKeepTreeFoldsAndRemoteOnlyMembersSeparate() {
        val away = TreeId("elsewhere")
        val other = group("Other", "separate")
        val trip = NamedSession("1", "Trip", listOf(studio.tree.id, away, valley.tree.id), false)
        val sections = tabSections(
            listOf(valley, other, studio), setOf(valley.tree.id), searching = false, sessions = listOf(trip),
        )
        assertEquals(listOf(valley, studio, other), sections.map { it.group })
        assertEquals(listOf("Trip", null, "Other trees"), sections.map { it.heading })
        assertEquals(3, sections.activeTabIndex(PageId("desk")))
        assertNull(sections.activeTabIndex(PageId("bus")))
        val remote = sessionSections(listOf(away), listOf(trip)) { it }.single()
        assertEquals(trip, remote.session)
        assertEquals(listOf(away), remote.trees)
    }

    @Test
    fun distinctSessionsWithTheSameTitleNeverCombineTheirTrees() {
        val groups = listOf(
            NamedSession("1", "Work", listOf(valley.tree.id), false),
            NamedSession("2", "Work", listOf(studio.tree.id), false),
        )
        val sections = sessionSections(all, groups) { it.tree.id }
        assertEquals(listOf("1", "2"), sections.map { it.session?.id })
        assertEquals(listOf(listOf(valley), listOf(studio)), sections.map { it.trees })
    }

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
