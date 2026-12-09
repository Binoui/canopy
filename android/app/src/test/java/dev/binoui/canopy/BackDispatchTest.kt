package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Test

class BackDispatchTest {
    @Test
    fun backDismissesOpenSheetBeforeAnyNavigation() {
        assertEquals(
            BackAction.DismissSheet,
            decideBack(
                sheetOpen = true,
                moving = false,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
            ),
        )
        assertEquals(
            BackAction.DismissSheet,
            decideBack(
                sheetOpen = true,
                moving = true,
                level = ZoomLevel.Islands,
                forestTab = ForestTab.History,
                hasShowing = false,
                libraryFromStart = true,
            ),
        )
    }

    @Test
    fun backFromLibraryReturnsToStartWhenEnteredFromStartWithoutOpenTrees() {
        assertEquals(
            BackAction.ReturnToStart,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Islands,
                forestTab = ForestTab.History,
                hasShowing = false,
                libraryFromStart = true,
            ),
        )
        assertEquals(
            BackAction.ReturnToStart,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Islands,
                forestTab = ForestTab.Shelf,
                hasShowing = false,
                libraryFromStart = true,
            ),
        )
    }

    @Test
    fun backFromLibraryReturnsToOpenTabWhenOpenTreesExistOrNotFromStart() {
        assertEquals(
            BackAction.ReturnToOpen,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Islands,
                forestTab = ForestTab.History,
                hasShowing = true,
                libraryFromStart = false,
            ),
        )
        assertEquals(
            BackAction.ReturnToOpen,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Islands,
                forestTab = ForestTab.Shelf,
                hasShowing = false,
                libraryFromStart = false,
            ),
        )
    }

    @Test
    fun backFromEmptyOpenIslandsReturnsToStartScreen() {
        assertEquals(
            BackAction.ReturnToStart,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Islands,
                forestTab = ForestTab.Open,
                hasShowing = false,
                libraryFromStart = false,
            ),
        )
        assertEquals(
            BackAction.None,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Islands,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
            ),
        )
    }

    @Test
    fun backExitsFlowToPageAndNavigatesWebViewHistoryOnPage() {
        assertEquals(
            BackAction.ZoomToPage,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Flow,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
            ),
        )
        assertEquals(
            BackAction.PageBack,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
            ),
        )
        assertEquals(
            BackAction.None,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = false,
                libraryFromStart = false,
            ),
        )
    }

    @Test
    fun backIsIgnoredWhileZoomAnimationIsRunning() {
        assertEquals(
            BackAction.None,
            decideBack(
                sheetOpen = false,
                moving = true,
                level = ZoomLevel.Flow,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
            ),
        )
    }

    @Test
    fun backClosesFindAfterSheetAndBeforePageBack() {
        assertEquals(
            BackAction.DismissSheet,
            decideBack(
                sheetOpen = true,
                moving = false,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
                findOpen = true,
            ),
        )
        assertEquals(
            BackAction.CloseFind,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
                findOpen = true,
            ),
        )
        assertEquals(
            BackAction.None,
            decideBack(
                sheetOpen = false,
                moving = true,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
                findOpen = true,
            ),
        )
        assertEquals(
            BackAction.ZoomToPage,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Flow,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
                findOpen = true,
            ),
        )
    }

    @Test
    fun backNavigatesOrClosesPopupAfterSheetAndBeforeFindOrPage() {
        assertEquals(
            BackAction.DismissSheet,
            decideBack(
                sheetOpen = true,
                moving = false,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
                findOpen = true,
                popup = PopupBack.History,
            ),
        )
        assertEquals(
            BackAction.PopupBack,
            decideBack(
                sheetOpen = false,
                moving = true,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
                findOpen = true,
                popup = PopupBack.History,
            ),
        )
        assertEquals(
            BackAction.ClosePopup,
            decideBack(
                sheetOpen = false,
                moving = false,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
                findOpen = true,
                popup = PopupBack.Close,
            ),
        )
    }

    @Test
    fun backDismissesSavedTextSheetBeforePopupFindOrPage() {
        assertEquals(
            BackAction.DismissSheet,
            decideBack(
                sheetOpen = true,
                moving = false,
                level = ZoomLevel.Page,
                forestTab = ForestTab.Open,
                hasShowing = true,
                libraryFromStart = false,
                findOpen = true,
                popup = PopupBack.Close,
            ),
        )
    }
}
