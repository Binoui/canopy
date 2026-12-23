package dev.binoui.canopy

import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.graphics.ColorUtils
import uniffi.canopy_android.FlowCard
import uniffi.canopy_android.FlowMap
import uniffi.canopy_android.Island
import uniffi.canopy_android.Islands
import uniffi.canopy_android.MapDot
import uniffi.canopy_android.MapPoint
import uniffi.canopy_android.MapRoom
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TreeId

internal val MapHeaderHeight = 60.dp

internal enum class ZoomLevel { Page, Flow, Islands }

internal class FlowPlacement(val layout: FlowMap, val room: MapRoom) {
    val scale = layout.scale.toFloat().coerceAtLeast(0.9f)
    val width = layout.width.toFloat() * scale
    val height = layout.height.toFloat() * scale
    private val horizontalOverflow = (width + 24f - room.width.toFloat()).coerceAtLeast(0f)
    private val verticalOverflow = (height - room.height.toFloat()).coerceAtLeast(0f)
    private val origin = if (scale == layout.scale.toFloat()) {
        layout.origin.offset()
    } else {
        Offset(
            (room.width.toFloat() - width) / 2f,
            ((room.height.toFloat() - height) / 2f).coerceAtLeast(0f),
        )
    }

    fun clamp(pan: Offset) = Offset(
        pan.x.coerceIn(-horizontalOverflow / 2f, horizontalOverflow / 2f),
        pan.y.coerceIn(-verticalOverflow, 0f),
    )

    fun centerOn(card: FlowCard?): Offset {
        if (card == null) return Offset.Zero
        val center = point(card.rect.origin, Offset.Zero) +
            Offset(card.rect.width.toFloat(), card.rect.height.toFloat()) * (scale / 2f)
        return clamp(Offset(room.width.toFloat(), room.height.toFloat()) / 2f - center)
    }

    fun point(point: MapPoint, pan: Offset): Offset = origin + pan + point.offset() * scale
}

