package dev.binoui.canopy

import android.view.View
import android.widget.FrameLayout
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.SnackbarData
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.delay
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.Frame
import uniffi.canopy_android.PageId
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status
import uniffi.canopy_android.Subject
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.ThemeMode
import uniffi.canopy_android.ViewAct

@Composable
internal fun CanopyScreen(
    browser: BrowserController,
    pages: PullToRefreshFrameLayout,
    popups: FrameLayout,
    applyTheme: (ThemeMode, Boolean) -> Unit,
    pinch: (PinchZoom?) -> Unit,
) {
    val frame by browser.frame.collectAsState()
    val chosen = frame?.theme
    val theme = chosen ?: ThemeMode.SYSTEM
    val dark = Appearance.dark(theme, isSystemInDarkTheme())
    LaunchedEffect(chosen, dark) { if (chosen != null) applyTheme(chosen, dark) }
    CanopyTheme(dark) {
        Surface(Modifier.fillMaxSize(), color = palette.chrome, contentColor = palette.text) {
            val chrome = rememberChrome(browser)
            Shell(chrome, frame, theme, pages, popups)
            PinchToMap(chrome, pinch)
        }
    }
}

/** [value], or what it was before it became null. */
@Composable
private fun <T : Any> lasting(value: T?): T? {
    var last by remember { mutableStateOf(value) }
    SideEffect { if (value != null) last = value }
    return value ?: last
}

