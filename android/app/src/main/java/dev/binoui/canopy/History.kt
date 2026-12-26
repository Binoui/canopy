package dev.binoui.canopy

import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.LibraryRow
import uniffi.canopy_android.Subject

internal const val HISTORY_PAGE = 50
private const val SAVED_SHOWN = 4

/** Trees that were closed, below the ones saved for later. */
@Composable
internal fun HistoryScreen(chrome: Chrome, data: PanelData.History?, query: String, search: (String) -> Unit, more: () -> Unit) {
    val colors = palette
    var allSaved by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().background(colors.bg), horizontalAlignment = Alignment.CenterHorizontally) {
        SearchField(
            query, search, "Search history", Modifier.column().padding(start = 14.dp, end = 14.dp, top = 12.dp).height(48.dp),
            clear = if (query.isEmpty()) null else ({ search("") }),
        )
        if (data == null) {
            Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
            return@Column
        }
        val saved = data.saved.sections.flatMap { it.rows }
        val closed = data.closed.sections
        if (saved.isEmpty() && closed.isEmpty()) {
            Text(
                if (query.isBlank()) "Closed trees appear here." else "Nothing matches “${query.trim()}”.",
                Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 48.dp), color = colors.muted, fontSize = 15.sp,
                textAlign = TextAlign.Center,
            )
            return@Column
        }
        fun LazyListScope.trees(section: String, rows: List<LibraryRow>, saved: Boolean) = items(rows, { "$section:${it.tree.id.rootUlid}" }) { row ->
            HistoryRow(row, chrome.browser.pictures, saved, { chrome.browser.send(BrowserInput.ShowActions(Subject.Tree(row.tree.id))) }) {
                chrome.browser.send(BrowserInput.OpenTree(row.tree.id, row.hit?.id))
            }
        }
        LazyColumn(
            Modifier.fillMaxSize(), contentPadding = PaddingValues(start = 8.dp, end = 8.dp, top = 4.dp, bottom = 20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (saved.isNotEmpty()) {
                val shown = if (allSaved || query.isNotBlank()) saved else saved.take(SAVED_SHOWN)
                item("saved") { HistoryHeading("Saved for later") }
                trees("saved", shown, true)
                if (shown.size < saved.size) item("all saved") {
                    TextButton(onClick = { allSaved = true }) { Text("Show ${saved.size - shown.size} more") }
                }
            }
            closed.forEach { section ->
                item("heading:${section.key}") { HistoryHeading(section.heading.orEmpty()) }
                trees(section.key, section.rows, false)
            }
            if (data.saved.more || data.closed.more) item("more") { TextButton(onClick = more) { Text("Show more") } }
        }
    }
}

private fun Modifier.column() = widthIn(max = 640.dp).fillMaxWidth()

@Composable
private fun HistoryHeading(text: String) = Text(
    text, Modifier.column().padding(start = 10.dp, end = 10.dp, top = 14.dp, bottom = 4.dp).semantics { heading() },
    color = palette.muted, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1,
)

@Composable
private fun HistoryRow(row: LibraryRow, pictures: MapPictures, saved: Boolean, actions: () -> Unit, open: () -> Unit) {
    val colors = palette
    Row(
        Modifier.column().clip(RoundedCornerShape(13.dp))
            .combinedClickable(role = Role.Button, onLongClickLabel = "More", onLongClick = actions, onClick = open)
            .heightIn(min = 54.dp).padding(horizontal = 10.dp, vertical = 7.dp),
        horizontalArrangement = Arrangement.spacedBy(13.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        SiteIcon(pictures, row.tree.site, 24.dp)
        Column(Modifier.weight(1f)) {
            Text(row.tree.name, color = colors.text, fontSize = 15.sp, lineHeight = 20.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val waiting = if (saved && row.waiting > 0u) "${row.waiting} waiting" else ""
            val details = listOf(pageCount(row.pages.toInt()), waiting, row.sites, if (saved) row.`when` else "")
            Text(
                details.filter(String::isNotBlank).joinToString(" · "), color = colors.muted, fontSize = 13.sp, lineHeight = 17.sp,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            row.openOn?.let { Text("Open on $it", color = colors.ink, fontSize = 13.sp, lineHeight = 17.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            row.hit?.let { hit ->
                Text(
                    "Has “${hit.displayName}”", color = colors.ink, fontSize = 13.sp, lineHeight = 17.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (!saved) Text(row.`when`, color = colors.muted, fontSize = 13.sp, maxLines = 1)
    }
}

/** Looks for something among what is listed below it. */
@Composable
internal fun SearchField(
    value: String,
    change: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    clearLabel: String = "Clear search",
    clear: (() -> Unit)?,
) {
    val colors = palette
    Row(
        modifier.background(colors.tile, CircleShape).padding(start = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Mark(Glyph.Search, 20.dp, colors.muted)
        BasicTextField(
            value = value,
            onValueChange = change,
            modifier = Modifier.weight(1f).semantics { contentDescription = label },
            textStyle = TextStyle(color = colors.text, fontSize = 15.sp),
            cursorBrush = SolidColor(colors.green),
            singleLine = true,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            decorationBox = { field ->
                if (value.isEmpty()) Text(label, color = colors.muted, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                field()
            },
        )
        if (clear != null) MarkButton(Glyph.Close, clearLabel, clear, area = BarButtonArea, size = 19.dp)
    }
}
