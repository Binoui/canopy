package dev.binoui.canopy

import android.net.Uri
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status

internal enum class Glyph(data: String) {
    Canopy("M6 12h10M8 12c4 0 4-7.5 7.6-7.5M8 12c4 0 4 7.5 7.6 7.5"),
    Back("M20 12H4l7-7m0 14-7-7"),
    Arrow("M4 12h16m-7-7 7 7-7 7"),
    Outward("M5 19 18 6M6 6h12v12"),
    Forward("m9 6 6 6-6 6"),
    Up("m6 15 6-6 6 6"),
    Down("m6 9 6 6 6-6"),
    Pin("m15 3 6 6-2 2-2-1-5 5v4l-1 1-7-7 1-1h4l5-5-1-2zM8 16l-5 5"),
    Plus("M12 4v16M4 12h16"),
    Close("M5 5l14 14M5 19 19 5"),
    Search("M16 16l5 5"),
    Tune("M3 7h3m5 0h10M3 17h10m5 0h3"),
    Branch("M6 4v13q0 2 2 2h11M6 14q0-7 7-7h6m-3-3 3 3-3 3"),
    Tree("M14 4h7m-3.5-3.5v7M9 5H6a3 3 0 0 0-3 3v10a3 3 0 0 0 3 3h10a3 3 0 0 0 3-3v-6"),
    Check("m4 12 5 5L20 6"),
    More(""),
    ;

    val path: Path = PathParser().parsePathString(data).toPath()
}

@Composable
internal fun Mark(glyph: Glyph, size: Dp = 22.dp, tint: Color = MaterialTheme.colorScheme.onSurface) {
    Canvas(Modifier.size(size)) {
        scale(this.size.width / 24f, pivot = Offset.Zero) {
            val stroke = Stroke(width = 1.8f, cap = StrokeCap.Round, join = StrokeJoin.Round)
            drawPath(glyph.path, tint, style = stroke)
            fun ring(x: Float, y: Float, r: Float) = drawCircle(tint, r, Offset(x, y), style = stroke)
            when (glyph) {
                Glyph.Canopy -> {
                    ring(4f, 12f, 2f)
                    ring(18f, 4.5f, 2.4f)
                    ring(19f, 12f, 2.4f)
                    ring(18f, 19.5f, 2.4f)
                }
                Glyph.Search -> ring(10f, 10f, 7f)
                Glyph.Tune -> { ring(8.5f, 7f, 2.5f); ring(15.5f, 17f, 2.5f) }
                Glyph.More -> for (y in 5..19 step 7) drawCircle(tint, 1.8f, Offset(12f, y.toFloat()))
                else -> Unit
            }
        }
    }
}

@Composable
internal fun MarkButton(
    glyph: Glyph,
    label: String,
    click: () -> Unit,
    modifier: Modifier = Modifier,
    selected: Boolean = false,
) {
    val colors = MaterialTheme.colorScheme
    Box(
        modifier.size(48.dp).clip(RoundedCornerShape(15.dp))
            .background(if (selected) colors.primaryContainer else Color.Transparent)
            .clickable(role = Role.Button, onClick = click)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) { Mark(glyph, if (glyph == Glyph.Plus) 26.dp else 22.dp, if (selected) colors.primary else colors.onSurface) }
}

internal val PageBadge.displayName get() = name.ifBlank { site }
internal fun pageCount(n: Int) = if (n == 1) "1 page" else "$n pages"

@Composable
internal fun ShortLabel(title: String, subtitle: String?, modifier: Modifier, selected: Boolean = false) {
    val colors = MaterialTheme.colorScheme
    Column(modifier, verticalArrangement = Arrangement.Center) {
        Text(
            title, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 14.sp, lineHeight = 19.sp,
            fontWeight = FontWeight.Medium, color = colors.onSurface,
        )
        if (subtitle != null) Text(
            subtitle, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 12.sp, lineHeight = 16.sp,
            color = if (selected) colors.primary else colors.onSurfaceVariant,
        )
    }
}

