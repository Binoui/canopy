package dev.binoui.canopy

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** A menu that opens where it was asked for. */
@Composable
internal fun PopupMenu(
    open: Boolean,
    dismiss: () -> Unit,
    width: Dp = 226.dp,
    offset: DpOffset = DpOffset(26.dp, 4.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = palette
    DropdownMenu(
        expanded = open, onDismissRequest = dismiss, modifier = Modifier.width(width), offset = offset,
        shape = RoundedCornerShape(16.dp), containerColor = colors.menu, shadowElevation = 12.dp,
        border = BorderStroke(1.dp, colors.line), content = content,
    )
}

@Composable
internal fun MenuItem(
    glyph: Glyph,
    label: String,
    enabled: Boolean = true,
    end: @Composable RowScope.() -> Unit = {},
    click: () -> Unit,
) = MenuRow(label, Modifier.clickable(enabled = enabled, role = Role.Button, onClick = click), enabled, end) {
    Mark(glyph, 20.dp, palette.muted.copy(alpha = if (enabled) 1f else .38f))
}

/** An item that is on or off. */
@Composable
internal fun MenuSwitch(glyph: Glyph, label: String, on: Boolean, change: (Boolean) -> Unit) = MenuRow(
    label, Modifier.toggleable(on, role = Role.Switch, onValueChange = change), end = { Switch(checked = on, onCheckedChange = null) },
) { Mark(glyph, 20.dp, palette.muted) }

@Composable
internal fun MenuRow(
    label: String,
    modifier: Modifier,
    enabled: Boolean = true,
    end: @Composable RowScope.() -> Unit = {},
    start: @Composable () -> Unit,
) {
    Row(
        modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 16.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        start()
        Text(
            label, Modifier.weight(1f), color = palette.text.copy(alpha = if (enabled) 1f else .38f), fontSize = 15.sp,
            maxLines = 2, overflow = TextOverflow.Ellipsis,
        )
        end()
    }
}

@Composable
internal fun MenuLine() = HorizontalDivider(Modifier.padding(vertical = 6.dp), color = palette.line)

@Composable
internal fun MenuCaption(text: String) =
    Text(text, Modifier.padding(start = 16.dp, end = 16.dp, top = 6.dp, bottom = 6.dp), color = palette.muted, fontSize = 13.sp)

/** One of a few actions side by side at the top of a menu. */
@Composable
internal fun RowScope.QuickAction(glyph: Glyph, label: String, enabled: Boolean = true, on: Boolean = false, click: () -> Unit) {
    val colors = palette
    val ink = if (on) colors.ink else colors.text
    Column(
        Modifier.weight(1f).clip(RoundedCornerShape(14.dp)).clickable(enabled = enabled, role = Role.Button, onClick = click)
            .padding(vertical = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Mark(glyph, 22.dp, ink.copy(alpha = if (enabled) 1f else .38f))
        Text(
            label, color = ink.copy(alpha = if (enabled) 1f else .38f), fontSize = 13.sp, lineHeight = 17.sp,
            maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
    }
}
