package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.PageAct
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TreeAct
import uniffi.canopy_android.TreeId

class ActionSheetDispatchTest {
    private val treeId = TreeId("01ARZ3NDEKTSV4RRFFQ69G5FAV")
    private val pageId = PageId("01ARZ3NDEKTSV4RRFFQ69G5FAW")

    @Test
    fun renameTreeChoiceRoutesToRenameDialogWithoutSendingAct() {
        val outcome = dispatchTreeAction(treeId, TreeAct.Rename("Weekend reading"))
        assertEquals(TreeActionOutcome.OpenRename(treeId, "Weekend reading"), outcome)
    }

    @Test
    fun noteOpensTheEditorWithoutLoggingItsContents() {
        val act = TreeAct.Note("Check the fares")
        assertEquals(TreeActionOutcome.OpenNote(treeId, "Check the fares"), dispatchTreeAction(treeId, act))
        assertEquals("TreeNote(tree=$treeId)", BrowserInput.TreeAct(treeId, act).replayLine())
    }

    @Test
    fun otherTreeChoicesEmitTreeActInputs() {
        for (act in listOf(TreeAct.ContinueHere, TreeAct.Tidy, TreeAct.Shelve, TreeAct.Settle, TreeAct.Delete)) {
            assertEquals(
                TreeActionOutcome.Send(BrowserInput.TreeAct(treeId, act)),
                dispatchTreeAction(treeId, act),
            )
        }
    }

    @Test
    fun pageChoicesEmitPageActInputs() {
        for (act in PageAct.entries) {
            assertEquals(
                BrowserInput.PageAct(pageId, act),
                dispatchPageAction(pageId, act),
            )
        }
    }
}