@Composable
internal fun PageToolbar(
    showing: Showing,
    progress: Int,
    back: () -> Unit,
    edit: () -> Unit,
    pin: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val url = activePageUrl(showing)
    Box {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MarkButton(Glyph.Back, "Back", back)
            Row(
                Modifier.weight(1f).heightIn(min = 40.dp).clip(CircleShape)
                    .background(colors.surfaceContainerHigh).clickable(onClick = edit)
                    .padding(horizontal = 14.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Mark(Glyph.Tune, 17.dp, colors.onSurfaceVariant)
                Text(
                    Uri.parse(url).host ?: url, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            if (showing.page != null) {
                MarkButton(Glyph.Pin, if (showing.pinned) "Unpin page" else "Pin page", pin, selected = showing.pinned)
            }
        }
        val line = Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(2.dp)
        if (progress in 1..99) LinearProgressIndicator(progress = { progress / 100f }, modifier = line)
        else if (showing.status is Status.Loading) LinearProgressIndicator(modifier = line)
    }
}

@Composable
internal fun TreeBar(
    showing: Showing?,
    count: Int,
    settings: Boolean,
    start: Boolean,
    outline: Boolean,
    directory: Boolean,
    onTree: () -> Unit,
    onPlus: () -> Unit,
    onAll: () -> Unit,
    onMenu: () -> Unit,
    onClose: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val tree = showing?.tree
    val latestClose by rememberUpdatedState(onClose)
    val latestTree by rememberUpdatedState(onTree)
    var swipe by remember { mutableFloatStateOf(0f) }
    val armed = swipe >= 1f
    LaunchedEffect(showing?.page?.id, onClose != null) { swipe = 0f }
    Row(
        modifier.fillMaxWidth().background(colors.surfaceContainerLow).padding(horizontal = 10.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(2.7f).heightIn(min = 48.dp).clip(RoundedCornerShape(17.dp))
                .background(if (armed) colors.errorContainer else colors.primaryContainer)
                .pointerInput(showing?.page?.id, onClose != null) {
                    var drag = Offset.Zero
                    val distance = 64.dp.toPx()
                    detectDragGestures(
                        onDragStart = { drag = Offset.Zero },
                        onDragCancel = { swipe = 0f },
                        onDragEnd = {
                            if (swipe >= 1f) latestClose?.invoke()
                            else if (-drag.y > distance / 2 && -drag.y > kotlin.math.abs(drag.x)) latestTree()
                            swipe = 0f
                        },
                    ) { change, delta ->
                        change.consume()
                        drag += delta
                        swipe = if (latestClose != null && -drag.x > kotlin.math.abs(drag.y)) -drag.x / distance else 0f
                    }
                }
                .clickable(role = Role.Button, onClick = onTree)
                .semantics {
                    if (onClose != null) customActions = listOf(CustomAccessibilityAction("Close branch") { onClose(); true })
                }
                .padding(horizontal = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (swipe > .18f) {
                Mark(Glyph.Close, 19.dp, if (armed) colors.onErrorContainer else colors.primary)
                Text(if (armed) "Release to close" else "Close branch", fontSize = 13.sp, maxLines = 1,
                    color = if (armed) colors.onErrorContainer else colors.onSurface)
            } else {
                Mark(Glyph.Canopy, 23.dp, colors.primary)
                val detail = showing?.next?.let { "${it.waiting} waiting" } ?: showing?.let { pageCount(it.pages.toInt()) }
                ShortLabel(tree?.name ?: "Canopy", if (tree == null) "Library" else detail, Modifier.weight(1f), true)
                Mark(if (outline) Glyph.Down else Glyph.Up, 16.dp, colors.primary)
            }
        }
        MarkButton(if (start) Glyph.Close else Glyph.Plus, if (start) "Cancel new page" else "New page",
            onPlus, Modifier.weight(1f))
        Box(
            Modifier.weight(1f).height(48.dp).clip(RoundedCornerShape(15.dp))
                .background(if (directory) colors.primaryContainer else Color.Transparent)
                .clickable(role = Role.Button, onClick = onAll).semantics { contentDescription = if (count == 1) "1 open tree" else "$count open trees" },
            contentAlignment = Alignment.Center,
        ) {
            val ink = if (directory) colors.primary else colors.onSurface
            Canvas(Modifier.size(24.dp)) {
                val stroke = 2.dp.toPx()
                drawRoundRect(ink, cornerRadius = androidx.compose.ui.geometry.CornerRadius(6.dp.toPx()), style = Stroke(stroke))
                drawLine(ink, Offset(6.dp.toPx(), -4.dp.toPx()), Offset(18.dp.toPx(), -4.dp.toPx()), stroke, StrokeCap.Round)
            }
            Text(if (count > 99) "99+" else count.toString(), color = ink, fontWeight = FontWeight.SemiBold,
                fontSize = if (count > 99) 10.sp else 12.sp, maxLines = 1)
        }
        MarkButton(Glyph.More, if (settings) "Settings" else "Page menu", onMenu, Modifier.weight(1f))
    }
}
