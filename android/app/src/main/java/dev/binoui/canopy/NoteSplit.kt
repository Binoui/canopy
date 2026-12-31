package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.PageId
import uniffi.canopy_android.TreeId

internal enum class Side { Page, Note }
internal data class NoteSplit(val page: PageId, val focus: Side)
internal data class OpenNote(val page: PageBadge, val tree: TreeId)

@Composable
internal fun SplitButton(chrome: Chrome) {
    val pane by chrome.browser.pane.collectAsState()
    val notes = pane?.full?.notes.orEmpty()
    if (notes.isEmpty()) return
    var open by remember { mutableStateOf(false) }
    Box {
        MarkButton(Glyph.Column, "Open note beside page", {
            if (notes.size == 1) chrome.openBeside(notes.first().page.id) else open = true
        }, area = BarButtonArea, size = 20.dp)
        PopupMenu(open, { open = false }) {
            MenuCaption("Open beside page")
            notes.forEach { note ->
                MenuItem(Glyph.Note, note.page.displayName) {
                    open = false
                    chrome.openBeside(note.page.id)
                }
            }
        }
    }
}

internal fun Modifier.focusSideOnTouch(chrome: Chrome, side: Side): Modifier = pointerInput(chrome, side) {
    awaitEachGesture {
        awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
        chrome.focusSide(side)
    }
}

@Composable
internal fun Modifier.activeHeader(active: Boolean): Modifier {
    if (!active) return this
    val green = palette.green
    return drawWithContent {
        drawContent()
        val y = size.height - 2.dp.toPx()
        drawLine(green, Offset(12.dp.toPx(), y), Offset(size.width - 12.dp.toPx(), y), 2.dp.toPx())
    }
}

@Composable
internal fun RowScope.NoteBeside(chrome: Chrome, note: OpenNote, revision: ULong) {
    val colors = palette
    val active = chrome.split?.focus == Side.Note
    Column(Modifier.weight(.85f).fillMaxHeight().padding(end = 10.dp, bottom = 10.dp).focusSideOnTouch(chrome, Side.Note)) {
        Row(
            Modifier.fillMaxWidth().height(TopBarHeight).activeHeader(active),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier.weight(1f).fillMaxHeight().clickable(role = Role.Tab) { chrome.focusSide(Side.Note) }
                    .semantics { selected = active }.padding(horizontal = 10.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Mark(Glyph.Note, 18.dp, colors.muted)
                Text(note.page.displayName, color = colors.text, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            MarkButton(Glyph.Close, "Close split", chrome::closeSplit, area = BarButtonArea, size = 19.dp)
        }
        Box(Modifier.fillMaxSize().clip(RoundedCornerShape(14.dp)).background(colors.bg)) {
            key(note.page.id) { NoteTab(chrome, note.page.id, note.tree, revision) }
        }
    }
}
