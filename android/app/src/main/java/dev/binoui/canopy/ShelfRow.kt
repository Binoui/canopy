package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.Showing

@Composable
internal fun ShelfRow(chrome: Chrome, row: PaneItem.Pins, context: PaneContext, showing: Showing?) {
    val colors = palette
    val shape = RoundedCornerShape(11.dp)
    Row(Modifier.fillMaxWidth().height(row.height.dp).padding(horizontal = 4.dp), Arrangement.spacedBy(6.dp)) {
        for (pin in row.pins) {
            val label = context.title(pin)
            val action = context.action(pin, showing?.tree?.id, showing?.page, chrome.place(showing) == Place.Map, chrome.treeMap)
            val active = action != PinAction.Resume
            var open by remember(pin) { mutableStateOf(false) }
            Box(Modifier.weight(1f)) {
                Row(
                    Modifier.fillMaxWidth().height(46.dp).clip(shape).background(if (active) colors.active else colors.tile)
                        .then(if (active) Modifier.border(1.dp, colors.green.copy(alpha = .55f), shape) else Modifier)
                        .combinedClickable(
                            role = Role.Button, onClickLabel = action.label, onLongClickLabel = "Pin actions",
                            onLongClick = { open = true }, onClick = { chrome.openPin(pin) },
                        ).semantics { selected = active; contentDescription = label }.padding(horizontal = 7.dp),
                    horizontalArrangement = Arrangement.spacedBy(7.dp, Alignment.CenterHorizontally),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (pin is ShelfPin.Site) SiteIcon(chrome.browser.pictures, pin.label, 22.dp)
                    else {
                        Mark(if (pin is ShelfPin.Tree) Glyph.Branch else Glyph.Folder, 18.dp, if (active) colors.ink else colors.muted)
                        Text(
                            label, color = if (active) colors.ink else colors.text, fontSize = 13.sp,
                            fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                PopupMenu(open, { open = false }) {
                    MenuCaption(label)
                    MenuItem(Glyph.Forward, action.label) { open = false; chrome.openPin(pin) }
                    if (pin is ShelfPin.Site && !active) MenuItem(Glyph.Site, "Open saved address") {
                        open = false
                        chrome.openPin(pin, saved = true)
                    }
                    MenuItem(Glyph.Pin, "Unpin") { open = false; chrome.browser.shelf.remove(pin) }
                }
            }
        }
        repeat(row.columns - row.pins.size) { Spacer(Modifier.weight(1f)) }
    }
}

@Composable
internal fun ShelfAction(chrome: Chrome, pin: ShelfPin, dismiss: () -> Unit) {
    val shelf = chrome.browser.shelf
    val pinned = shelf.pins.any { it.key == pin.key }
    val kind = when (pin) {
        is ShelfPin.Site -> "site"
        is ShelfPin.Tree -> "tree"
        is ShelfPin.Session -> "session"
    }
    MenuItem(Glyph.Pin, if (pinned) "Unpin $kind" else "Pin $kind") {
        dismiss()
        if (pinned) shelf.remove(pin) else shelf.put(pin)
    }
}
