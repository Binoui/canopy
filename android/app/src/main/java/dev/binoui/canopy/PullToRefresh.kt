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
    private var tracking = false
    private var pulling = false
    private var startX = 0f
    private var startY = 0f
    private var currentDistance = 0f

    val isPulling: Boolean get() = pulling

    fun onDown(x: Float, y: Float, canPull: Boolean) {
        tracking = canPull
        pulling = false
        startX = x
        startY = y
        currentDistance = 0f
    }

    fun onMove(x: Float, y: Float, pointerCount: Int, stillAtTop: Boolean): PullMoveResult {
        if (!tracking) return PullMoveResult(intercepted = false, progress = 0f)
        if (pointerCount > 1 || !stillAtTop) {
            reset()
            return PullMoveResult(intercepted = false, progress = 0f)
        }
        val dx = x - startX
        val dy = y - startY
        if (!pulling) {
            if (dy < 0f) {
                reset()
                return PullMoveResult(intercepted = false, progress = 0f)
            }
            if (abs(dx) > touchSlop && abs(dx) >= dy) {
                reset()
                return PullMoveResult(intercepted = false, progress = 0f)
            }
            if (dy > touchSlop && dy > abs(dx) * 1.5f) {
                pulling = true
                startY = y
                currentDistance = 0f
                return PullMoveResult(intercepted = true, progress = 0f)
            }
            return PullMoveResult(intercepted = false, progress = 0f)
        }
        val raw = (y - startY).coerceAtLeast(0f)
        val damped = (raw * 0.5f).coerceAtMost(maxPullDistance)
        currentDistance = damped
        val progress = (damped / triggerDistance).coerceIn(0f, 1.5f)
        return PullMoveResult(intercepted = true, progress = progress)
    }

    fun onUp(): Boolean {
        val triggered = pulling && currentDistance >= triggerDistance
        reset()
        return triggered
    }

    fun onCancel() {
        reset()
    }

    private fun reset() {
        tracking = false
        pulling = false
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
                val result = gesture.onMove(ev.x, ev.y, ev.pointerCount, canStartPull())
                if (result.intercepted) {
                    onPullProgress(result.progress)
                    return true
                }
                return false
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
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
