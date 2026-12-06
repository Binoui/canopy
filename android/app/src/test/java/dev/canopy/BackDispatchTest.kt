package dev.canopy

import org.junit.Assert.assertEquals
import org.junit.Test

class BackDispatchTest {
    @Test
    fun backClosesTheSheetBeforeSendingBackToTheDriver() {
        val actions = mutableListOf<String>()
        var sheetOpen = true
        val dismiss = {
            actions.add("dismiss sheet")
            sheetOpen = false
        }
        val back: () -> Unit = { actions.add("send Back") }

        dispatchBack(sheetOpen, dismiss, back)
        assertEquals(listOf("dismiss sheet"), actions)
        dispatchBack(sheetOpen, dismiss, back)
        assertEquals(listOf("dismiss sheet", "send Back"), actions)
    }
}