@Composable
internal fun FlowBoard(
    placement: FlowPlacement,
    openPages: Set<PageId>?,
    pan: Offset,
    pictures: MapPictures,
    onPan: (Offset) -> Unit,
    open: (PageId) -> Unit,
    onCardActions: (PageId) -> Unit,
    modifier: Modifier = Modifier,
    cardModifier: (FlowCard) -> Modifier = { Modifier },
) {
    val map = placement.layout
    val colors = MaterialTheme.colorScheme
    val curve = remember(map) {
        map.edges.map { edge ->
            Path().apply {
                moveTo(edge.start.x.toFloat(), edge.start.y.toFloat())
                cubicTo(
                    edge.controlA.x.toFloat(), edge.controlA.y.toFloat(),
                    edge.controlB.x.toFloat(), edge.controlB.y.toFloat(),
                    edge.end.x.toFloat(), edge.end.y.toFloat(),
                )
            } to edge.onPath
        }
    }

    val panBy by rememberUpdatedState(onPan)
    Box(modifier.fillMaxSize().pointerInput(map.tree) {
        detectDragGestures { change, amount ->
            change.consume()
            panBy(amount / density)
        }
    }) {
        Canvas(Modifier.fillMaxSize()) {
            val origin = placement.point(MapPoint(0.0, 0.0), pan)
            val scale = density * placement.scale
            drawContext.transform.translate(origin.x.dp.toPx(), origin.y.dp.toPx())
            drawContext.transform.scale(scale, scale, Offset.Zero)
            for ((path, onPath) in curve) {
                val color = if (onPath) colors.primary else colors.outlineVariant
                drawPath(path, color, style = Stroke(if (onPath) 2.5f else 1.5f))
            }
        }
        for (card in map.cards) key(card.visit) {
            val top = placement.point(card.rect.origin, pan)
            val width = (card.rect.width * placement.scale).dp
            val height = (card.rect.height * placement.scale).dp
            val status = when {
                card.here -> "Current"
                card.dot is MapDot.Queued -> "Waiting"
                openPages == null -> null
                card.visit in openPages -> "Open"
                else -> "Visited"
            }
            if (status != null) {
                Text(
                    status,
                    Modifier.offset(top.x.dp, (top.y - 26f).dp)
                        .background(if (card.here) colors.primaryContainer else colors.surface, RoundedCornerShape(8.dp))
                        .padding(horizontal = 6.dp, vertical = 2.dp),
                    color = when {
                        card.here -> colors.onPrimaryContainer
                        card.dot is MapDot.Queued -> waitingColor()
                        openPages?.contains(card.visit) == true -> colors.primary
                        else -> colors.onSurfaceVariant
                    },
                    style = MaterialTheme.typography.labelSmall,
                    maxLines = 1,
                )
            }
            Surface(
                modifier = Modifier.offset(top.x.dp, top.y.dp).size(width, height + 22.dp).then(cardModifier(card)),
                color = if (card.onPath) colors.primaryContainer else colors.surfaceContainerHigh,
                shape = RoundedCornerShape(9.dp),
                border = if (card.here) androidx.compose.foundation.BorderStroke(2.dp, colors.primary) else null,
            ) {
                Column(
                    Modifier.fillMaxSize()
                        .combinedClickable(
                            onClick = { open(card.visit) },
                            onLongClick = { onCardActions(card.visit) },
                        )
                        .semantics {
                            customActions = listOf(CustomAccessibilityAction("More actions") { onCardActions(card.visit); true })
                        },
                ) {
                    Box(Modifier.fillMaxWidth().height(height), contentAlignment = Alignment.Center) {
                        val picture = pictures.page(card.visit)
                        if (picture != null) {
                            Image(
                                picture.asImageBitmap(), null, Modifier.fillMaxSize(),
                                alignment = Alignment.TopCenter, contentScale = ContentScale.Crop,
                            )
                        } else {
                            PageIcon(pictures, card.kind, card.iconSite, 28.dp)
                        }
                        card.dot?.let { WaitingDot(it, Modifier.align(Alignment.TopEnd).padding(6.dp)) }
                    }
                    Row(
                        Modifier.fillMaxWidth().height(22.dp).padding(horizontal = 5.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        PageIcon(pictures, card.kind, card.iconSite, 13.dp)
                        Text(card.label, style = MaterialTheme.typography.labelSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
    }
}

@Composable
internal fun IslandsBoard(
    layout: Islands,
    room: MapRoom,
    pan: Float,
    pictures: MapPictures,
    onPan: (Float) -> Unit,
    open: (TreeId) -> Unit,
    onTreeActions: (TreeId) -> Unit,
    modifier: Modifier = Modifier,
) {
    val width = (room.width / if (room.width >= 380.0) 3 else 2).toFloat().coerceAtMost(146f)
    val panBy by rememberUpdatedState(onPan)
    Box(modifier.fillMaxSize().pointerInput(Unit) {
        detectDragGestures { change, amount ->
            change.consume()
            panBy(amount.y / density)
        }
    }) {
        for (island in layout.islands) key(island.tree) {
            val origin = island.center.offset() + Offset(-width / 2f, pan - 52f)
            IslandCard(
                island = island,
                pictures = pictures,
                modifier = Modifier.offset(origin.x.dp, origin.y.dp).size(width.dp, 140.dp),
                open = { open(island.tree) },
                onActions = { onTreeActions(island.tree) },
            )
        }
        if (layout.islands.isEmpty()) {
            Text("No open trees", Modifier.align(Alignment.Center), color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun IslandCard(
    island: Island,
    pictures: MapPictures,
    modifier: Modifier,
    open: () -> Unit,
    onActions: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = modifier.padding(horizontal = 4.dp),
        shape = RoundedCornerShape(18.dp),
        color = if (island.here) colors.primaryContainer else colors.surfaceContainerLow,
    ) {
        Column(
            Modifier.fillMaxSize()
                .combinedClickable(onClick = open, onLongClick = onActions)
                .semantics {
                    customActions = listOf(CustomAccessibilityAction("More actions") { onActions(); true })
                },
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(Modifier.fillMaxWidth().height(102.dp), contentAlignment = Alignment.Center) {
                Canvas(Modifier.fillMaxSize()) {
                    drawCircle(colors.outlineVariant, radius = 40.dp.toPx(), style = Stroke(1.dp.toPx()))
                    for (page in island.pages) {
                        drawLine(colors.outlineVariant, center, center + page.offset.offset() * density)
                    }
                }
                val picture = pictures.page(island.restingPage)
                if (picture == null) {
                    PageIcon(pictures, island.kind, island.iconSite, 38.dp)
                } else {
                    Image(
                        picture.asImageBitmap(), null,
                        Modifier.size(width = 48.dp, height = 62.dp).clip(RoundedCornerShape(8.dp)),
                        alignment = Alignment.TopCenter, contentScale = ContentScale.Crop,
                    )
                    PageIcon(pictures, island.kind, island.iconSite, 18.dp, Modifier.offset(19.dp, 25.dp))
                }
                for (page in island.pages) {
                    val position = Modifier.offset(page.offset.x.dp, page.offset.y.dp)
                    val dot = page.dot
                    if (dot != null) WaitingDot(dot, position)
                    else PageIcon(pictures, page.kind, page.iconSite, 14.dp, position)
                }
            }
            Text(
                island.title, Modifier.padding(horizontal = 6.dp),
                style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            Text(
                "${island.pageCount} ${if (island.pageCount == 1u) "page" else "pages"} · ${island.waitingCount} waiting",
                style = MaterialTheme.typography.labelSmall,
            )
        }
    }
}

@Composable
internal fun waitingColor() = if (LocalCanopyDarkTheme.current) Color(0xFFFFC56C) else Color(0xFFA26000)

@Composable
private fun WaitingDot(dot: MapDot, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    Box(
        modifier.size(9.dp).background(
            if (dot is MapDot.Queued) waitingColor() else colors.tertiary,
            CircleShape,
        ),
    )
}

@Composable
internal fun SiteIcon(pictures: MapPictures, site: String, size: Dp, modifier: Modifier = Modifier) {
    val icon = pictures.icon(site)
    if (icon == null) {
        SiteLetter(site, size, modifier)
    } else {
        val shape = RoundedCornerShape(6.dp)
        val iconFrame = modifier.size(size).clip(shape)
        val darkIcon = remember(icon) { icon.hasDarkForeground() }
        val backing = if (Appearance.siteIconNeedsLightBacking(LocalCanopyDarkTheme.current, darkIcon)) {
            iconFrame.background(Color.White).padding(2.dp)
        } else iconFrame
        Image(icon.asImageBitmap(), null, backing)
    }
}

private fun Bitmap.hasDarkForeground(): Boolean {
    val bitmap = if (config == Bitmap.Config.HARDWARE) copy(Bitmap.Config.ARGB_8888, false) ?: return false else this
    val stepX = maxOf(1, bitmap.width / 16)
    val stepY = maxOf(1, bitmap.height / 16)
    var dark = 0
    var light = 0
    for (y in 0 until bitmap.height step stepY) {
        for (x in 0 until bitmap.width step stepX) {
            val pixel = bitmap.getPixel(x, y)
            if (AndroidColor.alpha(pixel) < 128) continue
            if (ColorUtils.calculateLuminance(pixel) < 0.35) dark++ else light++
        }
    }
    return dark > light
}

internal fun MapPoint.offset() = Offset(x.toFloat(), y.toFloat())
