package dev.binoui.canopy

import android.net.Uri
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status
import uniffi.canopy_android.TabKind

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
    Note("M5 3h10l4 4v14H5zM14 3v5h5M8 12h8M8 16h6"),
    Image("M3 4h18v16H3zM3 17l6-6 5 5 3-3 4 4M15 8h1"),
    Session("M2 8l10-5 10 5-10 5zM2 12l10 5 10-5M2 16l10 5 10-5"),
    Branch("M6 4v13q0 2 2 2h11M6 14q0-7 7-7h6m-3-3 3 3-3 3"),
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

internal val PageBadge.isNative get() = kind != TabKind.WEB

@Composable
internal fun PageIcon(pictures: MapPictures, page: PageBadge, size: Dp) {
    PageIcon(pictures, page.kind, page.site, size)
}

@Composable
internal fun PageIcon(pictures: MapPictures, kind: TabKind, site: String, size: Dp, modifier: Modifier = Modifier) {
    Box(modifier) {
        when (kind) {
            TabKind.WEB -> SiteIcon(pictures, site, size)
            TabKind.NOTE -> Mark(Glyph.Note, size)
            TabKind.IMAGE -> Mark(Glyph.Image, size)
        }
    }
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

internal val PageToolbarHeight = 56.dp

@Composable
internal fun PageToolbar(
    showing: Showing,
    progress: Int,
    back: () -> Unit,
    edit: () -> Unit,
    menu: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val url = activePageUrl(showing)
    val native = showing.page?.takeIf { it.isNative }
    Box {
        Row(
            Modifier.fillMaxWidth().height(PageToolbarHeight).background(colors.surfaceContainerLow).padding(horizontal = 3.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MarkButton(Glyph.Back, "Back", back)
            Row(
                Modifier.weight(1f).heightIn(min = 40.dp).clip(CircleShape)
                    .background(colors.surface).then(if (native == null) Modifier.clickable(onClickLabel = "Edit address", onClick = edit) else Modifier)
                    .padding(horizontal = 14.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val glyph = when (native?.kind) {
                    TabKind.NOTE -> Glyph.Note
                    TabKind.IMAGE -> Glyph.Image
                    else -> Glyph.Tune
                }
                Mark(glyph, 17.dp, colors.onSurfaceVariant)
                Text(
                    native?.displayName ?: Uri.parse(url).host ?: url, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            ProfileButton()
            MarkButton(Glyph.More, "Page menu", menu)
        }
        val line = Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(2.dp)
        if (progress in 1..99) LinearProgressIndicator(progress = { progress / 100f }, modifier = line)
        else if (showing.status is Status.Loading) LinearProgressIndicator(modifier = line)
    }
}

internal enum class BarDestination { Map, NewTab, Tabs }

@Composable
internal fun TreeBar(
    count: UInt,
    active: BarDestination?,
    hasSession: Boolean,
    onMap: () -> Unit,
    onPlus: () -> Unit,
    onTabs: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Column(modifier.fillMaxWidth().background(colors.surfaceContainerLow)) {
        HorizontalDivider(color = colors.outlineVariant.copy(alpha = .55f))
        Row(Modifier.fillMaxWidth().fillMaxHeight().padding(horizontal = 5.dp)) {
            for (destination in BarDestination.entries) {
                val selected = active == destination
                val ink = if (selected || destination == BarDestination.Map) colors.primary else colors.onSurface
                val (label, action) = when (destination) {
                    BarDestination.Map -> when {
                        selected -> "Return to page"
                        hasSession -> "Tree map"
                        else -> "Islands"
                    } to onMap
                    BarDestination.NewTab -> (if (selected) "Cancel new tab or tree" else "New tab or tree") to onPlus
                    BarDestination.Tabs -> "Open tabs, $count" to onTabs
                }
                Box(
                    Modifier.weight(1f).fillMaxHeight()
                        .clickable(role = Role.Button, onClick = action)
                        .semantics { contentDescription = label; this.selected = selected },
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        Modifier.size(58.dp, 36.dp).clearAndSetSemantics {}
                            .background(if (selected) colors.primaryContainer else Color.Transparent, CircleShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        when (destination) {
                            BarDestination.Map -> Mark(Glyph.Canopy, 25.dp, ink)
                            BarDestination.NewTab -> Mark(Glyph.Plus, 28.dp, ink)
                            BarDestination.Tabs -> TabCounter(count, ink)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun TabCounter(count: UInt, ink: Color) {
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.size(13.dp, 2.dp).background(ink, CircleShape))
        Box(Modifier.padding(top = 3.dp), contentAlignment = Alignment.Center) {
            Canvas(Modifier.size(20.dp, 19.dp)) {
                drawRoundRect(ink, cornerRadius = CornerRadius(5.dp.toPx()), style = Stroke(1.8.dp.toPx()))
            }
            Text(
                if (count > 99u) "99+" else count.toString(),
                color = ink, fontWeight = FontWeight.SemiBold, fontSize = if (count > 99u) 9.sp else 12.sp,
                lineHeight = 14.sp, maxLines = 1,
            )
        }
    }
}