/** The pane, what stands beside it, and whatever lies over both. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Shell(chrome: Chrome, frame: Frame?, theme: ThemeMode, pages: PullToRefreshFrameLayout, popups: FrameLayout) {
    val browser = chrome.browser
    val panel by browser.panel.collectAsState()
    val engine by browser.engine.collectAsState()
    val logins by browser.passwords.surfaces.collectAsState()
    val showing = frame?.showing
    val place = chrome.place(showing)
    var historyQuery by rememberSaveable { mutableStateOf("") }
    var historyLimit by rememberSaveable { mutableIntStateOf(HISTORY_PAGE) }
    val wanted: Panel? = when (val sheet = chrome.sheet) {
        is ChromeSheet.SavedText -> Panel.SavedText(sheet.page, sheet.capture)
        is ChromeSheet.Bookmarks -> Panel.Bookmarks(chrome.bookmarksQuery)
        ChromeSheet.Downloads -> Panel.Downloads
        ChromeSheet.Queue -> Panel.Queue
        else -> when {
            frame == null -> null
            place == Place.History -> Panel.History(historyQuery, historyLimit)
            place == Place.NewPage -> Panel.Start
            else -> null
        }
    }
    LaunchedEffect(wanted, frame?.revision) { if (wanted != null) browser.readPanel(wanted) else browser.clearPanel() }
    Effects(chrome, frame)
    BackRules(chrome, place, engine)

    BoxWithConstraints(Modifier.fillMaxSize()) {
        // Android's display size setting changes how much fits in a window without resizing it, which
        // the box itself does not notice.
        val room = with(LocalDensity.current) { DpSize(constraints.maxWidth.toDp(), constraints.maxHeight.toDp()) }
        val docked = room.width >= 720.dp && room.height >= 480.dp
        remember(docked) {
            chrome.docked = docked
            if (docked) chrome.slide.reset()
        }
        // A camera at the side of the window takes nothing from what is in the pane.
        val camera = WindowInsets.systemBars.union(WindowInsets.displayCutout).asPaddingValues().calculateStartPadding(LocalLayoutDirection.current)
        val wide = if (docked) 280.dp + camera else minOf(room.width - 50.dp, 332.dp + camera)
        val edge = WindowInsets.safeDrawing.asPaddingValues().calculateEndPadding(LocalLayoutDirection.current)
        val available = room.width - edge - if (docked && !chrome.paneHidden) wide else camera
        val splitRoom = docked && available >= 660.dp
        SideEffect { chrome.splitRoom = splitRoom }
        val pane by browser.pane.collectAsState()
        val split = chrome.split
        val note = pane?.full?.notes?.find { it.page.id == split?.page }
        val paired = splitRoom && note != null && showing?.page?.isNative != true
        LaunchedEffect(split?.page, paired, pane == null) {
            if (split != null && !paired && pane != null) chrome.closeSplit()
        }
        PaneHost(
            chrome.slide, wide, docked, chrome.paneHidden, chrome::closePane,
            pane = { SidePane(chrome, showing, docked, short = room.height < 480.dp) },
        ) {
            val sides = if (docked && !chrome.paneHidden) WindowInsetsSides.End else WindowInsetsSides.Horizontal
            // What is typed in the pane has nothing to do with the page.
            val insets = if (chrome.slide.visible) WindowInsets.systemBars.union(WindowInsets.displayCutout) else WindowInsets.safeDrawing
            Row(Modifier.fillMaxSize().background(palette.chrome).windowInsetsPadding(insets.only(sides + WindowInsetsSides.Vertical))) {
                Column(Modifier.weight(1f).fillMaxHeight()) {
                    Box(Modifier.activeHeader(paired && split?.focus == Side.Page)) {
                        Header(chrome, place, showing, engine.progress)
                    }
                    val density = LocalDensity.current.density
                    Box(
                        Modifier.weight(1f).fillMaxWidth().padding(horizontal = 10.dp).padding(bottom = if (docked) 10.dp else 0.dp)
                            .clip(RoundedCornerShape(14.dp)).background(palette.bg)
                            .onGloballyPositioned { chrome.pageBounds = it.boundsInWindow() }
                            .focusSideOnTouch(chrome, Side.Page)
                            .onSizeChanged { chrome.mapRoom = MapRoom(it.width.toFloat(), it.height.toFloat(), density) },
                    ) {
                        Page(chrome, frame, place, pages)
                        when (place) {
                            Place.Page, Place.Map -> Unit
                            Place.History -> HistoryScreen(chrome, lasting(panel as? PanelData.History), historyQuery, {
                                historyQuery = it
                                historyLimit = HISTORY_PAGE
                            }) { historyLimit += HISTORY_PAGE }
                            Place.NewPage -> if (frame == null) Starting(browser)
                            else NewPage(chrome, lasting((panel as? PanelData.Start)?.data), showing, frame.revision)
                        }
                    }
                    val reading = place == Place.Page && !chrome.moving
                    val find = engine.find
                    if (reading && find != null) FindBar(
                        state = find,
                        onQueryChange = browser::find,
                        onPrevious = { browser.findNext(false) },
                        onNext = { browser.findNext(true) },
                        onClose = browser::stopFind,
                    )
                    if (reading && engine.popup == null) {
                        val handedOffSave by browser.passwords.handedOffSave.collectAsState()
                        AutofillBar(
                            surfaceState = engine.activeSurfaceId?.let { logins[it] },
                            handedOffSave = handedOffSave,
                            onPickLogin = browser.passwords::pickLogin,
                            onAnswerSave = browser.passwords::answerSave,
                        )
                    }
                    if (!docked && (chrome.slide.visible || !WindowInsets.isImeVisible)) {
                        val motion = chrome.motion
                        val heading by remember(place) {
                            derivedStateOf { if (!chrome.moving) place else if (motion.position > .5f) Place.Map else Place.Page }
                        }
                        val free = !chrome.slide.visible && idle(chrome, engine) && (place == Place.Page || place == Place.Map)
                        val gestures = rememberUpdatedState(chrome.zooms(free))
                        BottomBar(
                            chrome, heading, frame?.openTabs?.toInt() ?: 0, canMap = showing?.tree != null,
                            Modifier.dragZoom { gestures.value }.slidesPane(chrome.slide, with(LocalDensity.current) { wide.toPx() }, true),
                        )
                    }
                }
                if (paired && frame != null) NoteBeside(chrome, note, frame.revision)
            }
        }
        Snacks(chrome, docked, wide, overKit = paired || place == Place.Page && showing?.page?.isNative == true)
    }
    engine.popup?.let { popup ->
        Box(Modifier.fillMaxSize().background(palette.chrome).safeDrawingPadding()) {
            PopupOverlayChrome(
                popup = popup,
                layer = popups,
                loginState = logins[popup.surfaceId],
                onPickLogin = browser.passwords::pickLogin,
                onAnswerSave = browser.passwords::answerSave,
                onClose = browser::closePopup,
                onRetry = browser::retryPopup,
            )
        }
    }
    ChromeSheets(chrome, frame, panel, theme)
    engine.prompt?.let { prompt -> SitePermissionDialog(prompt) { allow -> browser.answerPrompt(prompt.id, allow) } }
    engine.dialog?.let { dialog -> WebDialogModal(dialog) { answer -> browser.answerDialog(dialog.id, answer) } }
}

/** Whether nothing lies over the page or asks something about it. */
private fun idle(chrome: Chrome, engine: EngineChrome): Boolean = chrome.sheet == null && engine.popup == null &&
    engine.prompt == null && engine.dialog == null && engine.find == null

