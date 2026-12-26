package dev.binoui.canopy

import androidx.compose.runtime.saveable.SaverScope
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId

class StartRequestTest {
    private val tree = TreeBadge(TreeId("t"), "Trip", "example.org", TabKind.WEB)

    @Test
    fun eachWayToStartHasItsPlace() {
        assertEquals(AddressScope.NewTree, StartRequest(StartMode.Tree).scope)
        assertEquals(AddressScope.InSession("s"), StartRequest(StartMode.Tree, session = SessionName("s", "Trip")).scope)
        assertEquals(AddressScope.Branch(tree.id, null), StartRequest(StartMode.Branch, tree).scope)
        assertEquals(AddressScope.NewSession("Trip"), StartRequest(StartMode.Session, title = " Trip ").scope)
        assertEquals(AddressScope.ThisTree, StartRequest(StartMode.Edit, tree).scope)
    }

    @Test
    fun aBranchWithoutATreeStartsOne() {
        assertEquals(AddressScope.NewTree, StartRequest(StartMode.Branch).scope)
    }

    @Test
    fun aStartSurvivesTheSystemEndingTheApp() {
        val saver = StartRequest.saver
        val scope = SaverScope { true }
        for (request in listOf(
            StartRequest(StartMode.Tree),
            StartRequest(StartMode.Tree, tree, SessionName("s", "Kitchen")),
            StartRequest(StartMode.Branch, tree),
            StartRequest(StartMode.Session, title = "Trip to Porto"),
        )) {
            val saved = checkNotNull(with(saver) { scope.save(request) })
            assertEquals(request, saver.restore(saved))
        }
        assertNull(with(saver) { scope.save(null) })
    }
}
