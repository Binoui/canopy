package dev.binoui.canopy

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status
import uniffi.canopy_android.ViewAct
import uniffi.canopy_android.siteIdentity

internal val TopBarHeight = 50.dp
internal val BottomBarHeight = 60.dp
internal val BarButtonArea = DpSize(46.dp, 48.dp)

/** The strip above whatever stands beside the pane, with a way to bring a docked pane back. */
@Composable
internal fun TopBar(chrome: Chrome, modifier: Modifier = Modifier, content: @Composable RowScope.() -> Unit) {
    val colors = palette
    Row(
        modifier.fillMaxWidth().height(TopBarHeight).background(colors.chrome).padding(horizontal = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (chrome.docked && chrome.paneHidden) {
            MarkButton(Glyph.Column, "Show tabs and sessions", { chrome.paneHidden = false }, area = BarButtonArea, size = 21.dp)
        }
        content()
    }
}

@Composable
internal fun RowScope.BarTitle(title: String, detail: String? = null) = LimitText(if (detail == null) 2f else 1.4f) {
    Column(Modifier.weight(1f).padding(horizontal = 4.dp)) {
        Text(
            title, Modifier.semantics { heading() }, color = palette.text, fontSize = 17.sp, lineHeight = 21.sp,
            fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
        if (detail != null) Text(detail, color = palette.muted, fontSize = 12.5.sp, lineHeight = 16.sp, maxLines = 1)
    }
}

/** The title of a screen that closes back to the page. */
@Composable
internal fun TitleBar(chrome: Chrome, title: String, glyph: Glyph, label: String, close: (() -> Unit)?) = TopBar(chrome) {
    if (close == null) Box(Modifier.size(10.dp, 1.dp)) else MarkButton(glyph, label, close, area = BarButtonArea)
    BarTitle(title)
}

@Composable
internal fun PageToolbar(chrome: Chrome, showing: Showing, progress: Int, modifier: Modifier = Modifier) {
    val colors = palette
    val native = showing.page?.takeIf { it.isNative }
    val url = activePageUrl(showing)
    val identity = remember(url) { siteIdentity(url) }
    val loading = showing.status is Status.Loading || progress in 1..99
    Box(modifier) {
        TopBar(chrome) {
            MarkButton(Glyph.Back, "Back", { chrome.back(system = false) }, area = BarButtonArea)
            if (chrome.docked && native == null) {
                if (loading) MarkButton(Glyph.Close, "Stop", { chrome.act(ViewAct.Stop) }, area = BarButtonArea, size = 20.dp)
                else MarkButton(Glyph.Reload, "Reload", { chrome.act(ViewAct.Reload) }, area = BarButtonArea, size = 20.dp)
            }
            val address = Modifier.weight(1f).fillMaxHeight()
            Row(
                if (native != null) address.padding(horizontal = 4.dp)
                else if (chrome.split?.focus == Side.Note) address.clickable(onClickLabel = "Focus page", role = Role.Tab) {
                    chrome.focusSide(Side.Page)
                }.padding(horizontal = 4.dp)
                else address.clickable(onClickLabel = "Edit address", role = Role.Button) { chrome.begin(StartRequest(StartMode.Edit)) }
                    .padding(horizontal = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (native != null) PageIcon(chrome.browser.pictures, native, 20.dp)
                else {
                    val secure = showing.status == Status.Ready && showing.document != null && identity?.https == true
                    Mark(if (secure) Glyph.Lock else Glyph.Site, 16.dp, colors.muted, Modifier.semantics {
                        contentDescription = if (secure) "HTTPS" else "Site"
                    })
                }
                Text(
                    native?.displayName ?: shownHost(url, identity), color = colors.text, fontSize = 15.sp,
                    maxLines = 1, overflow = if (native == null) TextOverflow.StartEllipsis else TextOverflow.Ellipsis,
                )
            }
            showing.next?.let { next ->
                Row(
                    Modifier.widthIn(min = 48.dp).height(48.dp).clickable(role = Role.Button) { chrome.sheet = ChromeSheet.Queue }
                        .semantics { contentDescription = "Waiting pages, ${next.waiting}" }.padding(horizontal = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    PageIcon(chrome.browser.pictures, next.page, 19.dp)
                    Text(next.waiting.toString(), color = colors.waiting, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                }
            }
            if (chrome.splitRoom && native == null && chrome.split == null) SplitButton(chrome)
            if (chrome.docked && (chrome.split == null || chrome.paneHidden)) MarkButton(Glyph.Plus, "New page", chrome::toggleStart, area = BarButtonArea, size = 24.dp)
            MarkButton(Glyph.More, "Page menu", { chrome.sheet = ChromeSheet.PageMenu }, area = BarButtonArea)
        }
        val line = Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(2.dp)
        if (progress in 1..99) LinearProgressIndicator({ progress / 100f }, line, colors.green, Color.Transparent, StrokeCap.Butt, 0.dp) {}
        else if (loading && native == null) LinearProgressIndicator(line, colors.green, Color.Transparent, StrokeCap.Butt, 0.dp)
    }
}

@Composable
internal fun BottomBar(chrome: Chrome, place: Place, count: Int, canMap: Boolean, modifier: Modifier = Modifier) {
    val colors = palette
    Row(modifier.fillMaxWidth().height(BottomBarHeight).background(colors.chrome)) {
        BarButton("Tabs and sessions, $count open", false, { chrome.openPane() }) { PaneMark(count, it) }
        val starting = chrome.start?.let { it.mode != StartMode.Edit } == true
        BarButton(if (starting) "Cancel new page" else "New page", starting, chrome::toggleStart) { Mark(Glyph.Plus, 29.dp, it) }
        val mapped = place == Place.Map
        BarButton(if (mapped) "Return to page" else "Map", mapped, chrome::toggleMap, enabled = canMap) { Mark(Glyph.Forest, 26.dp, it) }
    }
}

@Composable
private fun RowScope.BarButton(label: String, on: Boolean, click: () -> Unit, enabled: Boolean = true, mark: @Composable (Color) -> Unit) {
    val colors = palette
    val touch = remember { MutableInteractionSource() }
    val ink = if (on) colors.ink else colors.text
    Box(
        Modifier.weight(1f).fillMaxHeight().clickable(touch, indication = null, enabled = enabled, role = Role.Button, onClick = click)
            .semantics {
                contentDescription = label
                selected = on
            },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier.size(72.dp, 46.dp).clip(CircleShape).background(if (on) colors.active else Color.Transparent).indication(touch, ripple()),
            contentAlignment = Alignment.Center,
        ) { mark(if (enabled) ink else ink.copy(alpha = .38f)) }
    }
}

/** A window with its pane, and how many pages are open. */
@Composable
private fun PaneMark(count: Int, ink: Color) {
    Box(Modifier.size(34.dp, 26.dp), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            drawRoundRect(ink, Offset(2.dp.toPx(), 2.dp.toPx()), Size(30.dp.toPx(), 22.dp.toPx()), CornerRadius(6.dp.toPx()), Stroke(1.9.dp.toPx()))
            drawLine(ink, Offset(10.5.dp.toPx(), 2.dp.toPx()), Offset(10.5.dp.toPx(), 24.dp.toPx()), 1.9.dp.toPx())
        }
        // Drawn into the mark, so it keeps its size when text grows.
        val size = with(LocalDensity.current) { (if (count > 99) 8.5.dp else 11.dp).toSp() }
        Text(
            if (count > 99) "99+" else count.toString(), Modifier.offset(x = 4.dp), color = ink, fontSize = size, lineHeight = size,
            fontWeight = FontWeight.Bold, maxLines = 1, softWrap = false,
        )
    }
}
