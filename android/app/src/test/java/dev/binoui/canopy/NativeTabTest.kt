package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.NoteVersion
import uniffi.canopy_android.PageId
import uniffi.canopy_android.WorkspaceAction

class NativeTabTest {
    @Test
    fun incomingVersionsCannotReplaceUnsavedTextOrAdvanceItsBase() {
        val draft = NoteDraft(PageId("note"))
        val first = NoteVersion("a", "One")
        val remote = NoteVersion("b", "Two")
        draft.refresh(listOf(first))
        draft.text = "My edits\n"
        draft.refresh(listOf(remote))
        assertEquals("My edits\n", draft.text)
        assertEquals(listOf("a"), draft.revisions)
        assertTrue(draft.dirty)
        draft.pending = true
        draft.text = "I kept typing"
        draft.saved(NoteVersion("c", "My edits\n"))
        assertTrue(draft.dirty)
        assertEquals(listOf("c"), draft.revisions)
        assertEquals("I kept typing", draft.text)
    }

    @Test
    fun acceptingTheDisplayedVersionStillMergesOnlyWhatWasReviewed() {
        val draft = NoteDraft(PageId("note"))
        val seen = listOf(NoteVersion("a", "One"), NoteVersion("b", "Two"))
        draft.refresh(seen)
        draft.refresh(seen + NoteVersion("c", "More"))
        draft.resolve(seen, "One")
        assertTrue(draft.dirty)
        assertEquals(listOf("a", "b"), draft.revisions)
        draft.saved(NoteVersion("d", "One"))
        assertFalse(draft.dirty)
        assertEquals(listOf("d"), draft.revisions)
    }

    @Test
    fun linkChoicesExcludeLocalIdentifiersAndKeepTheQueryString() {
        assertEquals(
            listOf("https://example.org/a?x=3&y=4", "http://example.org/"),
            noteLinks("canopy:note/private [test](https://example.org/a?x=3&y=4)\nhttp://example.org/. http://example.org/"),
        )
    }

    @Test
    fun anImageKeepsItsFileNameUnlessThePickerHidIt() {
        for (name in listOf("Oak shelves.jpg", "IMG_2041.HEIC", "20261226_165512.jpg", "scan")) assertEquals(name, imageName(name))
        for (name in listOf(null, "", ".png", "44.jpg", "1000012345.webp", "1000012345")) assertEquals("Image", imageName(name))
    }

    @Test
    fun theDriverDoesNotPrintTheImageOrFilename() {
        val image = WorkspaceAction.CreateImage(AddressScope.NewTree, "private.png", byteArrayOf(91, 87, 30))
        val log = BrowserInput.Workspace(image).replayLine()
        assertFalse(log.contains("private.png"))
        assertFalse(log.contains("91"))
    }
}
