package dev.binoui.canopy

import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LocalZoneTest {
    @Test
    fun parisZoneIncludesSpring2026TransitionInStrictlyIncreasingOrder() {
        val now = Instant.parse("2026-04-01T12:00:00Z")
        val zone = localZone(ZoneId.of("Europe/Paris"), now)

        assertTrue("expected historical and upcoming transitions", zone.changes.isNotEmpty())
        for (i in 1 until zone.changes.size) {
            assertTrue(
                "transition timestamps must strictly increase",
                zone.changes[i].atMs > zone.changes[i - 1].atMs,
            )
        }
        assertTrue(zone.beforeSeconds in -64_800..64_800)
        zone.changes.forEach { change ->
            assertTrue(change.offsetSeconds in -64_800..64_800)
        }

        val spring2026Ms = Instant.parse("2026-03-29T01:00:00Z").toEpochMilli()
        val index = zone.changes.indexOfFirst { it.atMs == spring2026Ms }
        assertTrue("expected 2026-03-29T01:00Z DST transition", index >= 0)
        val previousOffset = if (index == 0) zone.beforeSeconds else zone.changes[index - 1].offsetSeconds
        assertEquals(3_600, previousOffset)
        assertEquals(7_200, zone.changes[index].offsetSeconds)
    }

    @Test
    fun kolkataFixedOffsetHasZeroChanges() {
        val now = Instant.parse("2026-04-01T12:00:00Z")
        val zone = localZone(ZoneId.of("Asia/Kolkata"), now)

        assertEquals(19_800, zone.beforeSeconds)
        assertTrue(zone.changes.isEmpty())
    }

    @Test
    fun exactTransitionInstantIsNotDroppedOrDuplicated() {
        val exact = Instant.parse("2026-03-29T01:00:00Z")
        val zone = localZone(ZoneId.of("Europe/Paris"), exact)
        val matches = zone.changes.filter { it.atMs == exact.toEpochMilli() }

        assertEquals(1, matches.size)
        assertNotNull(matches.singleOrNull())
        assertEquals(7_200, matches.single().offsetSeconds)
        for (i in 1 until zone.changes.size) {
            assertTrue(zone.changes[i].atMs > zone.changes[i - 1].atMs)
        }
    }
}