/** What keeps the screen in step with the browser. */
@Composable
private fun Effects(chrome: Chrome, frame: Frame?) {
    val browser = chrome.browser
    val pane = chrome.pane
    val showing = frame?.showing
    val error by browser.error.collectAsState()
    val passwords by browser.passwords.state.collectAsState()
    LaunchedEffect(frame?.revision, showing?.here, pane.finding) { if (frame != null) browser.readPane(pane.finding.orEmpty()) }
    LaunchedEffect(frame?.revision, showing?.here) { if (showing?.tree != null) browser.readMap() }
    LaunchedEffect(showing) { chrome.bindPin(showing) }
    LaunchedEffect(showing?.tree?.id) {
        if (chrome.treeMap != showing?.tree?.id) chrome.treeMap = null
        chrome.mapView = null
        if (showing?.tree == null && !chrome.moving) chrome.level = ZoomLevel.Page
    }
    LaunchedEffect(chrome.slide.open) {
        if (chrome.slide.open) return@LaunchedEffect
        chrome.leaves = false
        pane.menu = null
        pane.stopTyping()
    }
    LaunchedEffect(error) {
        val message = error
        if (message == null || frame == null) return@LaunchedEffect
        chrome.opening = null
        chrome.snackbar.showSnackbar(message)
        browser.clearError()
    }
    LaunchedEffect(browser) { browser.notices.collect(chrome::say) }
    LaunchedEffect(passwords.error, chrome.sheet) {
        val message = passwords.error ?: return@LaunchedEffect
        if (chrome.sheet !is ChromeSheet.Passwords) {
            chrome.snackbar.currentSnackbarData?.dismiss()
            chrome.snackbar.showSnackbar(message)
            browser.passwords.clearError()
        }
    }
    LaunchedEffect(chrome.opening, showing) {
        val opening = chrome.opening ?: return@LaunchedEffect
        when {
            showing?.page?.id == opening.target && showing.status == Status.Ready ->
                browser.whenPageDrawn { if (chrome.opening == opening) chrome.opening = null }
            showing != opening.from && showing?.status is Status.Failed -> chrome.opening = null
        }
    }
}

@Composable
private fun BackRules(chrome: Chrome, place: Place, engine: EngineChrome) {
    val browser = chrome.browser
    val popup = engine.popup
    val action = decideBack(
        place = place,
        sheetOpen = chrome.sheet != null,
        popup = if (popup == null) PopupBack.None else if (popup.canGoBack) PopupBack.History else PopupBack.Close,
        moving = chrome.moving,
        paneTyping = chrome.pane.typing,
        paneOpen = chrome.slide.open,
        paneLeaves = chrome.leaves,
        starting = chrome.start != null,
        findOpen = engine.find != null,
        split = chrome.split != null,
    )
    BackHandler(enabled = action != BackAction.Leave) {
        when (action) {
            BackAction.DismissSheet -> when (chrome.sheet) {
                ChromeSheet.Sync -> chrome.sheet = ChromeSheet.Settings
                is ChromeSheet.Bookmarks -> chrome.closeBookmarks()
                else -> chrome.sheet = null
            }
            BackAction.PopupBack -> browser.popupBack()
            BackAction.ClosePopup -> browser.closePopup()
            BackAction.StopTyping -> chrome.pane.stopTyping()
            BackAction.ClosePane -> chrome.closePane()
            BackAction.CancelStart -> chrome.cancelStart()
            BackAction.CloseFind -> browser.stopFind()
            BackAction.CloseHistory -> chrome.history = false
            BackAction.ZoomToPage -> chrome.goTo(ZoomLevel.Page)
            BackAction.CloseSplit -> chrome.closeSplit()
            BackAction.PageBack -> chrome.back(system = true)
            BackAction.Wait, BackAction.Leave -> Unit
        }
    }
}

