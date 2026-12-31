package dev.binoui.canopy

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp

private fun box(x: Float, y: Float, width: Float, height: Float, r: Float): String {
    val across = width - 2 * r
    val down = height - 2 * r
    return "M${x + r} ${y}h${across}a$r $r 0 0 1 $r ${r}v${down}a$r $r 0 0 1 -$r ${r}" +
        "h-${across}a$r $r 0 0 1 -$r -${r}v-${down}a$r $r 0 0 1 $r -${r}z"
}

private fun ring(x: Float, y: Float, r: Float) = "M${x - r} ${y}a$r $r 0 1 0 ${2 * r} 0a$r $r 0 1 0 -${2 * r} 0z"

/** The desktop's icons, from desktop/src/app/chrome.rs, on a 24 by 24 grid. */
internal enum class Glyph(private val lines: String, val weight: Float = 1.8f, private val solid: String = "") {
    AddTask(box(3f, 3f, 18f, 18f, 3f) + "M7 12l3.5 3.5 6.5-7", 1.7f),
    Back("M20 12H4m7-7-7 7 7 7", 1.9f),
    Bookmark("M6 3h12v18l-6-4-6 4z", 1.7f),
    Bookmarked("M6 3h12v18l-6-4-6 4z", 1.7f, "M6 3h12v18l-6-4-6 4z"),
    Branch("M6 3v9a5 5 0 0 0 5 5h8m0 0-3.5-3.5M19 17l-3.5 3.5"),
    Check("m5 12.5 4.5 4.5L19 7.5", 2f),
    Close("M6.5 6.5l11 11M17.5 6.5l-11 11"),
    Column(box(3f, 4f, 18f, 16f, 2f) + "M10 4v16"),
    Copy(box(8.5f, 8.5f, 12f, 12f, 2.5f) + "M15.5 5.5v-.5a1.5 1.5 0 0 0-1.5-1.5H5A1.5 1.5 0 0 0 3.5 5v9A1.5 1.5 0 0 0 5 15.5h.5", 1.7f),
    Down("M7 10l5 5 5-5", 2f),
    Download("M12 3.5V15m0 0-4.5-4.5M12 15l4.5-4.5M4.5 20.5h15"),
    File("M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5", 1.7f),
    Fit("M9 4H4v5m11-5h5v5M4 15v5h5m6 0h5v-5"),
    Folder("M3 19V5a1 1 0 0 1 1-1h5l2 3h8a1 1 0 0 1 1 1v2M3 19l3-9h16l-3 9z"),
    Forest("M5 12h14M7 12c5 0 4-8 10-8M7 12c5 0 4 8 10 8", 2f, ring(4f, 12f, 3.3f) + ring(18f, 4f, 3f) + ring(20f, 12f, 3f) + ring(18f, 20f, 3f)),
    Forward("M4 12h16m-7-7 7 7-7 7", 1.9f),
    History("M3 5v5h5M3.5 10a8.6 8.6 0 1 1 1 7M12 7v5l3 2"),
    Image(box(2.5f, 4f, 19f, 16f, 2.5f) + ring(8f, 9f, 1.6f) + "M3 17l5-4 3 2 5-5 5 5", 1.7f),
    Key("M13.5 10.5a5 5 0 1 0-3.1-3.1L2 15.8V21h5v-3h3v-3h2l2-2", solid = ring(17f, 6f, 1.2f)),
    Lock(box(5f, 10f, 14f, 11f, 2f) + "M8 10V7a4 4 0 0 1 8 0v3"),
    Monitor(box(2.5f, 4f, 19f, 13f, 2f) + "M12 17v3m-4 0h8"),
    More("M5 12h.1M12 12h.1M19 12h.1", 3.1f),
    Move("M4 7V5a1 1 0 0 1 1-1h4l2 3h8a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1h-6M3 14h9m-3-3.5 3.5 3.5L9 17.5", 1.7f),
    Note(box(4f, 3f, 16f, 18f, 2.5f) + "M8 8h8M8 12h8M8 16h4", 1.7f),
    Outward("M10 5H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5M10 14 21 3m-8 0h8v8"),
    Paste(box(8f, 2f, 8f, 5f, 1f) + "M8 4H5a1 1 0 0 0-1 1v15a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1V5a1 1 0 0 0-1-1h-3M8 12h8M8 16h6", 1.7f),
    Pencil("m4 20 1-4.5L16 4.5a2 2 0 0 1 3 0l.5.5a2 2 0 0 1 0 3L8.5 19z", 1.7f),
    Person(ring(12f, 8f, 4f) + "M4 20.5c0-4 3.6-6 8-6s8 2 8 6"),
    Pin("M9 3h6l-1 7 4 4v2H6v-2l4-4zM12 16v6", 1.6f),
    Plus("M12 5v14M5 12h14", 1.9f),
    Reload("M20 5v6h-6m6 0a8 8 0 1 0-2 7"),
    Sapling("M12 21V9m0 9c0-5-7-2-7-8m7 6c0-5 7-2 7-8", 2f, ring(12f, 5.5f, 3.5f) + "M7.5 12C3 12 1 9 1 5q6.5 0 6.5 7M16.5 11Q16.5 4 23 4q0 7-6.5 7"),
    Search(ring(11f, 11f, 6.5f) + "M20 20l-4.2-4.2", 1.9f),
    Settings("M3 6h3m5 0h10M3 12h10m5 0h3M3 18h3m5 0h10" + ring(8.5f, 6f, 2.4f) + ring(15.5f, 12f, 2.4f) + ring(8.5f, 18f, 2.4f), 1.7f),
    Share("M12 15V3.5m0 0L8 7.5m4-4 4 4M7 11H5v9.5h14V11h-2"),
    Shield("M12 3 5 5.5V11c0 5 3 8 7 10 4-2 7-5 7-10V5.5z"),
    Site("M3 8h9m5 0h4M3 16h4m5 0h9" + ring(14.5f, 8f, 2.4f) + ring(9.5f, 16f, 2.4f)),
    Ungroup("M3 9V5a1 1 0 0 1 1-1h5l2 3h8a1 1 0 0 1 1 1v3M4 20 18 13M4 13l14 7", 1.7f),
    Up("M7 14l5-5 5 5", 2f),
    ;

