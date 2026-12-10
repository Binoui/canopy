package dev.binoui.canopy

import android.content.Context
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.widget.FrameLayout
import kotlin.math.abs

internal data class PullMoveResult(
    val intercepted: Boolean,
    val progress: Float,
)

internal class PullToRefreshGesture(
    private val touchSlop: Float,
    private val triggerDistance: Float,
    private val maxPullDistance: Float = triggerDistance * 1.6f,
) {
    private enum class Phase {
        IDLE,
        TRACKING,
        PULLING,
    }

    private var phase = Phase.IDLE
    private var intercepted = false
    private var startX = 0f
    private var startY = 0f
    private var lastY = 0f
    private var anchorY = 0f
    private var overscrollOffset = 0f
    private var currentDistance = 0f

    val isPulling: Boolean get() = phase == Phase.PULLING

    fun onDown(x: Float, y: Float, canPull: Boolean) {
        phase = if (canPull) Phase.TRACKING else Phase.IDLE
        intercepted = false
        startX = x
        startY = y
        lastY = y
        anchorY = y
        overscrollOffset = 0f
        currentDistance = 0f
    }

    fun onTopOverscroll(
        deltaX: Int,
        deltaY: Int,
        scrollY: Int,
        canPull: Boolean,
    ): Float? {
        if (!canPull || scrollY != 0 || deltaY >= 0) return null
        if (phase == Phase.IDLE) return null
        if (phase == Phase.TRACKING) {
            if (abs(deltaY) < abs(deltaX)) return null
            phase = Phase.PULLING
            intercepted = false
            anchorY = lastY
            overscrollOffset = (-deltaY).toFloat()
        } else if (!intercepted) {
            overscrollOffset += (-deltaY).toFloat()
        } else {
            return null
        }
        return updateProgress(overscrollOffset)
    }

    fun onMove(x: Float, y: Float, pointerCount: Int, stillAtTop: Boolean): PullMoveResult {
        lastY = y
        if (phase == Phase.IDLE) return PullMoveResult(intercepted = false, progress = 0f)
        if (pointerCount > 1 || !stillAtTop) {
            reset()
            return PullMoveResult(intercepted = false, progress = 0f)
        }
        if (phase == Phase.TRACKING) {
            val dx = x - startX
            val dy = y - startY
            if (dy < -touchSlop) {
                reset()
                return PullMoveResult(intercepted = false, progress = 0f)
            }
            if (abs(dx) > touchSlop && abs(dx) >= dy) {
                reset()
                return PullMoveResult(intercepted = false, progress = 0f)
            }
            return PullMoveResult(intercepted = false, progress = 0f)
        }
        intercepted = true
        val raw = (overscrollOffset + (y - anchorY)).coerceAtLeast(0f)
        val progress = updateProgress(raw)
        return PullMoveResult(intercepted = true, progress = progress)
    }

    fun onUp(): Boolean {
        val triggered = phase == Phase.PULLING && currentDistance >= triggerDistance
        reset()
        return triggered
    }

    fun onCancel() {
        reset()
    }

    private fun updateProgress(rawDistance: Float): Float {
        val damped = (rawDistance * 0.5f).coerceAtMost(maxPullDistance)
        currentDistance = damped
        return (damped / triggerDistance).coerceIn(0f, 1.5f)
    }

    private fun reset() {
        phase = Phase.IDLE
        intercepted = false
        overscrollOffset = 0f
        currentDistance = 0f
    }
}

internal class PullToRefreshFrameLayout(context: Context) : FrameLayout(context) {
    private val density = resources.displayMetrics.density
    private val gesture = PullToRefreshGesture(
        touchSlop = ViewConfiguration.get(context).scaledTouchSlop.toFloat(),
        triggerDistance = 72f * density,
    )

    var pullEnabled: () -> Boolean = { false }
    var canPull: () -> Boolean = { false }
    var onPullProgress: (Float) -> Unit = {}
    var onRefresh: () -> Unit = {}

    fun onWebViewOverscroll(deltaX: Int, deltaY: Int, scrollY: Int) {
        val progress = gesture.onTopOverscroll(deltaX, deltaY, scrollY, canStartPull()) ?: return
        onPullProgress(progress)
    }

    override fun onInterceptTouchEvent(ev: MotionEvent): Boolean {
        when (ev.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                gesture.onDown(ev.x, ev.y, canStartPull())
                return false
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                if (gesture.isPulling) onPullProgress(0f)
                gesture.onCancel()
                return false
            }
            MotionEvent.ACTION_MOVE -> {
                val wasPulling = gesture.isPulling
                val result = gesture.onMove(ev.x, ev.y, ev.pointerCount, canStartPull())
                if (result.intercepted) {
                    onPullProgress(result.progress)
                    return true
                }
                if (wasPulling) onPullProgress(0f)
                return false
            }
            MotionEvent.ACTION_UP -> {
                val wasPulling = gesture.isPulling
                val triggered = gesture.onUp()
                if (wasPulling) onPullProgress(0f)
                if (triggered) onRefresh()
                return false
            }
            MotionEvent.ACTION_CANCEL -> {
                if (gesture.isPulling) onPullProgress(0f)
                gesture.onCancel()
                return false
            }
            else -> return false
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_POINTER_DOWN -> {
                onPullProgress(0f)
                gesture.onCancel()
                return false
            }
            MotionEvent.ACTION_MOVE -> {
                val result = gesture.onMove(event.x, event.y, event.pointerCount, canStartPull())
                onPullProgress(result.progress)
                return result.intercepted
            }
            MotionEvent.ACTION_UP -> {
                val triggered = gesture.onUp()
                onPullProgress(0f)
                if (triggered) onRefresh()
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                gesture.onCancel()
                onPullProgress(0f)
                return true
            }
            else -> return super.onTouchEvent(event)
        }
    }

    private fun canStartPull(): Boolean = pullEnabled() && canPull()
}
