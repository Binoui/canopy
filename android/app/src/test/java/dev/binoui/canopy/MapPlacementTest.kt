package dev.binoui.canopy

import androidx.compose.ui.geometry.Offset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.FlowCard
import uniffi.canopy_android.FlowMap
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TreeId

class MapPlacementTest {
    private fun card(id: String, depth: Int, row: Double, here: Boolean = false) = FlowCard(
        PageId(id), TreeId("t"), true, null, depth.toDouble(), row, id, TabKind.WEB, "example.org", null, null, false, here, here,
    )

    private fun placed(vararg cards: FlowCard, density: Float = 2f) =
        MapPlacement(FlowMap(TreeId("t"), null, cards.toList()), MapRoom(400f * density, 600f * density, density))

    private val small = placed(card("a", 0, 0.0, here = true), card("b", 1, 0.0))
    private val large = placed(*Array(40) { card("p$it", it % 8, it.toDouble(), here = it == 20) })

    private fun near(expected: Offset, actual: Offset) = assertTrue("$expected, but was $actual", (expected - actual).getDistance() < .5f)

    @Test
    fun aMapThatFitsStaysInTheMiddle() {
        assertEquals(1f, small.farthest)
        val moved = small.moved(small.home, Offset(100f, 100f), Offset(500f, -300f), 1f)
        assertEquals(small.whole, moved)
        val middle = Offset(small.plane.width, small.plane.height) / 2f
        near(Offset(400f, 600f), moved.pan + middle * moved.zoom)
    }

    @Test
    fun theMapOpensOnThePageBeingRead() {
        val here = large.map.cards.first { it.here }
        val view = large.home
        assertEquals(1f, view.zoom)
        val card = large.at(here) * view.zoom + view.pan
        assertTrue(card.x >= 0 && card.x + large.card.width <= large.room.width)
        assertTrue(card.y >= 0 && card.y + large.card.height <= large.room.height)
    }

    @Test
    fun allOfItFitsAtItsFarthest() {
        val view = large.whole
        assertTrue(large.plane.width * view.zoom <= large.room.width + .5f)
        assertTrue(large.plane.height * view.zoom <= large.room.height + .5f)
        assertEquals(view.zoom, large.moved(view, Offset.Zero, Offset.Zero, .1f).zoom)
    }

    @Test
    fun whatIsBetweenTheFingersStaysBetweenThem() {
        val view = large.home
        val centre = Offset(300f, 700f)
        val under = (centre - view.pan) / view.zoom
        val closer = large.moved(view, centre, Offset(8f, -5f), 1.4f)
        assertEquals(1.4f, closer.zoom, .001f)
        near(centre + Offset(8f, -5f), under * closer.zoom + closer.pan)
    }

    @Test
    fun theEdgeOfTheMapStopsAtTheEdgeOfTheScreen() {
        val far = large.moved(large.home, Offset.Zero, Offset(1e6f, 1e6f), 1f)
        near(Offset.Zero, far.pan)
        val other = large.moved(large.home, Offset.Zero, Offset(-1e6f, -1e6f), 1f)
        near(Offset(large.room.width - large.plane.width, large.room.height - large.plane.height), other.pan)
    }

    @Test
    fun aNoteShowsAsManyLinesAsItsCardHolds() {
        assertEquals(3, noteLines(1f, closed = false))
        assertEquals(2, noteLines(1f, closed = true))
        assertEquals(2, noteLines(1.5f, closed = false))
        assertEquals(1, noteLines(1.5f, closed = true))
    }

    @Test
    fun aTreePinFitsJustItsOwnCardsWhileTheSessionKeepsTheWholeMap() {
        val other = card("other", 0, 0.0).copy(tree = TreeId("other"))
        val session = FlowMap(TreeId("t"), "Trip", listOf(other, card("root", 0, 8.0), card("here", 1, 9.0, true)))
        val tree = session.scoped(TreeId("t"))
        assertEquals(listOf("root", "here"), tree.cards.map { it.label })
        assertEquals(listOf(0.0, 1.0), tree.cards.map { it.row })
        assertEquals(null, tree.session)
        assertEquals(3, session.scoped(null).cards.size)
        assertEquals("Trip", session.session)
    }
}
