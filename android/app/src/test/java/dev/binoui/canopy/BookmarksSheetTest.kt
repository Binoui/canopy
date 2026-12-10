package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.canopy_android.BookmarkAction
import uniffi.canopy_android.BookmarkDraft
import uniffi.canopy_android.BookmarkFolder
import uniffi.canopy_android.BookmarkId
import uniffi.canopy_android.BookmarkRow
import uniffi.canopy_android.BookmarkSection
import uniffi.canopy_android.BookmarkSelection
import uniffi.canopy_android.BookmarkSlot
import uniffi.canopy_android.BookmarkSnapshot
import uniffi.canopy_android.BookmarksList
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.Undo
import uniffi.canopy_android.UndoToken

class BookmarksSheetTest {
    private fun sampleRow(
        id: Long,
        title: String,
        url: String,
        folder: String? = null,
    ): BookmarkRow {
        val bookmarkId = BookmarkId(id)
        return BookmarkRow(
            id = bookmarkId,
            title = title,
            label = title.ifBlank { url },
            url = url,
            site = url.removePrefix("https://").substringBefore("/"),
            folder = folder,
            open = OmniboxPick.Bookmark(bookmarkId),
        )
    }

    @Test
    fun addAndUpdateActionsNormalizeFolderAndPreserveExpectedSnapshot() {
        val added = buildAddBookmarkAction(
            url = "https://alpha.example/",
            title = "Alpha",
            folder = "  Work  ",
        )
        assertEquals(
            BookmarkAction.Add(
                draft = BookmarkDraft(
                    url = "https://alpha.example/",
                    title = "Alpha",
                    folder = BookmarkFolder.Named("Work"),
                ),
            ),
            added,
        )

        val unfiledAdd = buildAddBookmarkAction(
            url = "https://beta.example/",
            title = "Beta",
            folder = "   ",
        )
        assertEquals(
            BookmarkAction.Add(
                draft = BookmarkDraft(
                    url = "https://beta.example/",
                    title = "Beta",
                    folder = null,
                ),
            ),
            unfiledAdd,
        )

        val row = sampleRow(7L, "", "https://alpha.example/", "Work")
        val updated = buildUpdateBookmarkAction(
            row = row,
            url = "https://alpha.example/docs",
            title = "Alpha Docs",
            folder = "Projects",
        )
        assertEquals(
            BookmarkAction.Update(
                id = BookmarkId(7L),
                expected = BookmarkSnapshot(
                    id = BookmarkId(7L),
                    url = "https://alpha.example/",
                    title = "",
                    folder = "Work",
                ),
                draft = BookmarkDraft(
                    url = "https://alpha.example/docs",
                    title = "Alpha Docs",
                    folder = BookmarkFolder.Named("Projects"),
                ),
            ),
            updated,
        )
    }

    @Test
    fun paddedExistingFolderPreservedOnTitleEditAndMove() {
        val existingFolders = listOf(" Work ", "Reading")
        val paddedRow = sampleRow(10L, "Alpha", "https://alpha.example/", " Work ")

        val titleOnlyEdit = buildUpdateBookmarkAction(
            row = paddedRow,
            url = paddedRow.url,
            title = "Alpha Renamed",
            folder = " Work ",
            existingFolders = existingFolders,
        )
        assertEquals(
            BookmarkAction.Update(
                id = BookmarkId(10L),
                expected = BookmarkSnapshot(
                    id = BookmarkId(10L),
                    url = "https://alpha.example/",
                    title = "Alpha",
                    folder = " Work ",
                ),
                draft = BookmarkDraft(
                    url = "https://alpha.example/",
                    title = "Alpha Renamed",
                    folder = BookmarkFolder.Existing(" Work "),
                ),
            ),
            titleOnlyEdit,
        )

        val unfiledRow = sampleRow(11L, "Beta", "https://beta.example/", null)
        val moveToPaddedExisting = buildMoveBookmarkAction(
            row = unfiledRow,
            targetFolder = " Work ",
            existingFolders = existingFolders,
        )
        assertEquals(
            BookmarkAction.Place(
                what = BookmarkSelection.One(BookmarkId(11L)),
                to = BookmarkSlot.End(BookmarkFolder.Existing(" Work ")),
            ),
            moveToPaddedExisting,
        )

        val addToPaddedExisting = buildAddBookmarkAction(
            url = "https://gamma.example/",
            title = "Gamma",
            folder = " Work ",
            existingFolders = existingFolders,
        )
        assertEquals(
            BookmarkAction.Add(
                draft = BookmarkDraft(
                    url = "https://gamma.example/",
                    title = "Gamma",
                    folder = BookmarkFolder.Existing(" Work "),
                ),
            ),
            addToPaddedExisting,
        )
    }