@Composable
private fun Header(chrome: Chrome, place: Place, showing: Showing?, progress: Int) {
    val start = chrome.start
    when (place) {
        Place.History -> TitleBar(chrome, "History", Glyph.Back, "Back") { chrome.history = false }
        Place.NewPage -> TitleBar(
            chrome,
            when (start?.mode) {
                StartMode.Edit -> "Address"
                StartMode.Session -> "New session"
                else -> "New page"
            },
            Glyph.Close, "Cancel",
            // With nothing open there is nothing to go back to.
            close = if (showing == null && start?.mode != StartMode.Session) null else chrome::cancelStart,
        )
        Place.Page, Place.Map -> Box {
            val motion = chrome.motion
            val moving = chrome.moving
            if (showing != null && (moving || place == Place.Page)) {
                PageToolbar(chrome, showing, progress, if (moving) Modifier.barZoom(motion, ZoomLevel.Page) else Modifier)
            }
            if (moving || place == Place.Map) {
                MapHeader(chrome, showing, if (moving) Modifier.barZoom(motion, ZoomLevel.Map) else Modifier)
            }
        }
    }
}

/** The page being read, the map it is on, and the way from one to the other. */
@Composable
private fun BoxScope.Page(chrome: Chrome, frame: Frame?, place: Place, pages: PullToRefreshFrameLayout) {
    val browser = chrome.browser
    val showing = frame?.showing
    val native = showing?.page?.takeIf { it.isNative }
    val scene = chrome.motion.scene
    val reading = place == Place.Page && scene == null
    val pull = pullToRefresh(chrome, showing, pages, enabled = reading && native == null)
    val covered = chrome.slide.open
    // It keeps its size in every place, so that coming back to a page does not lay it out again.
    AndroidView(
        factory = { pages },
        modifier = Modifier.fillMaxSize(),
        update = {
            it.visibility = if (reading && native == null && chrome.opening == null) View.VISIBLE else View.INVISIBLE
            it.importantForAccessibility =
                if (covered) View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS else View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
        },
    )
    if (reading && native != null && chrome.opening == null) key(native.id) {
        when (native.kind) {
            TabKind.NOTE -> showing.tree?.let { NoteTab(chrome, native.id, it.id, frame.revision) }
            TabKind.IMAGE -> ImageViewer(browser, native, frame.revision)
            TabKind.WEB -> Unit
        }
    }
    if (place == Place.Map || scene != null) {
        val map by browser.map.collectAsState()
        val room = chrome.mapRoom
        val placement = remember(map, room, showing?.tree?.id, chrome.treeMap) {
            map?.takeIf { it.tree == showing?.tree?.id }?.let { map -> room?.let { MapPlacement(map.scoped(chrome.treeMap), it) } }
        }
        MapScreen(chrome, placement) { browser.send(BrowserInput.ShowActions(Subject.Page(it.visit))) }
    }
    if (scene != null) PageZoom(chrome.motion, scene)
    val opening = chrome.opening
    val failed = showing?.status as? Status.Failed
    when {
        !reading -> Unit
        opening != null -> key(opening.target) { Opening(browser.pictures, opening.target) }
        failed != null -> LoadErrorOverlay(failed.failure) { browser.send(BrowserInput.Retry(showing.view, failed.failure.url)) }
    }
    if (reading && pull > .02f) Box(
        Modifier.align(Alignment.TopCenter).padding(top = (12f + pull.coerceAtMost(1.2f) * 32f).dp).size(40.dp)
            .shadow(6.dp, CircleShape).background(palette.menu, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        CircularProgressIndicator({ pull.coerceIn(0f, 1f) }, Modifier.size(22.dp), strokeWidth = 2.5.dp)
    }
}

/** Stands in for [page] with what it looked like last time, until it is there. */
@Composable
private fun Opening(pictures: MapPictures, page: PageId) {
    val picture = pictures.page(page)
    var late by remember { mutableStateOf(false) }
    LaunchedEffect(picture == null) {
        delay(if (picture == null) 200 else 900)
        late = true
    }
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        if (picture != null) Image(
            picture.asImageBitmap(), null, Modifier.fillMaxSize(), Alignment.TopStart, ContentScale.FillWidth,
        )
        if (late) CircularProgressIndicator()
    }
}

