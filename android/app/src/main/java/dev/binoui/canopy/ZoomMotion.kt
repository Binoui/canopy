package dev.binoui.canopy

import android.graphics.Bitmap
import android.view.MotionEvent
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.unit.IntSize
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import uniffi.canopy_android.FlowCard
import uniffi.canopy_android.Islands
import uniffi.canopy_android.MapPoint
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.log2
import kotlin.math.pow
import kotlin.math.roundToInt

internal class ZoomScene(
    val flow: FlowPlacement,
    val flowPan: Offset,
    val islands: Islands,
    val islandPan: Float,
    val card: FlowCard,
    val picture: Bitmap?,
) {
    val cardTop = flow.point(card.rect.origin, flowPan) + Offset(0f, MapHeaderHeight.value)
    val cardSize = Offset(card.rect.width.toFloat(), card.rect.height.toFloat()) * flow.scale
    val cardCenter = cardTop + cardSize / 2f
    val flowCenter = flow.point(MapPoint(0.0, 0.0), flowPan) +
        Offset(flow.width / 2f, MapHeaderHeight.value + flow.height / 2f)
    val islandCenter = islands.islands.firstOrNull { it.tree == flow.layout.tree }?.center?.offset()
        ?.plus(Offset(0f, MapHeaderHeight.value + islandPan))
        ?: Offset(flow.room.width.toFloat() / 2f, flow.room.height.toFloat() / 2f)

    val islandScale = 104f / maxOf(flow.width, flow.height).coerceAtLeast(104f)
}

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
        val furthest = if (position == ZoomLevel.Page.ordinal.toFloat()) ZoomLevel.Flow else ZoomLevel.Islands
        gesture = ZoomDrag(position, furthest.ordinal, time)
    }

    fun move(delta: Float, time: Long) {
        gesture?.let {
            val next = (it.start + delta).coerceIn(0f, it.furthest.toFloat())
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
        settle(ZoomLevel.entries[projected.roundToInt().coerceIn(0, drag.furthest)], done)
    }

    fun settle(level: ZoomLevel, done: (ZoomLevel) -> Unit) {
        animation?.cancel()
        gesture = null
        val target = level.ordinal.toFloat()
        animation = scope.launch {
            val duration = (abs(target - position) * 360f).roundToInt().coerceIn(180, 460)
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

    private class ZoomDrag(val start: Float, val furthest: Int, var time: Long, var velocity: Float = 0f)

    private companion object {
        val EaseOutCubic = Easing { fraction -> 1f - (1f - fraction).pow(3) }
    }
}

internal class ZoomGestures(
    val level: ZoomLevel,
    val start: (Long) -> Boolean,
    val move: (Float, Long) -> Unit,
    val release: (Long, Boolean) -> Unit,
)

internal class PinchZoom(
    private val gestures: () -> ZoomGestures,
    private val pageAtMinimumScale: () -> Boolean,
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
                distance = if (event.pointerCount == 2) {
                    when {
                        gestures().level == ZoomLevel.Page -> span(event).takeIf { pageAtMinimumScale() }
                        claim(event, cancelChild) -> span(event)
                        else -> null
                    }
                } else null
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

internal fun Modifier.flowZoom(motion: ZoomMotion, scene: ZoomScene) = graphicsLayer {
    val z = motion.position
    val entering = z.coerceIn(0f, 1f)
    val leaving = (z - 1f).coerceIn(0f, 1f)
    val scale = if (z <= 1f) mix(1.18f, 1f, entering) else mix(1f, scene.islandScale, leaving)
    val pivot = if (z <= 1f) scene.cardCenter else scene.flowCenter
    val shift = (scene.islandCenter - scene.flowCenter) * leaving
    val translation = (pivot * (1f - scale) + shift) * density
    transformOrigin = TransformOrigin(0f, 0f)
    scaleX = scale
    scaleY = scale
    translationX = translation.x
    translationY = translation.y
    alpha = if (z <= 1f) smooth(.02f, .55f, z) else 1f - smooth(1.25f, 1.8f, z)
    compositingStrategy = CompositingStrategy.ModulateAlpha
}

internal fun Modifier.islandsZoom(motion: ZoomMotion, scene: ZoomScene) = graphicsLayer {
    val z = motion.position
    val scale = mix(2.3f, 1f, (z - 1f).coerceIn(0f, 1f))
    val translation = scene.islandCenter * ((1f - scale) * density)
    transformOrigin = TransformOrigin(0f, 0f)
    scaleX = scale
    scaleY = scale
    translationX = translation.x
    translationY = translation.y
    alpha = smooth(1.12f, 1.7f, z)
    compositingStrategy = CompositingStrategy.ModulateAlpha
}

internal fun Modifier.zoomChrome(motion: ZoomMotion, level: ZoomLevel) = graphicsLayer {
    alpha = (1f - abs(motion.position - level.ordinal) * 2.2f).coerceIn(0f, 1f)
}

@Composable
internal fun PageZoom(motion: ZoomMotion, scene: ZoomScene) {
    val bitmap = remember(scene.picture) { scene.picture?.asImageBitmap() }
    val cardColor = MaterialTheme.colorScheme.primaryContainer
    val clip = remember { Path() }
    Canvas(Modifier.fillMaxSize()) {
        val z = motion.position
        if (z >= 1f) return@Canvas
        val cardScale = mix(1.18f, 1f, z)
        val cardSize = scene.cardSize * (cardScale * density)
        val top = scene.cardCenter * density - cardSize / 2f
        val scale = mix(1f, cardSize.x / size.width, z)
        val width = size.width * scale
        val height = minOf(size.height, mix(size.height, cardSize.y * size.width / cardSize.x, z)) * scale
        translate(top.x * z, top.y * z) {
            val radius = CornerRadius(9f * density * z)
            if (bitmap == null) {
                drawRoundRect(cardColor, size = Size(width, height), cornerRadius = radius)
            } else {
                clip.reset()
                clip.addRoundRect(RoundRect(Rect(0f, 0f, width, height), radius))
                clipPath(clip) {
                    drawImage(
                        bitmap, dstSize = IntSize(
                            width.roundToInt().coerceAtLeast(1),
                            (size.height * scale).roundToInt().coerceAtLeast(1),
                        ),
                    )
                }
            }
        }
    }
}

private fun mix(from: Float, to: Float, progress: Float): Float = from + (to - from) * progress

private fun smooth(from: Float, to: Float, value: Float): Float {
    val t = ((value - from) / (to - from)).coerceIn(0f, 1f)
    return t * t * (3f - 2f * t)
}