    @Test
    fun reorderMoveAndFolderActionsMapToPlaceAndRemove() {
        val rows = listOf(
            sampleRow(1L, "First", "https://first.example/", "Work"),
            sampleRow(2L, "Second", "https://second.example/", "Work"),
            sampleRow(3L, "Third", "https://third.example/", "Work"),
        )

        assertNull(buildReorderBookmarkAction(rows, 0, moveUp = true))
        assertNull(buildReorderBookmarkAction(rows, 2, moveUp = false))
        assertEquals(
            BookmarkAction.Place(
                what = BookmarkSelection.One(BookmarkId(2L)),
                to = BookmarkSlot.Before(BookmarkId(1L)),
            ),
            buildReorderBookmarkAction(rows, 1, moveUp = true),
        )
        assertEquals(
            BookmarkAction.Place(
                what = BookmarkSelection.One(BookmarkId(2L)),
                to = BookmarkSlot.After(BookmarkId(3L)),
            ),
            buildReorderBookmarkAction(rows, 1, moveUp = false),
        )

        assertEquals(
            BookmarkAction.Place(
                what = BookmarkSelection.One(BookmarkId(1L)),
                to = BookmarkSlot.End(BookmarkFolder.Named("Reading")),
            ),
            buildMoveBookmarkAction(rows[0], " Reading "),
        )
        assertEquals(
            BookmarkAction.Place(
                what = BookmarkSelection.One(BookmarkId(1L)),
                to = BookmarkSlot.End(null),
            ),
            buildMoveBookmarkAction(rows[0], ""),
        )

        assertEquals(
            BookmarkAction.Place(
                what = BookmarkSelection.Folder("Work"),
                to = BookmarkSlot.End(BookmarkFolder.Named("Projects")),
            ),
            buildRenameFolderAction("Work", " Projects "),
        )
        assertEquals(
            BookmarkAction.Place(
                what = BookmarkSelection.Folder("Work"),
                to = BookmarkSlot.End(null),
            ),
            buildRenameFolderAction("Work", "   "),
        )

        assertEquals(
            BookmarkAction.Remove(BookmarkSelection.One(BookmarkId(1L))),
            buildDeleteBookmarkAction(BookmarkId(1L)),
        )
        assertEquals(
            BookmarkAction.Remove(BookmarkSelection.Folder("Work")),
            buildDeleteFolderAction("Work"),
        )
    }

    @Test
    fun confirmingCurrentFolderEmitsNoMoveAction() {
        val workRow = sampleRow(1L, "First", "https://first.example/", "Work")
        assertNull(buildMoveBookmarkAction(workRow, "Work", listOf("Work")))
        assertNull(buildMoveBookmarkAction(workRow, " Work ", listOf("Work")))

        val paddedRow = sampleRow(2L, "Padded", "https://padded.example/", " Work ")
        assertNull(buildMoveBookmarkAction(paddedRow, " Work ", listOf(" Work ")))

        val unfiledRow = sampleRow(3L, "Loose", "https://loose.example/", null)
        assertNull(buildMoveBookmarkAction(unfiledRow, "", listOf("Work")))
        assertNull(buildMoveBookmarkAction(unfiledRow, "   ", listOf("Work")))
    }