/** Reloads the page when it is pulled down. Returns how far it is pulled. */
@Composable
private fun pullToRefresh(chrome: Chrome, showing: Showing?, pages: PullToRefreshFrameLayout, enabled: Boolean): Float {
    val browser = chrome.browser
    val engine by browser.engine.collectAsState()
    var progress by remember { mutableFloatStateOf(0f) }
    val ready = rememberUpdatedState(
        enabled && showing != null && chrome.opening == null && chrome.sheet == null && !chrome.slide.visible &&
            engine.popup == null && engine.prompt == null && engine.dialog == null,
    )
    val refresh = rememberUpdatedState {
        val failed = showing?.status as? Status.Failed
        if (failed == null) chrome.act(ViewAct.Reload) else browser.send(BrowserInput.Retry(showing.view, failed.failure.url))
    }
    DisposableEffect(pages) {
        pages.pullEnabled = { ready.value }
        pages.canPull = browser::pageAtScrollTop
        pages.onPullProgress = { progress = it }
        pages.onRefresh = { refresh.value() }
        onDispose {
            pages.pullEnabled = { false }
            pages.canPull = { false }
            pages.onPullProgress = {}
            pages.onRefresh = {}
        }
    }
    return progress
}

/** Lets two fingers on the page go out to the map. */
@Composable
private fun PinchToMap(chrome: Chrome, pinch: (PinchZoom?) -> Unit) {
    val browser = chrome.browser
    val frame by browser.frame.collectAsState()
    val engine by browser.engine.collectAsState()
    val showing = frame?.showing
    val free = chrome.place(showing) == Place.Page && showing?.page?.isNative == false && !chrome.slide.visible && idle(chrome, engine)
    val gestures = rememberUpdatedState(chrome.zooms(free))
    val slop = rememberUpdatedState(LocalViewConfiguration.current.touchSlop)
    DisposableEffect(browser) {
        pinch(PinchZoom({ gestures.value }, browser::pageAtMinimumScale, { chrome.pageBounds }) { slop.value })
        onDispose { pinch(null) }
    }
}

/** Before the browser has anything to show. */
@Composable
private fun Starting(browser: BrowserController) {
    val error by browser.error.collectAsState()
    Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
        val message = error
        if (message == null) CircularProgressIndicator() else Text(message)
    }
}

@Composable
private fun BoxScope.Snacks(chrome: Chrome, docked: Boolean, wide: Dp, overKit: Boolean) {
    val open = chrome.slide.open
    val inset = Modifier.windowInsetsPadding(WindowInsets.safeDrawing)
    val kit = if (overKit) KitHeight else 0.dp
    val at = when {
        docked -> Modifier.align(Alignment.BottomEnd).then(inset).padding(end = 16.dp, bottom = 16.dp + kit).width(300.dp)
        // The pane's own buttons make way while something is typed.
        open -> Modifier.align(Alignment.BottomStart).then(inset).width(wide)
            .padding(start = 12.dp, end = 12.dp, bottom = if (chrome.pane.typing) 12.dp else 68.dp)
        else -> Modifier.align(Alignment.BottomCenter).then(inset)
            .padding(start = 12.dp, end = 12.dp, bottom = BottomBarHeight + 12.dp + kit)
    }
    SnackbarHost(chrome.snackbar, at) { Snack(it) }
}

@Composable
private fun Snack(data: SnackbarData) {
    val colors = palette
    val shape = RoundedCornerShape(14.dp)
    Row(
        Modifier.fillMaxWidth().shadow(8.dp, shape).background(colors.text, shape).heightIn(min = 48.dp).padding(start = 16.dp, end = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            data.visuals.message, Modifier.weight(1f).padding(vertical = 10.dp), color = colors.chrome, fontSize = 14.5.sp, lineHeight = 19.sp,
        )
        data.visuals.actionLabel?.let { label ->
            TextButton(onClick = data::performAction) { Text(label, color = colors.chrome, fontSize = 14.5.sp, fontWeight = FontWeight.SemiBold) }
        }
    }
}
