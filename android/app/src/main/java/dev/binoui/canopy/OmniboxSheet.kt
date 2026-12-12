package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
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
internal fun OmniboxRowItem(
    row: OmniboxRow,
    pictures: MapPictures,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val container = if (row.isDefault) colors.primaryContainer else colors.surfaceContainerLow
    val content = if (row.isDefault) colors.onPrimaryContainer else colors.onSurface
    val subtitleColor = if (row.isDefault) content.copy(alpha = 0.8f) else colors.onSurfaceVariant

    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
        color = container,
        contentColor = content,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OmniboxIconView(row.icon, pictures, 32.dp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    row.title,
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                row.subtitle?.takeIf { it.isNotBlank() }?.let { subtitle ->
                    Text(
                        subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = subtitleColor,
                        maxLines = if (row.icon is OmniboxIcon.Saved) 2 else 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
internal fun OmniboxIconView(
    icon: OmniboxIcon,
    pictures: MapPictures,
    size: Dp,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    when (icon) {
        is OmniboxIcon.Site -> Box(modifier.size(size)) {
            SiteIcon(pictures, icon.site, size)
            if (icon.waiting) {
                Box(
                    Modifier
                        .size(10.dp)
                        .align(Alignment.BottomEnd)
                        .clip(CircleShape)
                        .background(colors.primary)
                        .border(1.5.dp, colors.surface, CircleShape),
                )
            }
        }
        is OmniboxIcon.Path -> Box(modifier.size(size)) {
            val paired = size * 0.68f
            SiteIcon(pictures, icon.first, paired, Modifier.align(Alignment.TopStart))
            SiteIcon(pictures, icon.second, paired, Modifier.align(Alignment.BottomEnd))
        }
        OmniboxIcon.Web -> Surface(
            modifier.size(size),
            color = colors.surfaceContainerHigh,
            contentColor = colors.primary,
            shape = RoundedCornerShape(9.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text("↗", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
            }
        }
        OmniboxIcon.Search -> Surface(
            modifier.size(size),
            color = colors.surfaceContainerHigh,
            contentColor = colors.primary,
            shape = RoundedCornerShape(9.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text("⌕", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
            }
        }
        OmniboxIcon.Saved -> Surface(
            modifier.size(size),
            color = colors.surfaceContainerHigh,
            contentColor = colors.primary,
            shape = RoundedCornerShape(9.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text("¶", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
            }
        }
    }
}