    val stroke: Path by lazy(LazyThreadSafetyMode.NONE) { PathParser().parsePathString(lines).toPath() }
    val fill: Path? by lazy(LazyThreadSafetyMode.NONE) {
        if (solid.isEmpty()) null else PathParser().parsePathString(solid).toPath()
    }
}

@Composable
internal fun Mark(glyph: Glyph, size: Dp = 22.dp, tint: Color = LocalContentColor.current, modifier: Modifier = Modifier) {
    Canvas(modifier.size(size)) {
        scale(this.size.width / 24f, pivot = Offset.Zero) {
            drawPath(glyph.stroke, tint, style = Stroke(glyph.weight, cap = StrokeCap.Round, join = StrokeJoin.Round))
            glyph.fill?.let { drawPath(it, tint) }
        }
    }
}

@Composable
internal fun MarkButton(
    glyph: Glyph,
    label: String,
    click: () -> Unit,
    modifier: Modifier = Modifier,
    area: DpSize = DpSize(48.dp, 48.dp),
    size: Dp = 22.dp,
    tint: Color = palette.muted,
    enabled: Boolean = true,
    selected: Boolean = false,
) {
    val colors = palette
    Box(
        modifier.size(area).clip(RoundedCornerShape(14.dp))
            .background(if (selected) colors.active else Color.Transparent)
            .clickable(enabled = enabled, role = Role.Button, onClick = click)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Mark(glyph, size, if (selected) colors.ink else if (enabled) tint else tint.copy(alpha = .38f))
    }
}