    @Test
    fun sheetFeedbackPreservesUndoOnRejectedEditAndHandsOffOnOpen() {
        val folderUndo = Undo(token = UndoToken(42u), message = "Deleted folder Work")
        val initial = BookmarksSheetFeedback().withUndoable(folderUndo)

        val afterRejectedEdit = initial.afterMutation(
            prior = initial,
            result = Result.failure(IllegalArgumentException("Enter a valid HTTP or HTTPS address.")),
        )
        assertEquals(folderUndo, afterRejectedEdit.undo)

        val (afterOpen, handedOff) = afterRejectedEdit.takeForClose()
        assertEquals(folderUndo, handedOff)
        assertNull(afterOpen.undo)
        assertNull(afterOpen.notice)

        val replacementUndo = Undo(token = UndoToken(43u), message = "Deleted bookmark Alpha")
        val replacedDuringSend = initial.withUndoable(replacementUndo)
        val afterReplacement = replacedDuringSend.afterMutation(
            prior = initial,
            result = Result.success(Unit),
        )
        assertEquals(replacementUndo, afterReplacement.undo)

        val afterNotice = initial.withNotice("Bookmark updated").afterMutation(
            prior = initial,
            result = Result.success(Unit),
        )
        assertNull(afterNotice.undo)
        assertEquals("Bookmark updated", afterNotice.notice)

        val afterQuietMutationWithNotice = afterNotice.afterMutation(
            prior = afterNotice,
            result = Result.success(Unit),
        )
        assertNull(afterQuietMutationWithNotice.undo)
        assertNull(afterQuietMutationWithNotice.notice)
    }

    @Test
    fun sheetFeedbackPreservesUndoOnUnchangedSaveAndHandsOffOnClose() {
        val folderUndo = Undo(token = UndoToken(42u), message = "Removed ‘Work’")
        val afterFolderDelete = BookmarksSheetFeedback().withUndoable(folderUndo)

        val afterUnchangedSave = afterFolderDelete.afterMutation(
            prior = afterFolderDelete,
            result = Result.success(Unit),
        )
        assertEquals(folderUndo, afterUnchangedSave.undo)
        assertNull(afterUnchangedSave.notice)

        val (afterClose, handedOff) = afterUnchangedSave.takeForClose()
        assertEquals(folderUndo, handedOff)
        assertNull(afterClose.undo)
        assertNull(afterClose.notice)
    }

    @Test
    fun folderFilterFiltersSectionsAndResetsWhenFolderDisappears() {
        val unfiled = BookmarkSection(
            key = "unfiled",
            heading = "Unfiled",
            folder = null,
            rows = listOf(sampleRow(1L, "Loose", "https://loose.example/", null)),
        )
        val work = BookmarkSection(
            key = "folder:Work",
            heading = "Work",
            folder = "Work",
            rows = listOf(sampleRow(2L, "Docs", "https://docs.example/", "Work")),
        )
        val list = BookmarksList(
            sections = listOf(unfiled, work),
            folders = listOf("Work"),
            total = 2u,
            empty = null,
        )

        assertEquals(listOf(unfiled, work), filterBookmarkSections(list.sections, BookmarkFolderFilter.All))
        assertEquals(listOf(unfiled), filterBookmarkSections(list.sections, BookmarkFolderFilter.Unfiled))
        assertEquals(listOf(work), filterBookmarkSections(list.sections, BookmarkFolderFilter.Named("Work")))

        assertEquals(
            BookmarkFolderFilter.Named("Work"),
            resolveFolderFilter(BookmarkFolderFilter.Named("Work"), list),
        )
        assertEquals(
            BookmarkFolderFilter.All,
            resolveFolderFilter(BookmarkFolderFilter.Named("Deleted"), list),
        )

        val zeroMatchSearch = BookmarksList(
            sections = emptyList(),
            folders = listOf("Work"),
            total = 2u,
            empty = "No matching bookmarks.",
        )
        assertEquals(
            BookmarkFolderFilter.Unfiled,
            resolveFolderFilter(BookmarkFolderFilter.Unfiled, zeroMatchSearch, query = "zzzz"),
        )
        assertEquals(
            BookmarkFolderFilter.Unfiled,
            resolveFolderFilter(BookmarkFolderFilter.Unfiled, zeroMatchSearch),
        )

        val onlyWorkList = list.copy(sections = listOf(work), total = 1u)
        assertEquals(
            BookmarkFolderFilter.All,
            resolveFolderFilter(BookmarkFolderFilter.Unfiled, onlyWorkList),
        )
    }
}
