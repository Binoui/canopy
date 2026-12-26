package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NoteTextTest {
    private val note = "Shopping\n- [ ] Milk\n- [x] Bread\n\nlast"

    @Test
    fun aLineRunsFromOneBreakToTheNext() {
        val milk = note.indexOf("- [ ]")
        assertEquals(0, note.lineStart(0))
        assertEquals(0, note.lineStart(8))
        assertEquals(8, note.lineEnd(0))
        assertEquals(milk, note.lineStart(milk))
        assertEquals(milk, note.lineStart(note.indexOf("Milk")))
        assertEquals(note.indexOf("\n- [x]"), note.lineEnd(milk))
        val empty = note.indexOf("\n\n") + 1
        assertEquals(empty, note.lineStart(empty))
        assertEquals(empty, note.lineEnd(empty))
        assertEquals(note.length, note.lineEnd(note.length))
        assertEquals(0, "".lineStart(0))
        assertEquals(0, "".lineEnd(0))
    }

    @Test
    fun onlyAWholeBoxMakesATask() {
        assertFalse(checkNotNull(note.task(note.indexOf("- [ ]"))))
        assertTrue(checkNotNull(note.task(note.indexOf("- [x]"))))
        assertTrue(checkNotNull("- [X] Done".task(0)))
        for (text in listOf("", "- ", "- [", "- [ ]", "- [ ]Milk", "- [y] Milk", "-[ ] Milk", " - [ ] Milk")) assertNull(text, text.task(0))
        assertFalse(checkNotNull("- [ ] ".task(0)))
    }

    @Test
    fun aNewTaskLeavesWrittenLinesAlone() {
        fun added(text: String, at: Int): String {
            val (where, task) = text.newTask(at)
            return text.replaceRange(where, where, task)
        }
        assertEquals("\n- [ ] ", added("", 0))
        assertEquals("Shopping\n- [ ] ", added("Shopping", 3))
        assertEquals("Shopping\n- [ ] ", added("Shopping\n", 9))
        assertEquals("Shopping\n- [ ] \nlast", added("Shopping\n\nlast", 9))
        assertEquals("Shopping\nFor Sunday\n- [ ] \nlast", added("Shopping\nFor Sunday\nlast", 19))
        assertEquals("Shopping\n- [ ] Milk\n- [ ] ", added("Shopping\n- [ ] Milk", 19))
    }
}
