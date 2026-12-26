package dev.binoui.canopy

import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** How far the pane is open, moved by a finger or on its own. */
@Stable
internal class PaneSlide(private val scope: CoroutineScope) {
    /** From 0, closed, to 1. */
    var position by mutableFloatStateOf(0f)
        private set

    /** Where it rests, or is on its way to. */
    var open by mutableStateOf(false)
        private set
    val visible by derivedStateOf { position > 0f }
    private var motion: Job? = null

    fun drag(by: Float) {
        motion?.cancel()
        position = (position + by).coerceIn(0f, 1f)
    }

    /** Lets go of it after a drag at [velocity], in pane widths a second. */
    fun release(velocity: Float) = move(
        when {
            abs(velocity) > 1f -> velocity > 0f
            open -> position > .6f
            else -> position > .4f
        },
    )

    fun move(open: Boolean) {
        motion?.cancel()
        this.open = open
        val target = if (open) 1f else 0f
        if (position == target) return
        motion = scope.launch {
            animate(position, target, animationSpec = tween(if (open) 320 else 280, easing = Settle)) { value, _ ->
                position = value
            }
        }
    }

    /** Closes it at once, for a window where it stands beside the page. */
    fun reset() {
        motion?.cancel()
        open = false
        position = 0f
    }
}

/** Lets a sideways drag move the pane, which is [width] pixels wide. */
@Composable
internal fun Modifier.slidesPane(slide: PaneSlide, width: Float, enabled: Boolean): Modifier = draggable(
    rememberDraggableState { slide.drag(it / width) },
    Orientation.Horizontal,
    enabled = enabled,
    onDragStopped = { velocity -> slide.release(velocity / width) },
)

/**
 * Keeps the pane under the page, which slides aside to show it. Where a window has room for both,
 * they stand [docked] beside each other. The page is the same composition in both, because its web
 * view cannot move to another place.
 */
@Composable
internal fun PaneHost(
    slide: PaneSlide,
    width: Dp,
    docked: Boolean,
    hidden: Boolean,
    close: () -> Unit,
    pane: @Composable () -> Unit,
    page: @Composable () -> Unit,
) {
    val colors = palette
    val wide = with(LocalDensity.current) { width.toPx() }
    val beside = docked && !hidden
    Box(Modifier.fillMaxSize().background(colors.chrome)) {
        Box(
            Modifier.width(width).fillMaxHeight().layout { measurable, constraints ->
                val placeable = measurable.measure(constraints)
                layout(placeable.width, placeable.height) {
                    if (beside || slide.visible) placeable.placeWithLayer(0, 0) {
                        translationX = if (docked) 0f else (slide.position - 1f) * 34.dp.toPx()
                    }
                }
            }.slidesPane(slide, wide, !docked),
        ) { pane() }
        Spacer(
            Modifier.fillMaxSize().drawBehind {
                val edge = slide.position * wide
                val reach = 20.dp.toPx()
                if (edge > 0f) drawRect(
                    Brush.horizontalGradient(
                        listOf(Color.Transparent, Color.Black.copy(alpha = colors.cast * slide.position)), edge - reach, edge,
                    ),
                    Offset(edge - reach, 0f), Size(reach + 24.dp.toPx(), size.height),
                )
            },
        )
        Box(
            Modifier.padding(start = if (beside) width else 0.dp).fillMaxSize().graphicsLayer {
                val round = 24.dp * slide.position
                translationX = slide.position * wide
                shape = RoundedCornerShape(topStart = round, bottomStart = round)
                clip = true
            }.background(colors.bg).drawWithContent {
                drawContent()
                if (beside) drawLine(colors.line, Offset.Zero, Offset(0f, size.height), 2.dp.toPx())
                else if (slide.visible) drawRoundRect(
                    colors.line, cornerRadius = CornerRadius(24.dp.toPx() * slide.position),
                    alpha = slide.position, style = Stroke(2.dp.toPx()),
                )
            },
        ) {
            Box(if (slide.open) Modifier.fillMaxSize().clearAndSetSemantics {} else Modifier.fillMaxSize()) { page() }
            if (slide.visible) Box(
                Modifier.fillMaxSize().drawBehind { drawRect(colors.shade, alpha = slide.position) }
                    .slidesPane(slide, wide, slide.open)
                    .then(
                        if (slide.open) {
                            Modifier.clickable(interactionSource = null, indication = null, onClick = close)
                                .semantics { contentDescription = "Close tabs and sessions" }
                        } else Modifier,
                    ),
            )
        }
    }
}
