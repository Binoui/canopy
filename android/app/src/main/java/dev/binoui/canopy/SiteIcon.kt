package dev.binoui.canopy

import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import android.net.Uri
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
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.graphics.ColorUtils
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.siteInitial

internal val PageBadge.isNative get() = kind != TabKind.WEB
internal val PageBadge.displayName get() = name.ifBlank { site }

internal fun pageCount(n: Int) = if (n == 1) "1 page" else "$n pages"

/** The site of [url] as the address bar shows it. */
internal fun shownHost(url: String): String = Uri.parse(url).host?.removePrefix("www.") ?: url

@Composable
internal fun PageIcon(pictures: MapPictures, page: PageBadge, size: Dp) = PageIcon(pictures, page.kind, page.site, size)

@Composable
internal fun TreeIcon(pictures: MapPictures, tree: TreeBadge, size: Dp) = PageIcon(pictures, tree.kind, tree.site, size)

@Composable
internal fun PageIcon(pictures: MapPictures, kind: TabKind, site: String, size: Dp, modifier: Modifier = Modifier) = when (kind) {
    TabKind.WEB -> SiteIcon(pictures, site, size, modifier)
    TabKind.NOTE -> Mark(Glyph.Note, size, palette.ink, modifier)
    TabKind.IMAGE -> Mark(Glyph.Image, size, palette.ink, modifier)
}

@Composable
internal fun SiteIcon(pictures: MapPictures, site: String, size: Dp, modifier: Modifier = Modifier) {
    val icon = pictures.icon(site)
    val frame = modifier.size(size).clip(RoundedCornerShape(size * .27f))
    if (icon == null) {
        SiteLetter(site, size, frame)
        return
    }
    val darkIcon = remember(icon) { icon.hasDarkForeground() }
    val backed = Appearance.siteIconNeedsLightBacking(palette.dark, darkIcon)
    Image(icon.asImageBitmap(), null, if (backed) frame.background(Color.White).padding(2.dp) else frame)
}

@Composable
private fun SiteLetter(site: String, size: Dp, modifier: Modifier) {
    val colors = palette
    val initial = remember(site) { siteInitial(site) }
    val letterSize = with(LocalDensity.current) { (size * .6f).toSp() }
    Box(modifier.background(colors.hover), contentAlignment = Alignment.Center) {
        Text(initial, color = colors.ink, fontSize = letterSize, lineHeight = letterSize, fontWeight = FontWeight.Bold, maxLines = 1)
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
