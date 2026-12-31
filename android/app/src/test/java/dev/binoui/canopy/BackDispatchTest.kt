package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Test

class BackDispatchTest {
    @Test
    fun aSheetGoesBeforeAnythingUnderIt() {
        for (place in Place.entries) {
            assertEquals(
                BackAction.DismissSheet,
                decideBack(
                    place, sheetOpen = true, popup = PopupBack.History, moving = true, paneTyping = true, paneOpen = true,
                    starting = true, findOpen = true,
                ),
            )
        }
    }

    @Test
    fun aPopupTakesBackBeforeThePageThatOpenedIt() {
        assertEquals(BackAction.PopupBack, decideBack(Place.Page, popup = PopupBack.History, findOpen = true))
        assertEquals(BackAction.ClosePopup, decideBack(Place.Page, popup = PopupBack.Close, findOpen = true))
        assertEquals(BackAction.ClosePopup, decideBack(Place.Page, popup = PopupBack.Close, paneOpen = true))
    }

    @Test
    fun backWaitsWhileThePageTurnsIntoTheMap() {
        assertEquals(BackAction.Wait, decideBack(Place.Page, moving = true, findOpen = true))
        assertEquals(BackAction.Wait, decideBack(Place.Map, moving = true))
    }

    @Test
    fun thePaneFirstStopsFindingThenCloses() {
        for (place in Place.entries) {
            assertEquals(BackAction.StopTyping, decideBack(place, paneTyping = true, paneOpen = true))
            assertEquals(BackAction.ClosePane, decideBack(place, paneOpen = true, starting = true, findOpen = true))
        }
        // Docked, it has no way to be open, and typing in it still ends first.
        assertEquals(BackAction.StopTyping, decideBack(Place.Page, paneTyping = true))
    }

    @Test
    fun aPaneThatOpenedAtATreesStartLeavesTheApp() {
        assertEquals(BackAction.Leave, decideBack(Place.Page, paneOpen = true, paneLeaves = true))
        assertEquals(BackAction.StopTyping, decideBack(Place.Page, paneTyping = true, paneOpen = true, paneLeaves = true))
        assertEquals(BackAction.PageBack, decideBack(Place.Page, paneLeaves = true))
    }

    @Test
    fun everyPlaceGoesBackToThePage() {
        assertEquals(BackAction.CancelStart, decideBack(Place.NewPage, starting = true))
        assertEquals(BackAction.CloseHistory, decideBack(Place.History))
        assertEquals(BackAction.ZoomToPage, decideBack(Place.Map, findOpen = true))
        assertEquals(BackAction.CloseFind, decideBack(Place.Page, findOpen = true))
        assertEquals(BackAction.PageBack, decideBack(Place.Page))
    }

    @Test
    fun backClosesTheSplitAfterOverlaysButBeforeLeavingThePage() {
        assertEquals(BackAction.CloseSplit, decideBack(Place.Page, split = true))
        assertEquals(BackAction.CloseFind, decideBack(Place.Page, findOpen = true, split = true))
        assertEquals(BackAction.ZoomToPage, decideBack(Place.Map, split = true))
        assertEquals(BackAction.ClosePopup, decideBack(Place.Page, popup = PopupBack.Close, split = true))
        assertEquals(BackAction.DismissSheet, decideBack(Place.Page, sheetOpen = true, split = true))
    }

    @Test
    fun withNothingOpenBackLeavesTheApp() {
        assertEquals(BackAction.Leave, decideBack(Place.NewPage))
    }
}
