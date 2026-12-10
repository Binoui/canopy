package dev.binoui.canopy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PullToRefreshTest {
    @Test
    fun downwardDragWithoutTopOverscrollNeverInterceptsOrRefreshes() {
        val gesture = PullToRefreshGesture(touchSlop = 16f, triggerDistance = 100f)

        gesture.onDown(100f, 100f, canPull = true)
        assertFalse(gesture.onMove(100f, 140f, pointerCount = 1, stillAtTop = true).intercepted)
        assertFalse(gesture.onMove(100f, 360f, pointerCount = 1, stillAtTop = true).intercepted)
        assertFalse(gesture.isPulling)
        assertFalse(gesture.onUp())
    }

    @Test
    fun triggersOnlyAfterWebViewReportsUnconsumedTopOverscrollPastThreshold() {
        val gesture = PullToRefreshGesture(touchSlop = 16f, triggerDistance = 100f)

        gesture.onDown(100f, 100f, canPull = true)
        assertFalse(gesture.onMove(100f, 120f, pointerCount = 1, stillAtTop = true).intercepted)

        val initialProgress = gesture.onTopOverscroll(
            deltaX = 0,
            deltaY = -20,
            scrollY = 0,
            canPull = true,
        )
        assertTrue(initialProgress != null && initialProgress > 0f)
        assertTrue(gesture.isPulling)

        val pulled = gesture.onMove(100f, 340f, pointerCount = 1, stillAtTop = true)
        assertTrue(pulled.intercepted)
        assertTrue(pulled.progress >= 1f)
        assertTrue(gesture.onUp())
        assertFalse(gesture.isPulling)
    }

    @Test
    fun ignoresIdleFlingNonTopHorizontalAndMultiTouchOverscroll() {
        val gesture = PullToRefreshGesture(touchSlop = 16f, triggerDistance = 100f)

        assertNull(gesture.onTopOverscroll(0, -40, scrollY = 0, canPull = true))

        gesture.onDown(100f, 100f, canPull = false)
        assertNull(gesture.onTopOverscroll(0, -40, scrollY = 0, canPull = true))
        assertFalse(gesture.onUp())

        gesture.onDown(100f, 100f, canPull = true)
        assertNull(gesture.onTopOverscroll(0, -40, scrollY = 12, canPull = true))
        assertNull(gesture.onTopOverscroll(0, 20, scrollY = 0, canPull = true))
        assertNull(gesture.onTopOverscroll(50, -20, scrollY = 0, canPull = true))
        assertFalse(gesture.isPulling)

        gesture.onDown(100f, 300f, canPull = true)
        assertFalse(gesture.onMove(100f, 200f, pointerCount = 1, stillAtTop = true).intercepted)
        assertNull(gesture.onTopOverscroll(0, -40, scrollY = 0, canPull = true))

        gesture.onDown(100f, 100f, canPull = true)
        assertFalse(gesture.onMove(200f, 120f, pointerCount = 1, stillAtTop = true).intercepted)
        assertNull(gesture.onTopOverscroll(0, -40, scrollY = 0, canPull = true))

        gesture.onDown(100f, 100f, canPull = true)
        assertTrue(gesture.onTopOverscroll(0, -30, scrollY = 0, canPull = true) != null)
        assertFalse(gesture.onMove(100f, 350f, pointerCount = 2, stillAtTop = true).intercepted)
        assertFalse(gesture.onUp())
    }

    @Test
    fun shortPullOrRetractedPullOrCancelDoesNotRefresh() {
        val gesture = PullToRefreshGesture(touchSlop = 16f, triggerDistance = 100f)

        gesture.onDown(100f, 100f, canPull = true)
        assertTrue(gesture.onTopOverscroll(0, -20, scrollY = 0, canPull = true) != null)
        val shortPull = gesture.onMove(100f, 180f, pointerCount = 1, stillAtTop = true)
        assertTrue(shortPull.intercepted)
        assertTrue(shortPull.progress < 1f)
        assertFalse(gesture.onUp())

        gesture.onDown(100f, 100f, canPull = true)
        assertTrue(gesture.onTopOverscroll(0, -40, scrollY = 0, canPull = true) != null)
        assertTrue(gesture.onMove(100f, 360f, pointerCount = 1, stillAtTop = true).progress >= 1f)
        val retracted = gesture.onMove(100f, 50f, pointerCount = 1, stillAtTop = true)
        assertTrue(retracted.intercepted)
        assertEquals(0f, retracted.progress, 0.001f)
        assertFalse(gesture.onUp())

        gesture.onDown(100f, 100f, canPull = true)
        assertTrue(gesture.onTopOverscroll(0, -240, scrollY = 0, canPull = true) != null)
        gesture.onCancel()
        assertFalse(gesture.isPulling)
        assertFalse(gesture.onUp())
    }
}
