package dev.binoui.canopy

import android.graphics.Bitmap
import android.view.MotionEvent
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.IntSize
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.log2
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import uniffi.canopy_android.FlowCard

/** Reading a page, or looking at the map it is on. */
internal enum class ZoomLevel { Page, Map }

/** A page on its way between the whole screen and its [card] on the map. */
internal class ZoomScene(val placement: MapPlacement, val view: MapView, card: FlowCard, val picture: Bitmap?) {
    val size = placement.card * view.zoom
    val centre = view.pan + (placement.at(card) + Offset(placement.card.width, placement.card.height) / 2f) * view.zoom
}

/** Moves between the page, at 0, and the map, at 1. */
internal class ZoomMotion(private val scope: CoroutineScope) {
    var position by mutableFloatStateOf(0f)
        private set
    var scene by mutableStateOf<ZoomScene?>(null)
        private set
    private var animation: Job? = null
    private var gesture: ZoomDrag? = null

    fun start(scene: ZoomScene, level: ZoomLevel) {
        position = level.ordinal.toFloat()
        this.scene = scene
    }

    fun begin(time: Long) {
        animation?.cancel()
        gesture = ZoomDrag(position, time)
    }

    fun move(delta: Float, time: Long) {
        gesture?.let {
            val next = (it.start + delta).coerceIn(0f, 1f)
            if (next != position) {
                it.velocity = (next - position) * 1000f / (time - it.time).coerceAtLeast(1)
                it.time = time
                position = next
            }
        }
    }

    fun release(time: Long, canceled: Boolean, done: (ZoomLevel) -> Unit) {
        val drag = gesture ?: return
        gesture = null
        val projected = if (canceled) drag.start else {
            val velocity = drag.velocity.takeIf { time - drag.time <= 90 } ?: 0f
            position + 0.12f * velocity.coerceIn(-4f, 4f)
        }
        settle(if (projected > .5f) ZoomLevel.Map else ZoomLevel.Page, done)
    }

    fun settle(level: ZoomLevel, done: (ZoomLevel) -> Unit) {
        animation?.cancel()
        gesture = null
        val target = level.ordinal.toFloat()
        animation = scope.launch {
            val duration = (abs(target - position) * 360f).roundToInt().coerceIn(180, 360)
            if (target != position) {
                animate(position, target, animationSpec = tween(duration, easing = EaseOutCubic)) { value, _ ->
                    position = value
                }
            }
            position = target
            done(level)
            scene = null
        }
    }

    fun cancel() {
        animation?.cancel()
        animation = null
        gesture = null
        scene = null
    }

    private class ZoomDrag(val start: Float, var time: Long, var velocity: Float = 0f)

    private companion object {
        val EaseOutCubic = Easing { fraction -> 1f - (1f - fraction).pow(3) }
    }
}

internal class ZoomGestures(
    val start: (Long) -> Boolean,
    val move: (Float, Long) -> Unit,
    val release: (Long, Boolean) -> Unit,
)

/** Turns two fingers closing in on a page into a way out to the map. The page keeps every other touch. */
internal class PinchZoom(
    private val gestures: () -> ZoomGestures,
    private val pageAtMinimumScale: () -> Boolean,
    private val pageBounds: () -> Rect,
    private val touchSlop: () -> Float,
) {
    private var distance: Float? = null
    private var consumesStream = false

    fun handle(event: MotionEvent, cancelChild: () -> Unit): Boolean {
        val action = event.actionMasked
        when (action) {
            MotionEvent.ACTION_DOWN -> {
                distance = null
                consumesStream = false
            }
            MotionEvent.ACTION_POINTER_DOWN -> if (!consumesStream) {
                val page = pageBounds()
                val inside = event.pointerCount == 2 && (0..1).all { Offset(event.getX(it), event.getY(it)) in page }
                distance = if (inside && pageAtMinimumScale()) span(event) else null
            }
            MotionEvent.ACTION_MOVE -> if (event.pointerCount >= 2) {
                distance?.let { start ->
                    val now = span(event)
                    if (!consumesStream && abs(now - start) > touchSlop() &&
                        (now >= start || !claim(event, cancelChild))
                    ) distance = null
                    if (consumesStream) gestures().move(log2(start / now), event.eventTime)
                }
            }
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                if (consumesStream && distance != null) {
                    gestures().release(event.eventTime, action == MotionEvent.ACTION_CANCEL)
                }
                distance = null
            }
        }
        return consumesStream
    }

    private fun claim(event: MotionEvent, cancelChild: () -> Unit): Boolean {
        if (!gestures().start(event.eventTime)) return false
        consumesStream = true
        cancelChild()
        return true
    }

    private fun span(event: MotionEvent): Float = hypot(
        event.getX(1) - event.getX(0), event.getY(1) - event.getY(0),
    ).coerceAtLeast(1f)
}

