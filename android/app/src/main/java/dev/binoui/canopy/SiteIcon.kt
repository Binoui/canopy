package dev.binoui.canopy

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.net.URI
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.siteInitial

internal val PageBadge.isNative get() = kind != TabKind.WEB
internal val PageBadge.displayName get() = name.ifBlank { site }

internal fun pageCount(n: Int) = if (n == 1) "1 page" else "$n pages"

/** The site of [url] as the address bar shows it. */
internal fun shownHost(url: String): String {
    val address = runCatching { URI(url) }.getOrNull() ?: return url
    val host = address.host ?: return url
    return if (address.port < 0) host else "$host:${address.port}"
}

@Composable
internal fun PageIcon(pictures: MapPictures, page: PageBadge, size: Dp) = PageIcon(pictures, page.kind, page.site, size)

@Composable
internal fun TreeIcon(pictures: MapPictures, tree: TreeBadge, size: Dp) = PageIcon(pictures, tree.kind, tree.site, size)

@Composable
internal fun PageIcon(pictures: MapPictures, kind: TabKind, site: String, size: Dp, modifier: Modifier = Modifier) = when (kind) {
    TabKind.WEB -> SiteIcon(pictures, site, size, modifier)
    TabKind.NOTE -> Mark(Glyph.Note, size, palette.muted, modifier)
    TabKind.IMAGE -> Mark(Glyph.Image, size, palette.muted, modifier)
}

@Composable
internal fun SiteIcon(pictures: MapPictures, site: String, size: Dp, modifier: Modifier = Modifier) {
    val icon = pictures.icon(site)
    val frame = modifier.size(size).clip(RoundedCornerShape(size * .27f))
    if (icon == null) {
        SiteLetter(site, size, frame)
        return
    }
    val colors = palette
    val ink = remember(icon) { iconInk(icon.samples()) }
    val backing = if (colors.dark) Color.White else colors.text
    val backed = Appearance.siteIconNeedsBacking(colors.dark, ink)
    Image(icon.asImageBitmap(), null, if (backed) frame.background(backing).padding(2.dp) else frame)
}

@Composable
private fun SiteLetter(site: String, size: Dp, modifier: Modifier) {
    val colors = palette
    val initial = remember(site) { siteInitial(site) }
    val letterSize = with(LocalDensity.current) { (size * .6f).toSp() }
    Box(modifier.background(colors.hover), contentAlignment = Alignment.Center) {
        Text(initial, color = colors.muted, fontSize = letterSize, lineHeight = letterSize, fontWeight = FontWeight.Bold, maxLines = 1)
    }
}

/** What an icon is drawn in: [DARK] is lost on the dark theme and [WHITE] on the light one. */
internal enum class IconInk { DARK, WHITE, OTHER }

internal fun iconInk(pixels: List<Color>): IconInk {
    val drawn = pixels.filter { it.alpha >= .5f }
    return when {
        drawn.count { it.luminance() < .35f } * 2 > drawn.size -> IconInk.DARK
        drawn.isNotEmpty() && drawn.all { minOf(it.red, it.green, it.blue) > .8f } -> IconInk.WHITE
        else -> IconInk.OTHER
    }
}

/** About 16 by 16 of the icon's pixels. */
private fun Bitmap.samples(): List<Color> {
    val bitmap = if (config == Bitmap.Config.HARDWARE) copy(Bitmap.Config.ARGB_8888, false) ?: return emptyList() else this
    val stepX = maxOf(1, bitmap.width / 16)
    val stepY = maxOf(1, bitmap.height / 16)
    return (0 until bitmap.height step stepY).flatMap { y ->
        (0 until bitmap.width step stepX).map { x -> Color(bitmap.getPixel(x, y)) }
    }
}
