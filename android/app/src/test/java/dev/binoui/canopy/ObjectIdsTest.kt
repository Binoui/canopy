package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class ObjectIdsTest {
    private class Thing(val name: String) {
        override fun equals(other: Any?) = other is Thing && other.name == name
        override fun hashCode() = name.hashCode()
    }

    @Test
    fun theSameObjectKeepsItsIdAndAnEqualOneGetsAnother() {
        val ids = ObjectIds<Thing>()
        val first = Thing("page")
        val equal = Thing("page")

        assertEquals(ids.of(first), ids.of(first))
        assertNotEquals(ids.of(first), ids.of(equal))
    }

    @Test
    fun aForgottenObjectGetsANewIdThatWasNeverUsed() {
        val ids = ObjectIds<Thing>()
        val navigation = Thing("navigation")
        val before = ids.of(navigation)
        ids.forget(navigation)

        assertNotEquals(before, ids.of(navigation))
    }
}
