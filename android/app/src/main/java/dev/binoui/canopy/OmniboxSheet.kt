package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.OmniboxIcon
import uniffi.canopy_android.OmniboxRow

internal val addressKeyboard = KeyboardOptions(
    autoCorrectEnabled = false,
    keyboardType = KeyboardType.Uri,
    imeAction = ImeAction.Go,
)

internal fun omniboxQueryText(url: String, edited: Boolean, currentText: String): String =
    if (edited || url.isEmpty()) currentText else ""

@Composable
internal fun OmniboxRowItem(row: OmniboxRow, pictures: MapPictures, onClick: () -> Unit) {
    val colors = palette
    val on = row.isDefault
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(if (on) colors.active else Color.Transparent)
            .clickable(role = Role.Button, onClick = onClick).heightIn(min = 52.dp).padding(horizontal = 10.dp, vertical = 7.dp),
        horizontalArrangement = Arrangement.spacedBy(13.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        OmniboxIconView(row.icon, pictures, 28.dp)
        Column(Modifier.weight(1f)) {
            Text(
                row.title, color = if (on) colors.ink else colors.text, fontSize = 15.sp, lineHeight = 20.sp, maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            row.subtitle?.takeIf { it.isNotBlank() }?.let { subtitle ->
                Text(
                    subtitle, color = if (on) colors.ink else colors.muted, fontSize = 13.sp, lineHeight = 17.sp,
                    maxLines = if (row.icon is OmniboxIcon.Saved) 2 else 1, overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
internal fun OmniboxIconView(icon: OmniboxIcon, pictures: MapPictures, size: Dp) {
    @Composable
    fun Sign(glyph: Glyph, tint: Color = palette.muted) =
        Box(Modifier.size(size), contentAlignment = Alignment.Center) { Mark(glyph, size * .76f, tint) }
    when (icon) {
        is OmniboxIcon.Site -> Box(Modifier.size(size)) {
            SiteIcon(pictures, icon.site, size)
            if (icon.waiting) Box(
                Modifier.size(10.dp).align(Alignment.BottomEnd).background(palette.waiting, CircleShape)
                    .border(1.5.dp, palette.bg, CircleShape),
            )
        }
        is OmniboxIcon.Path -> Box(Modifier.size(size)) {
            val paired = size * .68f
            SiteIcon(pictures, icon.first, paired, Modifier.align(Alignment.TopStart))
            SiteIcon(pictures, icon.second, paired, Modifier.align(Alignment.BottomEnd))
        }
        OmniboxIcon.Note -> Sign(Glyph.Note, palette.ink)
        OmniboxIcon.Image -> Sign(Glyph.Image, palette.ink)
        OmniboxIcon.Web -> Sign(Glyph.Outward)
        OmniboxIcon.Search -> Sign(Glyph.Search)
        OmniboxIcon.Saved -> Sign(Glyph.File)
    }
}