/** Dragging up goes out to the map, dragging down goes back to the page. */
internal fun Modifier.dragZoom(gestures: () -> ZoomGestures): Modifier = pointerInput(Unit) {
    var distance = 0f
    var active = false
    var lastTime = 0L
    detectVerticalDragGestures(
        onDragStart = {
            lastTime = android.os.SystemClock.uptimeMillis()
            active = gestures().start(lastTime)
            distance = 0f
        },
        onDragEnd = { if (active) gestures().release(android.os.SystemClock.uptimeMillis(), false) },
        onDragCancel = { if (active) gestures().release(lastTime, true) },
    ) { change, amount ->
        if (active) {
            distance -= amount / density
            lastTime = change.uptimeMillis
            gestures().move(distance / 230f, lastTime)
        }
    }
}

/** The map while a page grows out of it, or shrinks into it. */
internal fun Modifier.mapZoom(motion: ZoomMotion, scene: ZoomScene) = graphicsLayer {
    val z = motion.position
    val scale = mix(NEAR, 1f, z)
    val shift = scene.centre * (1f - scale)
    transformOrigin = TransformOrigin(0f, 0f)
    scaleX = scale
    scaleY = scale
    translationX = shift.x
    translationY = shift.y
    alpha = smooth(.02f, .5f, z)
    compositingStrategy = CompositingStrategy.ModulateAlpha
}.clearAndSetSemantics {}

/** The bar of one level, which fades as the other one's takes over. */
internal fun Modifier.barZoom(motion: ZoomMotion, level: ZoomLevel) = graphicsLayer {
    alpha = 1f - abs(motion.position - level.ordinal)
}.clearAndSetSemantics {}

/** The page itself on its way. It ends as the card that stands for it. */
@Composable
internal fun PageZoom(motion: ZoomMotion, scene: ZoomScene) {
    val colors = palette
    val bitmap = remember(scene.picture) { scene.picture?.asImageBitmap() }
    val clip = remember { Path() }
    Canvas(Modifier.fillMaxSize()) {
        val z = motion.position
        val shown = 1f - smooth(.62f, 1f, z)
        if (shown == 0f) return@Canvas
        val card = scene.size * mix(NEAR, 1f, z)
        val corner = scene.centre - Offset(card.width, card.height) / 2f
        val scale = mix(1f, card.width / size.width, z)
        val width = size.width * scale
        val height = minOf(size.height, mix(size.height, card.height * size.width / card.width, z)) * scale
        translate(corner.x * z, corner.y * z) {
            val radius = CornerRadius(14f * density * z)
            if (bitmap == null) {
                drawRoundRect(colors.bg, size = Size(width, height), cornerRadius = radius, alpha = shown)
            } else {
                clip.reset()
                clip.addRoundRect(RoundRect(Rect(0f, 0f, width, height), radius))
                clipPath(clip) {
                    drawImage(
                        bitmap,
                        dstSize = IntSize(width.roundToInt().coerceAtLeast(1), (size.height * scale).roundToInt().coerceAtLeast(1)),
                        alpha = shown,
                    )
                }
            }
        }
    }
}

/** How much larger the map is drawn around a page that fills the screen. */
private const val NEAR = 1.18f

private fun mix(from: Float, to: Float, progress: Float): Float = from + (to - from) * progress

private fun smooth(from: Float, to: Float, value: Float): Float {
    val t = ((value - from) / (to - from)).coerceIn(0f, 1f)
    return t * t * (3f - 2f * t)
}
