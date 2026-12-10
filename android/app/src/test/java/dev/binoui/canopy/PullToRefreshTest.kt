package dev.binoui.canopy

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PullToRefreshTest {
    @Test
    fun triggersOnlyWhenPulledDownPastThresholdFromTop() {
        val gesture = PullToRefreshGesture(touchSlop = 16f, triggerDistance = 100f)

        gesture.onDown(100f, 100f, canPull = true)
        assertFalse(gesture.onMove(100f, 110f, pointerCount = 1, stillAtTop = true).intercepted)

        val started = gesture.onMove(100f, 130f, pointerCount = 1, stillAtTop = true)
        assertTrue(started.intercepted)

        val pulled = gesture.onMove(100f, 350f, pointerCount = 1, stillAtTop = true)
        assertTrue(pulled.intercepted)
        assertTrue(pulled.progress >= 1f)
        assertTrue(gesture.onUp())
    }

    @Test
    fun ignoresScrollWhenNotAtTopOrScrollingUpOrHorizontalOrMultiTouch() {
        val gesture = PullToRefreshGesture(touchSlop = 16f, triggerDistance = 100f)

        gesture.onDown(100f, 100f, canPull = false)
        assertFalse(gesture.onMove(100f, 300f, pointerCount = 1, stillAtTop = true).intercepted)
        assertFalse(gesture.onUp())

        gesture.onDown(100f, 300f, canPull = true)
        assertFalse(gesture.onMove(100f, 200f, pointerCount = 1, stillAtTop = true).intercepted)
        assertFalse(gesture.onUp())

        gesture.onDown(100f, 100f, canPull = true)
        assertFalse(gesture.onMove(200f, 130f, pointerCount = 1, stillAtTop = true).intercepted)
        assertFalse(gesture.onUp())

        gesture.onDown(100f, 100f, canPull = true)
        assertTrue(gesture.onMove(100f, 130f, pointerCount = 1, stillAtTop = true).intercepted)
        assertFalse(gesture.onMove(100f, 350f, pointerCount = 2, stillAtTop = true).intercepted)
        assertFalse(gesture.onUp())
    }

    @Test
    fun shortPullBelowThresholdDoesNotRefresh() {
        val gesture = PullToRefreshGesture(touchSlop = 16f, triggerDistance = 100f)
        gesture.onDown(100f, 100f, canPull = true)
        assertTrue(gesture.onMove(100f, 130f, pointerCount = 1, stillAtTop = true).intercepted)
        val shortPull = gesture.onMove(100f, 210f, pointerCount = 1, stillAtTop = true)
        assertTrue(shortPull.intercepted)
        assertTrue(shortPull.progress < 1f)
        assertFalse(gesture.onUp())
    }
}
