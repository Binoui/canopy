package dev.binoui.canopy

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.view.View
import android.widget.FrameLayout
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.launch
import uniffi.canopy_android.ActionSheet
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BlockingState
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.CaptureId
import uniffi.canopy_android.ChromeEffect
import uniffi.canopy_android.ImageOffer
import uniffi.canopy_android.LibraryPlace
import uniffi.canopy_android.LibraryQuery
import uniffi.canopy_android.LibraryRow
import uniffi.canopy_android.LinkChoice
import uniffi.canopy_android.LinkOffer
import uniffi.canopy_android.MapRoom
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.OmniboxQuery
import uniffi.canopy_android.PageAct
import uniffi.canopy_android.PageId
import uniffi.canopy_android.SearchEngine
import uniffi.canopy_android.SearchPreset
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status
import uniffi.canopy_android.Subject
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.ThemeMode
import uniffi.canopy_android.TreeAct
import uniffi.canopy_android.TreeBadge
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.Undo
import uniffi.canopy_android.ViewAct
import uniffi.canopy_android.WorkspaceAction
import uniffi.canopy_android.syncServerPreset

private const val LIBRARY_PAGE_SIZE = 50

private val CanopyGreen = Color(0xFF2F9E5F)
private val LightColors = lightColorScheme(
    primary = Color(0xFF176B3E),
    primaryContainer = Color(0xFFD8F4E3),
    onPrimaryContainer = Color(0xFF103C27),
    surface = Color(0xFFF9FBF9),
    surfaceContainerLow = Color(0xFFEFF4F0),
    surfaceContainerHigh = Color(0xFFE5EEE8),
)
private val DarkColors = darkColorScheme(
    primary = Color(0xFF77E3A8),
    primaryContainer = Color(0xFF244531),
    onPrimaryContainer = Color(0xFFCBF8DC),
    surface = Color(0xFF171918),
    onSurface = Color(0xFFF0F3EF),
    onSurfaceVariant = Color(0xFFB4BDB6),
    outlineVariant = Color(0xFF414842),
    surfaceContainerLow = Color(0xFF1F2220),
    surfaceContainerHigh = Color(0xFF303532),
)

internal val LocalCanopyDarkTheme = staticCompositionLocalOf { false }

@Composable
internal fun CanopyTheme(darkTheme: Boolean, content: @Composable () -> Unit) {
    CompositionLocalProvider(LocalCanopyDarkTheme provides darkTheme) {
        MaterialTheme(colorScheme = if (darkTheme) DarkColors else LightColors, content = content)
    }
}

private enum class LibraryDestination { History, Elsewhere }

private sealed interface ChromeSheet {
    data class OpenTabs(val search: String? = null) : ChromeSheet
    data class Library(val destination: LibraryDestination, val fromTabs: Boolean) : ChromeSheet
    data class Navigator(val request: Panel.Navigator) : ChromeSheet
    data class Link(val offer: LinkOffer) : ChromeSheet
    data class Image(val offer: ImageOffer) : ChromeSheet
    data class Actions(val sheet: ActionSheet) : ChromeSheet
    data class Session(val tree: TreeBadge) : ChromeSheet
    data class Note(val tree: TreeId, val text: String) : ChromeSheet
    data class Rename(val tree: TreeId, val initialName: String) : ChromeSheet
    data object Queue : ChromeSheet
    data class Bookmarks(val destination: AddressScope?) : ChromeSheet
    data object Downloads : ChromeSheet
    data object Passwords : ChromeSheet
    data object PageMenu : ChromeSheet
    data object Settings : ChromeSheet
    data object ClearBrowsingData : ChromeSheet
    data object Sync : ChromeSheet
    data class SavedText(val page: PageId, val capture: CaptureId?) : ChromeSheet
}

internal enum class PopupBack {
    None,
    History,
    Close,
}

internal enum class BackAction {
    DismissSheet,
    PopupBack,
    ClosePopup,
    CloseFind,
    CancelStart,
    ReturnToStart,
    ReturnToOpen,
    ZoomToPage,
    PageBack,
    None,
}

internal fun decideBack(
    sheetOpen: Boolean,
    moving: Boolean,
    level: ZoomLevel,
    forestTab: ForestTab,
    hasShowing: Boolean,
    libraryFromStart: Boolean,
    findOpen: Boolean = false,
    popup: PopupBack = PopupBack.None,
    startOpen: Boolean = false,
): BackAction = when {
    sheetOpen -> BackAction.DismissSheet
    popup == PopupBack.History -> BackAction.PopupBack
    popup == PopupBack.Close -> BackAction.ClosePopup
    moving -> BackAction.None
    startOpen -> BackAction.CancelStart
    findOpen && level == ZoomLevel.Page -> BackAction.CloseFind
    level == ZoomLevel.Islands && forestTab != ForestTab.Open ->
        if (!hasShowing && libraryFromStart) BackAction.ReturnToStart else BackAction.ReturnToOpen
    level == ZoomLevel.Islands && !hasShowing -> BackAction.ReturnToStart
    level == ZoomLevel.Flow -> BackAction.ZoomToPage
    level == ZoomLevel.Page && hasShowing -> BackAction.PageBack
    else -> BackAction.None
}

private data class IslandSelection(val tree: TreeId, val entering: Boolean = true)
private data class OpeningPage(val target: PageId, val from: Showing?)

@Composable
internal fun CanopyScreen(
    browser: BrowserController,
    pages: FrameLayout,
    popups: FrameLayout,
    applyTheme: (ThemeMode, Boolean) -> Unit,
    pinch: (PinchZoom?) -> Unit,
) {
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    val frame by browser.frame.collectAsState()
    val error by browser.error.collectAsState()
    val panel by browser.panel.collectAsState()
    val engine by browser.engine.collectAsState()
    val syncStatus by browser.syncStatus.collectAsState()
    val activeDownloads by browser.activeDownloads.collectAsState()
    val loginSurfaces by browser.passwords.surfaces.collectAsState()
    val handedOffSave by browser.passwords.handedOffSave.collectAsState()
    val passwordsState by browser.passwords.state.collectAsState()
    val showing = frame?.showing
    val native = showing?.page?.takeIf { it.isNative }
    val maps by browser.maps.collectAsState()
    var level by rememberSaveable { mutableStateOf(ZoomLevel.Page) }
    var forestTab by rememberSaveable { mutableStateOf(ForestTab.Open) }
    var list by rememberSaveable { mutableStateOf(false) }
    var shelfQuery by rememberSaveable { mutableStateOf("") }
    var historyQuery by rememberSaveable { mutableStateOf("") }
    var bookmarksQuery by rememberSaveable { mutableStateOf("") }
    var shelfLimit by rememberSaveable { mutableIntStateOf(LIBRARY_PAGE_SIZE) }
    var historyLimit by rememberSaveable { mutableIntStateOf(LIBRARY_PAGE_SIZE) }
    var libraryFromStart by rememberSaveable { mutableStateOf(false) }
    var syncServer by remember { mutableStateOf(syncServerPreset().orEmpty()) }
    var syncEmail by rememberSaveable { mutableStateOf("") }
    var syncAuthMode by rememberSaveable { mutableStateOf<SyncAuthMode>(SyncAuthMode.Code.Create) }
    var selection by remember { mutableStateOf<IslandSelection?>(null) }
    var openingPage by remember { mutableStateOf<OpeningPage?>(null) }
    var islandPan by remember { mutableStateOf(0f) }
    var start by rememberSaveable(stateSaver = StartRequest.saver) { mutableStateOf<StartRequest?>(null) }
    var sheet by remember { mutableStateOf<ChromeSheet?>(null) }
    var bookmarksSheetFeedback by remember { mutableStateOf(BookmarksSheetFeedback()) }
    var pullProgress by remember { mutableFloatStateOf(0f) }
    val snackbar = remember { SnackbarHostState() }
    val dismiss = { sheet = null }
    val scope = rememberCoroutineScope()
    fun showUndoSnackbar(undo: Undo) {
        snackbar.currentSnackbarData?.dismiss()
        scope.launch {
            val result = snackbar.showSnackbar(
                undo.message,
                actionLabel = "Undo",
                duration = SnackbarDuration.Long,
            )
            when (result) {
                SnackbarResult.ActionPerformed -> browser.send(BrowserInput.Undo(undo.token))
                SnackbarResult.Dismissed -> browser.send(BrowserInput.ForgetUndo(undo.token))
            }
        }
    }
    fun handoffBookmarksSheetFeedback() {
        val (next, pendingUndo) = bookmarksSheetFeedback.takeForClose()
        bookmarksSheetFeedback = next
        if (pendingUndo != null) {
            showUndoSnackbar(pendingUndo)
        }
    }
    val pickImage = rememberImagePicker(browser) { message ->
        scope.launch { snackbar.showSnackbar(message) }
    }
    val motion = remember(scope) { ZoomMotion(scope) }
    val scene = motion.scene
    val moving = scene != null

    val startVisible = !moving && level == ZoomLevel.Page && (showing == null || start != null)
    val navigation = (sheet as? ChromeSheet.Navigator)?.request
    val tabs = sheet as? ChromeSheet.OpenTabs
    val library = sheet as? ChromeSheet.Library
    val fullScreen = tabs != null || library != null
    val launching = start?.mode == StartMode.NewTab || start?.mode == StartMode.NewTree
    fun openTabs() {
        if (moving) return
        focus.clearFocus()
        browser.stopFind()
        start = null
        level = ZoomLevel.Page
        selection = null
        openingPage = null
        sheet = ChromeSheet.OpenTabs()
    }
    fun openLibrary(destination: LibraryDestination) {
        browser.stopFind()
        val fromTabs = sheet is ChromeSheet.OpenTabs
        start = null
        sheet = ChromeSheet.Library(destination, fromTabs)
    }
    fun backFromPanel() {
        focus.clearFocus()
        if (tabs?.search != null || library?.fromTabs == true) openTabs() else dismiss()
    }
    fun beginStart(mode: StartMode, target: TreeBadge? = showing?.tree) {
        if (moving) return
        start = StartRequest(mode, target, start?.returnLevel ?: level, tabs != null)
        level = ZoomLevel.Page
        sheet = null
        selection = null
        browser.stopFind()
        snackbar.currentSnackbarData?.dismiss()
    }
    fun cancelStart() {
        focus.clearFocus()
        sheet = if (start?.returnToTabs == true) ChromeSheet.OpenTabs() else null
        level = start?.returnLevel ?: ZoomLevel.Page
        start = null
    }
    fun navigator(request: Panel.Navigator) {
        if (navigation == null || request.tree != navigation.tree) focus.clearFocus()
        sheet = ChromeSheet.Navigator(request)
    }
    fun setPin(page: PageId, on: Boolean) {
        browser.send(BrowserInput.PageAct(page, if (on) PageAct.KEEP else PageAct.UNKEEP))
    }
    fun closeBranch() {
        val page = showing?.page ?: return
        if (showing.canCloseBranch) {
            start = null
            dismiss()
            browser.send(BrowserInput.CloseBranch(page.id))
        }
    }

    val activePanel: Panel? = when {
        tabs != null -> Panel.OpenTabs(tabs.search.orEmpty())
        library?.destination == LibraryDestination.History ->
            Panel.Library(LibraryQuery(LibraryPlace.HISTORY, historyQuery, historyLimit.toUInt()))
        library != null -> null
        navigation != null -> navigation
        sheet is ChromeSheet.SavedText -> (sheet as ChromeSheet.SavedText).let { Panel.SavedText(it.page, it.capture) }
        sheet is ChromeSheet.Downloads -> Panel.Downloads
        sheet is ChromeSheet.Queue -> Panel.Queue
        sheet is ChromeSheet.Bookmarks -> Panel.Bookmarks(bookmarksQuery)
        level == ZoomLevel.Flow -> Panel.OpenTabs("")
        level == ZoomLevel.Islands && forestTab == ForestTab.Open && list -> Panel.Trees
        level == ZoomLevel.Islands && forestTab == ForestTab.Shelf ->
            Panel.Library(LibraryQuery(LibraryPlace.SHELF, shelfQuery, shelfLimit.toUInt()))
        level == ZoomLevel.Islands && forestTab == ForestTab.History ->
            Panel.Library(LibraryQuery(LibraryPlace.HISTORY, historyQuery, historyLimit.toUInt()))
        startVisible && frame != null -> Panel.Start
        else -> null
    }

    LaunchedEffect(activePanel, frame?.revision) {
        if (activePanel != null) browser.readPanel(activePanel)
        else browser.clearPanel()
    }

    LaunchedEffect(error) {
        error?.takeIf { frame != null }?.let {
            selection = null
            openingPage = null
            snackbar.showSnackbar(it)
            browser.clearError()
        }
    }

    LaunchedEffect(browser) {
        browser.notices.collect { message ->
            snackbar.currentSnackbarData?.dismiss()
            launch { snackbar.showSnackbar(message) }
        }
    }

    LaunchedEffect(passwordsState.error, sheet) {
        val message = passwordsState.error ?: return@LaunchedEffect
        if (sheet !is ChromeSheet.Passwords) {
            snackbar.currentSnackbarData?.dismiss()
            snackbar.showSnackbar(message)
            browser.passwords.clearError()
        }
    }

    LaunchedEffect(openingPage, showing) {
        val opening = openingPage ?: return@LaunchedEffect
        when {
            showing?.page?.id == opening.target && showing.status == Status.Ready -> {
                browser.whenPageDrawn {
                    if (openingPage == opening) openingPage = null
                }
            }
            showing != opening.from && showing?.status is Status.Failed -> openingPage = null
        }
    }

    LaunchedEffect(level, showing, selection, moving) {
        if (moving) return@LaunchedEffect
        val selected = selection
        if (selected != null && !selected.entering && showing?.tree?.id != selected.tree) {
            selection = null
        } else if (level == ZoomLevel.Flow && showing == null && selection == null) {
            level = ZoomLevel.Page
        }
    }

    val persistedTheme = frame?.theme
    val themeMode = persistedTheme ?: ThemeMode.SYSTEM
    val isDark = Appearance.dark(themeMode, isSystemInDarkTheme())
    LaunchedEffect(persistedTheme, isDark) {
        if (persistedTheme != null) applyTheme(persistedTheme, isDark)
    }

    CanopyTheme(darkTheme = isDark) {
        val barHeight = 57.dp
        Surface(modifier = Modifier.fillMaxSize()) {
            BoxWithConstraints(Modifier.fillMaxSize().safeDrawingPadding()) {
                val room = MapRoom(maxWidth.value.toDouble(), (maxHeight - barHeight - MapHeaderHeight).value.toDouble())
                val selectedTree = selection?.tree
                LaunchedEffect(room, frame?.revision, showing?.tree?.id, selectedTree) {
                    if (room.height > 0) browser.readMaps(room, selectedTree)
                }
                val sessions = maps?.sessions.orEmpty()
                val currentMaps = maps?.takeIf { it.room == room }
                val flow = currentMaps?.flow?.takeIf { it.tree == (selectedTree ?: showing?.tree?.id) }
                val placement = remember(flow, room) { flow?.let { FlowPlacement(it, room) } }
                val here = flow?.cards?.firstOrNull { it.here }
                var flowPan by remember(flow?.tree, here?.visit, room) {
                    mutableStateOf(placement?.centerOn(here) ?: Offset.Zero)
                }
                val islands = currentMaps?.islands
                val islandLimit = ((islands?.height ?: 0.0) - room.height).toFloat().coerceAtLeast(0f)

                fun freeze(focus: PageId? = null, captureLive: Boolean): Boolean {
                    val board = placement ?: return false
                    val forest = islands ?: return false
                    val card = if (focus == null) here else flow?.cards?.firstOrNull { it.visit == focus }
                    if (card == null) return false
                    val picture = if (captureLive && card.visit == showing?.page?.id) browser.capturePage() else null
                    val pan = islandPan.coerceIn(-islandLimit, 0f)
                    motion.start(
                        ZoomScene(
                            board, board.clamp(flowPan), forest, pan, card,
                            picture ?: browser.pictures.cachedPage(card.visit),
                        ),
                        level,
                    )
                    return true
                }

                fun goTo(target: ZoomLevel, focus: PageId? = null, after: () -> Unit = {}) {
                    if (motion.scene != null) return
                    val done: (ZoomLevel) -> Unit = {
                        level = it
                        if (it != ZoomLevel.Flow) selection = null
                        after()
                    }
                    val usesPage = level == ZoomLevel.Page || target == ZoomLevel.Page
                    if (target != level && freeze(focus, captureLive = usesPage)) motion.settle(target, done)
                    else done(target)
                }

                val pinchDisabled = sheet != null || startVisible ||
                    (native != null && level == ZoomLevel.Page) ||
                    engine.popup != null ||
                    engine.prompt != null ||
                    engine.dialog != null ||
                    engine.find != null ||
                    (level == ZoomLevel.Islands && (forestTab != ForestTab.Open || list))
                val currentGestures = rememberUpdatedState(ZoomGestures(
                    level = level,
                    start = { at ->
                        if (pinchDisabled || selection?.entering == true || motion.scene != null ||
                            !freeze(captureLive = level == ZoomLevel.Page)
                        ) false
                        else {
                            motion.begin(at)
                            true
                        }
                    },
                    move = motion::move,
                    release = { at, canceled ->
                        motion.release(at, canceled) {
                            level = it
                            if (it != ZoomLevel.Flow) selection = null
                        }
                    },
                ))
                val touchSlop = rememberUpdatedState(LocalViewConfiguration.current.touchSlop)
                DisposableEffect(Unit) {
                    pinch(PinchZoom({ currentGestures.value }, browser::pageAtMinimumScale) { touchSlop.value })
                    onDispose { pinch(null) }
                }
                val showIslands = rememberUpdatedState {
                    forestTab = ForestTab.Open
                    libraryFromStart = false
                    goTo(ZoomLevel.Islands)
                }
                LaunchedEffect(browser) {
                    browser.chrome.collect { effect ->
                        when (effect) {
                            is ChromeEffect.LinkSheet -> {
                                if (level == ZoomLevel.Page && motion.scene == null && sheet == null) {
                                    sheet = ChromeSheet.Link(effect.offer)
                                }
                            }
                            is ChromeEffect.ImageSheet -> {
                                if (level == ZoomLevel.Page && motion.scene == null && sheet == null) {
                                    sheet = ChromeSheet.Image(effect.offer)
                                }
                            }
                            is ChromeEffect.Undoable -> {
                                val undo = effect.undo
                                if (sheet is ChromeSheet.Bookmarks) {
                                    bookmarksSheetFeedback = bookmarksSheetFeedback.withUndoable(undo)
                                } else {
                                    showUndoSnackbar(undo)
                                }
                            }
                            is ChromeEffect.Actions -> {
                                if (motion.scene == null) {
                                    sheet = ChromeSheet.Actions(effect.sheet)
                                }
                            }
                            is ChromeEffect.Reading -> {
                                start = null
                                if (sheet is ChromeSheet.OpenTabs) return@collect
                                sheet = null
                                val zoomingIntoIsland = selection?.entering == true
                                if (!zoomingIntoIsland) {
                                    selection = null
                                    forestTab = ForestTab.Open
                                    libraryFromStart = false
                                    val currentShowing = browser.frame.value?.showing
                                    if (motion.scene == null && level != ZoomLevel.Page) {
                                        level = ZoomLevel.Page
                                    }
                                    if (currentShowing?.page?.id != effect.page || currentShowing.status != Status.Ready) {
                                        openingPage = OpeningPage(effect.page, currentShowing)
                                    }
                                }
                            }
                            ChromeEffect.EnterPage -> {
                                start = null
                                motion.cancel()
                                sheet = null
                                selection = null
                                openingPage = null
                                forestTab = ForestTab.Open
                                libraryFromStart = false
                                level = ZoomLevel.Page
                                browser.stopFind()
                                browser.closePopup()
                            }
                            ChromeEffect.LaterRefused -> {
                                snackbar.currentSnackbarData?.dismiss()
                                launch { snackbar.showSnackbar("The page changed. Link wasn’t saved.") }
                            }
                            ChromeEffect.ShowIslands -> if (sheet !is ChromeSheet.OpenTabs) showIslands.value()
                            is ChromeEffect.SavedText -> {
                                if (motion.scene == null) {
                                    sheet = ChromeSheet.SavedText(effect.page, effect.capture)
                                }
                            }
                            is ChromeEffect.Notice -> {
                                if (sheet is ChromeSheet.Bookmarks) {
                                    bookmarksSheetFeedback = bookmarksSheetFeedback.withNotice(effect.message)
                                } else {
                                    snackbar.currentSnackbarData?.dismiss()
                                    launch { snackbar.showSnackbar(effect.message) }
                                }
                            }
                        }
                    }
                }

                val popupBack = when {
                    engine.popup == null -> PopupBack.None
                    engine.popup?.canGoBack == true -> PopupBack.History
                    else -> PopupBack.Close
                }
                val backAction = decideBack(
                    sheetOpen = sheet != null,
                    moving = moving,
                    level = level,
                    forestTab = forestTab,
                    hasShowing = showing != null,
                    libraryFromStart = libraryFromStart,
                    findOpen = engine.find != null,
                    popup = popupBack,
                    startOpen = start != null && level == ZoomLevel.Page,
                )
                BackHandler(enabled = moving || backAction != BackAction.None) {
                    when (backAction) {
                        BackAction.DismissSheet -> when (sheet) {
                            is ChromeSheet.OpenTabs, is ChromeSheet.Library -> backFromPanel()
                            ChromeSheet.Sync -> sheet = ChromeSheet.Settings
                            is ChromeSheet.Navigator -> {
                                if (navigation?.tree != null && navigation.tree != showing?.tree?.id) {
                                    navigator(Panel.Navigator(null))
                                } else dismiss()
                            }
                            is ChromeSheet.Bookmarks -> {
                                handoffBookmarksSheetFeedback()
                                dismiss()
                            }
                            else -> dismiss()
                        }
                        BackAction.PopupBack -> browser.popupBack()
                        BackAction.ClosePopup -> browser.closePopup()
                        BackAction.CloseFind -> browser.stopFind()
                        BackAction.CancelStart -> cancelStart()
                        BackAction.ReturnToStart -> {
                            libraryFromStart = false
                            forestTab = ForestTab.Open
                            level = ZoomLevel.Page
                        }
                        BackAction.ReturnToOpen -> forestTab = ForestTab.Open
                        BackAction.ZoomToPage -> goTo(ZoomLevel.Page)
                        BackAction.PageBack -> {
                            openingPage = null
                            browser.back()
                        }
                        BackAction.None -> Unit
                    }
                }

                LaunchedEffect(selection, flow) {
                    val pending = selection
                    if (pending?.entering == true && flow?.tree == pending.tree && here != null) {
                        goTo(ZoomLevel.Flow) { selection = pending.copy(entering = false) }
                    }
                }

                val openTree: (TreeId) -> Unit = { tree ->
                    if (!moving && selection?.entering != true) {
                        if (tree == showing?.tree?.id) goTo(ZoomLevel.Flow)
                        else {
                            selection = IslandSelection(tree)
                            browser.send(BrowserInput.OpenTree(tree, null))
                        }
                    }
                }
                val openLibraryRow: (LibraryRow) -> Unit = { row ->
                    if (!moving) {
                        selection = null
                        browser.send(BrowserInput.OpenTree(row.tree.id, row.hit?.id))
                    }
                }
                @Composable
                fun History() {
                    LibraryScreen(
                        library = (panel as? PanelData.Library)?.library?.takeIf { it.place == LibraryPlace.HISTORY },
                        query = historyQuery,
                        pictures = browser.pictures,
                        onQueryChange = {
                            historyQuery = it
                            historyLimit = LIBRARY_PAGE_SIZE
                        },
                        onMore = { historyLimit += LIBRARY_PAGE_SIZE },
                        onOpen = openLibraryRow,
                        onActions = { browser.send(BrowserInput.ShowActions(Subject.Tree(it.tree.id))) },
                    )
                }
                val continueElsewhere: (TreeId) -> Unit = { tree ->
                    if (!moving) {
                        selection = null
                        browser.send(BrowserInput.ContinueTree(tree))
                    }
                }
                val openElsewherePage: (TreeId, PageId) -> Unit = { tree, page ->
                    if (!moving) {
                        selection = null
                        browser.send(BrowserInput.OpenTree(tree, page))
                    }
                }
                val showTreeActions: (TreeId) -> Unit = { tree ->
                    if (!moving) browser.send(BrowserInput.ShowActions(Subject.Tree(tree)))
                }
                val showPageActions: (PageId) -> Unit = { page ->
                    if (!moving) browser.send(BrowserInput.ShowActions(Subject.Page(page)))
                }
                val openQueue: () -> Unit = {
                    if (!moving) sheet = ChromeSheet.Queue
                }
                fun openBookmarks(destination: AddressScope? = null) {
                    if (!moving) {
                        bookmarksQuery = ""
                        bookmarksSheetFeedback = BookmarksSheetFeedback()
                        sheet = ChromeSheet.Bookmarks(destination)
                    }
                }
                val pickOmnibox: (OmniboxPick) -> Unit = { pick ->
                    selection = null
                    sheet = null
                    browser.send(BrowserInput.Pick(pick))
                }
                val submitOmnibox: (OmniboxQuery) -> Unit = { query ->
                    selection = null
                    sheet = null
                    browser.submitOmnibox(query)
                }

                val canPullToRefresh = rememberUpdatedState(
                    level == ZoomLevel.Page &&
                        !moving &&
                        !startVisible && openingPage == null &&
                        showing != null && native == null &&
                        sheet == null &&
                        engine.popup == null &&
                        engine.prompt == null &&
                        engine.dialog == null,
                )
                val onPullRefresh = rememberUpdatedState {
                    val current = showing ?: return@rememberUpdatedState
                    val failed = current.status as? Status.Failed
                    if (failed != null) {
                        browser.send(BrowserInput.Retry(current.view, failed.failure.url))
                    } else {
                        browser.send(BrowserInput.ViewAct(current.view, ViewAct.Reload))
                    }
                }
                DisposableEffect(pages) {
                    val pullLayout = pages as? PullToRefreshFrameLayout
                    if (pullLayout != null) {
                        pullLayout.pullEnabled = { canPullToRefresh.value }
                        pullLayout.canPull = browser::pageAtScrollTop
                        pullLayout.onPullProgress = { pullProgress = it }
                        pullLayout.onRefresh = { onPullRefresh.value() }
                    }
                    onDispose {
                        if (pullLayout != null) {
                            pullLayout.pullEnabled = { false }
                            pullLayout.canPull = { false }
                            pullLayout.onPullProgress = {}
                            pullLayout.onRefresh = {}
                        }
                    }
                }

                Column(Modifier.fillMaxSize()) {
                    Box(Modifier.weight(1f).fillMaxWidth().clipToBounds()) {
                        val reading = level == ZoomLevel.Page && !moving && showing != null
                        AndroidView(
                            factory = { pages },
                            modifier = Modifier.fillMaxSize().padding(top = if (reading) PageToolbarHeight else 0.dp),
                            update = {
                                val showPage = reading && native == null && !fullScreen && !startVisible && openingPage == null
                                it.visibility = if (showPage) View.VISIBLE else View.INVISIBLE
                            },
                        )
                        if (native != null && reading && !fullScreen && !startVisible && openingPage == null) {
                            key(native.id) {
                                Box(Modifier.fillMaxSize().padding(top = PageToolbarHeight)) {
                                    val revision = frame?.revision ?: 0uL
                                    when (native.kind) {
                                        TabKind.NOTE -> showing.tree?.let { NoteTab(browser, native.id, it.id, revision) }
                                        TabKind.IMAGE -> ImageViewer(browser, native, revision)
                                        TabKind.WEB -> Unit
                                    }
                                }
                            }
                        }
                        if (pullProgress > 0.02f && level == ZoomLevel.Page && !moving) {
                            Surface(
                                modifier = Modifier
                                    .align(Alignment.TopCenter)
                                    .padding(top = (12f + pullProgress.coerceAtMost(1.2f) * 32f).dp)
                                    .size(40.dp),
                                shape = CircleShape,
                                shadowElevation = 4.dp,
                                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    CircularProgressIndicator(
                                        progress = { pullProgress.coerceIn(0f, 1f) },
                                        modifier = Modifier.size(22.dp),
                                        strokeWidth = 2.5.dp,
                                        color = CanopyGreen,
                                    )
                                }
                            }
                        }
                        val forest = scene?.islands ?: islands
                        if (scene != null || level == ZoomLevel.Islands) {
                            when {
                                scene == null && forestTab == ForestTab.Shelf -> Box(
                                    Modifier.fillMaxSize().padding(top = MapHeaderHeight),
                                ) {
                                    LibraryScreen(
                                        library = (panel as? PanelData.Library)?.library?.takeIf { it.place == LibraryPlace.SHELF },
                                        query = shelfQuery,
                                        pictures = browser.pictures,
                                        onQueryChange = {
                                            shelfQuery = it
                                            shelfLimit = LIBRARY_PAGE_SIZE
                                        },
                                        onMore = { shelfLimit += LIBRARY_PAGE_SIZE },
                                        onOpen = openLibraryRow,
                                        onActions = { showTreeActions(it.tree.id) },
                                    )
                                }
                                scene == null && forestTab == ForestTab.History -> Box(
                                    Modifier.fillMaxSize().padding(top = MapHeaderHeight),
                                ) {
                                    History()
                                }
                                scene == null && list -> Box(
                                    Modifier.fillMaxSize().padding(top = MapHeaderHeight),
                                ) {
                                    val treesPanel = panel as? PanelData.Trees
                                    TreesScreen(
                                        trees = treesPanel?.trees,
                                        sessions = sessions,
                                        elsewhere = treesPanel?.elsewhere.orEmpty(),
                                        pictures = browser.pictures,
                                        open = openTree,
                                        onContinueElsewhere = continueElsewhere,
                                        onOpenElsewherePage = openElsewherePage,
                                        onActions = showTreeActions,
                                    )
                                }
                                forest != null -> {
                                    val mapElsewhere = if (scene == null) currentMaps?.elsewhere.orEmpty() else emptyList()
                                    if (scene == null && forest.islands.isEmpty() && mapElsewhere.isNotEmpty()) {
                                        LazyColumn(
                                            Modifier.fillMaxSize().padding(top = MapHeaderHeight, start = 16.dp, end = 16.dp),
                                            contentPadding = PaddingValues(top = 4.dp, bottom = 16.dp),
                                            verticalArrangement = Arrangement.spacedBy(8.dp),
                                        ) {
                                            elsewhereGroupItems(
                                                groups = mapElsewhere,
                                                sessions = sessions,
                                                pictures = browser.pictures,
                                                onContinue = continueElsewhere,
                                                onOpenPage = openElsewherePage,
                                                onActions = showTreeActions,
                                            )
                                        }
                                    } else {
                                        Column(Modifier.fillMaxSize()) {
                                            IslandsBoard(
                                                layout = forest,
                                                room = room,
                                                pan = scene?.islandPan ?: islandPan.coerceIn(-islandLimit, 0f),
                                                pictures = browser.pictures,
                                                onPan = { dy -> if (!moving) islandPan = (islandPan + dy).coerceIn(-islandLimit, 0f) },
                                                open = openTree,
                                                onTreeActions = showTreeActions,
                                                modifier = if (scene == null) Modifier.weight(1f).fillMaxWidth().padding(top = MapHeaderHeight).clipToBounds()
                                                else Modifier.weight(1f).fillMaxWidth().islandsZoom(motion, scene).clearAndSetSemantics {}.padding(top = MapHeaderHeight),
                                            )
                                            if (mapElsewhere.isNotEmpty()) {
                                                HorizontalDivider()
                                                LazyColumn(
                                                    Modifier.fillMaxWidth().heightIn(max = 260.dp).padding(horizontal = 16.dp),
                                                    contentPadding = PaddingValues(top = 4.dp, bottom = 12.dp),
                                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                                ) {
                                                    elsewhereGroupItems(
                                                        groups = mapElsewhere,
                                                        sessions = sessions,
                                                        pictures = browser.pictures,
                                                        onContinue = continueElsewhere,
                                                        onOpenPage = openElsewherePage,
                                                        onActions = showTreeActions,
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        val board = scene?.flow ?: placement
                        if (scene != null || level == ZoomLevel.Flow) {
                            if (board == null) {
                                CircularProgressIndicator(Modifier.align(Alignment.Center))
                            } else {
                                val openPages = remember(panel, board.layout.tree) {
                                    (panel as? PanelData.OpenTabs)?.takeIf { it.query.isEmpty() }
                                        ?.groups?.firstOrNull { it.tree.id == board.layout.tree }
                                        ?.rows?.mapTo(mutableSetOf()) { it.page.id }
                                }
                                FlowBoard(
                                    placement = board,
                                    openPages = openPages,
                                    pan = scene?.flowPan ?: board.clamp(flowPan),
                                    pictures = browser.pictures,
                                    onPan = { if (!moving) flowPan = board.clamp(flowPan + it) },
                                    open = { page ->
                                        goTo(ZoomLevel.Page, page) {
                                            if (showing?.page?.id != page || showing.status != Status.Ready) {
                                                openingPage = OpeningPage(page, showing)
                                            }
                                            browser.send(BrowserInput.OpenPage(page))
                                        }
                                    },
                                    onCardActions = showPageActions,
                                    modifier = if (scene == null) Modifier.padding(top = MapHeaderHeight).clipToBounds()
                                    else Modifier.flowZoom(motion, scene).clearAndSetSemantics {}.padding(top = MapHeaderHeight),
                                    cardModifier = { card ->
                                        if (scene != null && card.visit == scene.card.visit) {
                                            Modifier.graphicsLayer { alpha = if (motion.position >= 1f) 1f else 0f }
                                        } else Modifier
                                    },
                                )
                            }
                        }

                        if (scene != null) PageZoom(motion, scene)
                        val failed = showing?.status as? Status.Failed
                        if (reading && !fullScreen && openingPage != null) {
                            CircularProgressIndicator(Modifier.align(Alignment.Center), color = CanopyGreen)
                        } else if (!fullScreen && level == ZoomLevel.Page && !moving && failed != null) {
                            LoadErrorOverlay(
                                failure = failed.failure,
                                onRetry = { browser.send(BrowserInput.Retry(showing.view, failed.failure.url)) },
                            )
                        }
                        if (scene != null || level == ZoomLevel.Flow) {
                            val flowTree = selectedTree ?: showing?.tree?.id
                            val title = if (selectedTree == null) showing?.tree?.name else {
                                forest?.islands?.firstOrNull { it.tree == selectedTree }?.title
                            }
                            val next = showing?.takeIf { selectedTree == null || it.tree?.id == selectedTree }?.next
                            MapHeader(
                                title = title ?: "Flow map",
                                visits = board?.layout?.cards?.size ?: 0,
                                back = { goTo(ZoomLevel.Page) },
                                islands = { showIslands.value() },
                                waiting = next?.waiting?.toInt() ?: 0,
                                onWaiting = openQueue,
                                onNext = {
                                    if (next != null) goTo(ZoomLevel.Page, next.page.id) {
                                        openingPage = null
                                        browser.send(BrowserInput.Next(next.page.id))
                                    }
                                },
                                onActions = flowTree?.let { tree -> { showTreeActions(tree) } },
                                modifier = if (scene != null) Modifier.zoomChrome(motion, ZoomLevel.Flow).clearAndSetSemantics {} else Modifier,
                            )
                        }
                        if (scene != null || level == ZoomLevel.Islands) {
                            ForestHeader(
                                tab = forestTab,
                                openAsList = list,
                                onTab = { nextTab -> if (!moving) forestTab = nextTab },
                                onToggleOpenList = { nextList -> if (!moving) list = nextList },
                                onSettings = { if (!moving) sheet = ChromeSheet.Settings },
                                modifier = if (scene != null) Modifier.zoomChrome(motion, ZoomLevel.Islands).clearAndSetSemantics {} else Modifier,
                            )
                        }
                        if (reading && !fullScreen && !startVisible) {
                            PageToolbar(
                                showing, engine.progress,
                                back = { openingPage = null; browser.back() },
                                edit = { beginStart(StartMode.Edit) },
                                menu = { sheet = ChromeSheet.PageMenu },
                            )
                        }
                        if (startVisible && !fullScreen) {
                            when {
                                frame == null && error == null -> {
                                    CircularProgressIndicator(Modifier.align(Alignment.Center), color = CanopyGreen)
                                }
                                frame == null -> Text(error.orEmpty(), Modifier.align(Alignment.Center).padding(24.dp))
                                else -> key(start) {
                                    StartScreen(
                                        data = (panel as? PanelData.Start)?.data,
                                        sessions = sessions,
                                        browser = browser,
                                        request = start,
                                        showing = showing,
                                        revision = frame?.revision ?: 0uL,
                                        onCancel = ::cancelStart,
                                        onAddImage = pickImage,
                                        onSettings = { sheet = ChromeSheet.Settings },
                                        onSubmit = submitOmnibox,
                                        onPick = pickOmnibox,
                                        onOpenShelfTree = { tree ->
                                            if (!moving) {
                                                selection = null
                                                browser.send(BrowserInput.OpenTree(tree, null))
                                            }
                                        },
                                        onShelfTreeActions = showTreeActions,
                                        onContinueElsewhere = continueElsewhere,
                                        onOpenElsewherePage = openElsewherePage,
                                        onKeepSuggestion = { browser.send(BrowserInput.KeepSuggestion(it)) },
                                        onDeclineSuggestion = { browser.send(BrowserInput.DeclineSuggestion(it)) },
                                        onOpenShelf = {
                                            libraryFromStart = true
                                            forestTab = ForestTab.Shelf
                                            level = ZoomLevel.Islands
                                        },
                                        onOpenHistory = {
                                            libraryFromStart = true
                                            forestTab = ForestTab.History
                                            level = ZoomLevel.Islands
                                        },
                                        onOpenBookmarks = ::openBookmarks,
                                    )
                                }
                            }
                        }
                        if (tabs != null) {
                            OpenTabs(
                                groups = (panel as? PanelData.OpenTabs)?.takeIf { it.query == tabs.search.orEmpty() }?.groups,
                                search = tabs.search,
                                sessions = sessions,
                                treeActions = showTreeActions,
                                updateSession = browser::workspace,
                                active = showing?.page?.id,
                                pictures = browser.pictures,
                                back = ::backFromPanel,
                                onSearch = { sheet = ChromeSheet.OpenTabs(it) },
                                open = { page ->
                                    dismiss()
                                    browser.send(BrowserInput.SelectTab(page))
                                },
                                close = { browser.send(BrowserInput.CloseTab(it)) },
                                newTab = { beginStart(StartMode.NewTab, it) },
                                newTree = { beginStart(StartMode.NewTree) },
                                history = { openLibrary(LibraryDestination.History) },
                                elsewhere = { openLibrary(LibraryDestination.Elsewhere) },
                                islands = { dismiss(); showIslands.value() },
                                settings = { sheet = ChromeSheet.Settings },
                            )
                        }
                        if (library != null) {
                            Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
                                Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
                                    MarkButton(Glyph.Back, "Back", ::backFromPanel)
                                    Text(library.destination.name, style = MaterialTheme.typography.titleMedium)
                                }
                                when (library.destination) {
                                    LibraryDestination.History -> History()
                                    LibraryDestination.Elsewhere -> {
                                        val groups = maps?.elsewhere
                                        when {
                                            groups == null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
                                            groups.isEmpty() -> Text("No trees on other devices", Modifier.padding(16.dp))
                                            else -> LazyColumn(
                                                Modifier.fillMaxSize().padding(horizontal = 16.dp),
                                                verticalArrangement = Arrangement.spacedBy(8.dp),
                                            ) {
                                                elsewhereGroupItems(
                                                    groups, sessions, browser.pictures, continueElsewhere, openElsewherePage, showTreeActions,
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if (navigation != null) {
                            Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = .46f))
                                .clickable(interactionSource = null, indication = null, onClickLabel = "Dismiss", onClick = dismiss))
                            Box(Modifier.align(Alignment.BottomCenter)) {
                                TreeNavigator(
                                    request = navigation,
                                    data = panel as? PanelData.Navigator,
                                    showing = showing,
                                    count = frame?.openTrees?.toInt() ?: 0,
                                    pictures = browser.pictures,
                                    change = ::navigator,
                                    dismiss = dismiss,
                                    start = { beginStart(it) },
                                    open = { tree, page ->
                                        dismiss()
                                        start = null
                                        if (tree != showing?.tree?.id || (page != null && page != showing.page?.id)) {
                                            browser.send(BrowserInput.OpenTree(tree, page))
                                        }
                                    },
                                    pin = ::setPin,
                                    close = ::closeBranch,
                                    next = { page ->
                                        dismiss()
                                        start = null
                                        browser.send(BrowserInput.Next(page))
                                    },
                                    treeActions = showTreeActions,
                                    pageActions = showPageActions,
                                    map = {
                                        dismiss()
                                        start = null
                                        if (navigation.tree == null) showIslands.value() else goTo(ZoomLevel.Flow)
                                    },
                                    queue = openQueue,
                                )
                            }
                        }
                        if (navigation == null) SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter))
                    }
                    val activeFind = engine.find
                    if (level == ZoomLevel.Page && !moving && !fullScreen && activeFind != null) {
                        FindBar(
                            state = activeFind,
                            onQueryChange = browser::find,
                            onPrevious = { browser.findNext(false) },
                            onNext = { browser.findNext(true) },
                            onClose = browser::stopFind,
                        )
                    }
                    if (level == ZoomLevel.Page && !moving && !fullScreen && !startVisible && showing != null && engine.popup == null) {
                        AutofillBar(
                            surfaceState = engine.activeSurfaceId?.let { loginSurfaces[it] },
                            handedOffSave = handedOffSave,
                            onPickLogin = browser.passwords::pickLogin,
                            onAnswerSave = browser.passwords::answerSave,
                        )
                    }
                    if (frame != null) {
                        val drag = remember(currentGestures) { { currentGestures.value } }
                        Box(
                            Modifier.fillMaxWidth().height(barHeight)
                                .background(MaterialTheme.colorScheme.surfaceContainerLow)
                                .dragZoom(drag),
                        ) {
                            if (moving || level != ZoomLevel.Islands) {
                                TreeBar(
                                    count = frame?.openTabs ?: 0u,
                                    hasSession = showing?.tree != null,
                                    active = when {
                                        level == ZoomLevel.Flow -> BarDestination.Map
                                        tabs != null -> BarDestination.Tabs
                                        launching -> BarDestination.NewTab
                                        else -> null
                                    },
                                    onMap = {
                                        focus.clearFocus()
                                        dismiss()
                                        start = null
                                        when {
                                            level == ZoomLevel.Flow -> goTo(ZoomLevel.Page)
                                            showing?.tree == null -> showIslands.value()
                                            else -> goTo(ZoomLevel.Flow)
                                        }
                                    },
                                    onPlus = {
                                        if (launching) cancelStart()
                                        else beginStart(StartMode.NewTab)
                                    },
                                    onTabs = { if (tabs != null) dismiss() else openTabs() },
                                    modifier = if (moving) Modifier.graphicsLayer {
                                        alpha = (2f - motion.position).coerceIn(0f, 1f)
                                    }.clearAndSetSemantics {} else Modifier,
                                )
                            }
                            if (moving || level == ZoomLevel.Islands) {
                                IslandsBar(
                                    newSession = { beginStart(StartMode.NewTree) },
                                    openBookmarks = { openBookmarks() },
                                    modifier = if (moving) Modifier.zoomChrome(motion, ZoomLevel.Islands).clearAndSetSemantics {}
                                        else Modifier,
                                )
                            }
                        }
                    }
                }
                engine.popup?.let { activePopup ->
                    PopupOverlayChrome(
                        popup = activePopup,
                        layer = popups,
                        loginState = loginSurfaces[activePopup.surfaceId],
                        onPickLogin = browser.passwords::pickLogin,
                        onAnswerSave = browser.passwords::answerSave,
                        onClose = browser::closePopup,
                        onRetry = browser::retryPopup,
                    )
                }
                when (val openSheet = sheet) {
                    is ChromeSheet.Navigator, is ChromeSheet.OpenTabs, is ChromeSheet.Library -> Unit
                    is ChromeSheet.Bookmarks -> BookmarksSheet(
                        bookmarks = (panel as? PanelData.Bookmarks)?.list,
                        query = bookmarksQuery,
                        pictures = browser.pictures,
                        activeUndo = bookmarksSheetFeedback.undo,
                        notice = bookmarksSheetFeedback.notice,
                        onQueryChange = { bookmarksQuery = it },
                        dismiss = {
                            handoffBookmarksSheetFeedback()
                            dismiss()
                        },
                        onOpen = { bookmark ->
                            handoffBookmarksSheetFeedback()
                            pickOmnibox(openSheet.destination?.let { OmniboxPick.Navigate(bookmark.url, it) } ?: bookmark.open)
                        },
                        onBookmarkAction = { action ->
                            val prior = bookmarksSheetFeedback
                            val result = browser.sendResult(BrowserInput.Bookmark(action))
                            bookmarksSheetFeedback = bookmarksSheetFeedback.afterMutation(prior, result)
                            result
                        },
                        onUndo = { token ->
                            bookmarksSheetFeedback = bookmarksSheetFeedback.copy(undo = null)
                            browser.send(BrowserInput.Undo(token))
                        },
                        onDismissUndo = { token ->
                            bookmarksSheetFeedback = bookmarksSheetFeedback.copy(undo = null)
                            browser.send(BrowserInput.ForgetUndo(token))
                        },
                        onDismissNotice = {
                            bookmarksSheetFeedback = bookmarksSheetFeedback.copy(notice = null)
                        },
                    )
                    ChromeSheet.Passwords -> PasswordsSheet(
                        passwords = browser.passwords,
                        pictures = browser.pictures,
                        dismiss = dismiss,
                        onNotice = { message ->
                            snackbar.currentSnackbarData?.dismiss()
                            scope.launch { snackbar.showSnackbar(message) }
                        },
                        onDeleted = { undoToken ->
                            snackbar.currentSnackbarData?.dismiss()
                            scope.launch {
                                val result = snackbar.showSnackbar(
                                    "Password deleted",
                                    actionLabel = "Undo",
                                    duration = SnackbarDuration.Long,
                                )
                                if (result == SnackbarResult.ActionPerformed) {
                                    browser.passwords.undoDelete(undoToken)
                                        .onFailure { error ->
                                            snackbar.showSnackbar(error.message ?: "Could not restore password.")
                                        }
                                }
                            }
                        },
                    )
                    is ChromeSheet.Link -> LinkSheet(openSheet.offer, browser.pictures, dismiss) {
                        browser.send(BrowserInput.ChooseLink(openSheet.offer.id, it))
                    }
                    is ChromeSheet.Image -> ImageSheet(
                        offer = openSheet.offer,
                        pictures = browser.pictures,
                        dismiss = dismiss,
                        onOpen = { browser.send(BrowserInput.ChooseLink(openSheet.offer.id, LinkChoice.OPEN)) },
                        onNewTree = { browser.send(BrowserInput.ChooseLink(openSheet.offer.id, LinkChoice.NEW_TREE)) },
                        onDownload = { browser.downloadImage(openSheet.offer.page, openSheet.offer.url) },
                        onCopy = {
                            context.getSystemService(ClipboardManager::class.java)
                                ?.setPrimaryClip(ClipData.newPlainText("Image link", openSheet.offer.url))
                            snackbar.currentSnackbarData?.dismiss()
                            scope.launch { snackbar.showSnackbar("Image link copied") }
                        },
                        onShare = {
                            val share = Intent(Intent.ACTION_SEND)
                                .setType("text/plain")
                                .putExtra(Intent.EXTRA_TEXT, openSheet.offer.url)
                            try {
                                context.startActivity(Intent.createChooser(share, null))
                            } catch (_: ActivityNotFoundException) {
                            }
                        },
                    )
                    is ChromeSheet.Actions -> ActionSheetView(
                        sheet = openSheet.sheet,
                        onSession = { sheet = ChromeSheet.Session(it) },
                        pictures = browser.pictures,
                        dismiss = dismiss,
                        onPageAct = { page, act ->
                            dismiss()
                            browser.send(dispatchPageAction(page, act))
                        },
                        onTreeAct = { tree, act ->
                            when (val outcome = dispatchTreeAction(tree, act)) {
                                is TreeActionOutcome.OpenNote -> sheet = ChromeSheet.Note(outcome.tree, outcome.text)
                                is TreeActionOutcome.OpenRename -> sheet = ChromeSheet.Rename(outcome.tree, outcome.initialName)
                                is TreeActionOutcome.Send -> {
                                    dismiss()
                                    browser.send(outcome.input)
                                }
                            }
                        },
                    )
                    is ChromeSheet.Session -> SessionEditor(openSheet.tree, sessions, dismiss) {
                        dismiss()
                        browser.workspace(it)
                    }
                    is ChromeSheet.Note -> TreeNoteDialog(
                        initial = openSheet.text,
                        dismiss = dismiss,
                        save = { text ->
                            dismiss()
                            browser.send(BrowserInput.TreeAct(openSheet.tree, TreeAct.Note(text)))
                        },
                    )
                    is ChromeSheet.Rename -> RenameDialog(
                        initialName = openSheet.initialName,
                        dismiss = dismiss,
                        onSave = { name ->
                            dismiss()
                            browser.send(BrowserInput.TreeAct(openSheet.tree, TreeAct.Rename(name)))
                        },
                    )
                    ChromeSheet.Queue -> QueueSheet(
                        queue = (panel as? PanelData.Queue)?.queue,
                        pictures = browser.pictures,
                        dismiss = dismiss,
                        onOpen = { page ->
                            dismiss()
                            goTo(ZoomLevel.Page, page) {
                                if (showing?.page?.id != page || showing.status != Status.Ready) {
                                    openingPage = OpeningPage(page, showing)
                                }
                                browser.send(BrowserInput.OpenPage(page))
                            }
                        },
                        onQuick = { page, act ->
                            browser.send(BrowserInput.PageAct(page, act))
                        },
                    )
                    ChromeSheet.PageMenu -> showing?.let { current ->
                        PageMenuSheet(
                            showing = current,
                            loading = current.status is Status.Loading || engine.progress in 1..99,
                            dismiss = dismiss,
                            onViewAct = { act ->
                                browser.send(BrowserInput.ViewAct(current.view, act))
                            },
                            onSiteBlocking = { document, on ->
                                browser.send(BrowserInput.SetSiteBlocking(document, on))
                            },
                            onFind = { browser.openFind() },
                            onPin = { page -> dismiss(); setPin(page, !current.pinned) },
                            onCloseTab = { page -> dismiss(); browser.send(BrowserInput.CloseTab(page)) },
                            onNewSession = { beginStart(StartMode.NewTree) },
                            onHistory = { openLibrary(LibraryDestination.History) },
                            onElsewhere = { openLibrary(LibraryDestination.Elsewhere) },
                            onNewBranch = { beginStart(StartMode.Branch) },
                            onAddNote = {
                                dismiss()
                                browser.workspace(WorkspaceAction.CreateNote(AddressScope.ThisTree))
                            },
                            onAddImage = {
                                dismiss()
                                current.tree?.let { tree -> pickImage(AddressScope.Branch(tree.id, current.page?.id)) }
                            },
                            onCloseBranch = ::closeBranch,
                            onTree = { current.tree?.let { navigator(Panel.Navigator(it.id)) } },
                            onMap = { dismiss(); goTo(ZoomLevel.Flow) },
                            onLibrary = { dismiss(); showIslands.value() },
                            onBookmarks = { openBookmarks() },
                            onQueue = openQueue,
                            onPutAway = { current.tree?.let { dismiss(); browser.send(BrowserInput.TreeAct(it.id, TreeAct.Settle)) } },
                            onRememberSelection = { browser.captureSelectionNow() },
                            onReadSavedText = { pageId -> sheet = ChromeSheet.SavedText(pageId, null) },
                            onCopy = { url ->
                                context.getSystemService(ClipboardManager::class.java)
                                    ?.setPrimaryClip(ClipData.newPlainText("Link", url))
                                snackbar.currentSnackbarData?.dismiss()
                                scope.launch { snackbar.showSnackbar("Link copied") }
                            },
                            onShare = { url ->
                                val share = Intent(Intent.ACTION_SEND)
                                    .setType("text/plain")
                                    .putExtra(Intent.EXTRA_TEXT, url)
                                try {
                                    context.startActivity(Intent.createChooser(share, null))
                                } catch (_: ActivityNotFoundException) {
                                }
                            },
                            onDownloads = { sheet = ChromeSheet.Downloads },
                            onPasswords = { sheet = ChromeSheet.Passwords },
                            onSettings = { sheet = ChromeSheet.Settings },
                        )
                    }
                    ChromeSheet.Settings -> SettingsSheet(
                        browser = browser,
                        revision = frame?.revision ?: 0uL,
                        theme = themeMode,
                        blocking = frame?.blocking ?: BlockingState(on = true, detail = null),
                        captureEnabled = frame?.captureEnabled ?: true,
                        searchEngine = frame?.searchEngine ?: SearchEngine.Preset(SearchPreset.DUCK_DUCK_GO),
                        syncStatus = syncStatus,
                        autofillEnabled = passwordsState.autofillEnabled,
                        dismiss = dismiss,
                        onTheme = { mode -> browser.send(BrowserInput.Theme(mode)) },
                        onBlocking = { on -> browser.send(BrowserInput.SetBlocking(on)) },
                        onCaptureEnabled = { enabled -> browser.send(BrowserInput.SetCaptureEnabled(enabled)) },
                        onSearchEngine = { engine -> browser.send(BrowserInput.SetSearchEngine(engine)) },
                        onSync = { sheet = ChromeSheet.Sync },
                        onDownloads = { sheet = ChromeSheet.Downloads },
                        onPasswords = { sheet = ChromeSheet.Passwords },
                        onClearBrowsingData = { sheet = ChromeSheet.ClearBrowsingData },
                    )
                    ChromeSheet.ClearBrowsingData -> ClearBrowsingDataSheet(
                        dismiss = dismiss,
                        onClear = { selection ->
                            dismiss()
                            browser.clearBrowsingData(selection) { notice ->
                                snackbar.currentSnackbarData?.dismiss()
                                scope.launch { snackbar.showSnackbar(notice) }
                            }
                        },
                    )
                    ChromeSheet.Downloads -> {
                        val downloadsPanel = panel as? PanelData.Downloads
                        DownloadsSheet(
                            activeDownloads = activeDownloads,
                            downloads = downloadsPanel?.entries,
                            dismiss = dismiss,
                            onCancelActive = browser::cancelDownload,
                            onOpen = { entry ->
                                scope.launch {
                                    openDownloadFile(context, entry)?.let { message ->
                                        snackbar.currentSnackbarData?.dismiss()
                                        snackbar.showSnackbar(message)
                                    }
                                }
                            },
                            onShare = { entry ->
                                scope.launch {
                                    shareDownloadFile(context, entry)?.let { message ->
                                        snackbar.currentSnackbarData?.dismiss()
                                        snackbar.showSnackbar(message)
                                    }
                                }
                            },
                            onRemove = browser::removeDownload,
                        )
                    }
                    is ChromeSheet.SavedText -> {
                        val savedPanel = (panel as? PanelData.SavedText)?.takeIf {
                            it.page == openSheet.page && it.requested == openSheet.capture
                        }
                        SavedTextSheet(
                            view = savedPanel?.view,
                            loading = savedPanel == null,
                            dismiss = dismiss,
                            onSelectCapture = { captureId ->
                                sheet = ChromeSheet.SavedText(openSheet.page, captureId)
                            },
                            onCopy = { text ->
                                context.getSystemService(ClipboardManager::class.java)
                                    ?.setPrimaryClip(ClipData.newPlainText("Saved text", text))
                                snackbar.currentSnackbarData?.dismiss()
                                scope.launch { snackbar.showSnackbar("Saved text copied") }
                            },
                            onOpenLive = { captureId ->
                                browser.send(BrowserInput.OpenSavedLive(captureId))
                            },
                        )
                    }
                    ChromeSheet.Sync -> SyncSheet(
                        status = syncStatus,
                        requestError = error,
                        server = syncServer,
                        email = syncEmail,
                        authMode = syncAuthMode,
                        onServerChange = { syncServer = it },
                        onEmailChange = { syncEmail = it },
                        onModeChange = { syncAuthMode = it },
                        onBack = { sheet = ChromeSheet.Settings },
                        dismiss = dismiss,
                        onRequest = browser::sync,
                        previewCode = browser::previewSyncCode,
                        onCopySecret = browser.passwords::copySecret,
                    )
                    null -> Unit
                }
                engine.prompt?.let { activePrompt ->
                    SitePermissionDialog(
                        prompt = activePrompt,
                        onAnswer = { allow -> browser.answerPrompt(activePrompt.id, allow) },
                    )
                }
                engine.dialog?.let { activeDialog ->
                    WebDialogModal(
                        dialog = activeDialog,
                        onAnswer = { answer -> browser.answerDialog(activeDialog.id, answer) },
                    )
                }
            }
        }
    }
}

@Composable
private fun MapHeader(
    title: String,
    visits: Int,
    back: () -> Unit,
    islands: () -> Unit,
    waiting: Int,
    onWaiting: () -> Unit,
    onNext: () -> Unit,
    onActions: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Row(
        modifier.fillMaxWidth().height(MapHeaderHeight).background(colors.surfaceContainerLow).padding(horizontal = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        MarkButton(Glyph.Back, "Back", back)
        Row(
            Modifier.weight(1f).heightIn(min = 48.dp).clickable(onClickLabel = "Show Islands", onClick = islands),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ShortLabel(title, if (visits == 1) "Map · 1 visit" else "Map · $visits visits", Modifier.weight(1f))
            Mark(Glyph.Down, 18.dp, colors.onSurfaceVariant)
        }
        if (waiting > 0) {
            Box(
                Modifier.heightIn(min = 48.dp).combinedClickable(
                    onClick = onWaiting, onLongClick = onNext, onLongClickLabel = "Open next waiting page",
                ).padding(horizontal = 8.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text("Waiting · $waiting", style = MaterialTheme.typography.labelLarge, color = colors.primary, maxLines = 1)
            }
        }
        if (onActions != null) MarkButton(Glyph.More, "Session actions", onActions)
    }
}

@Composable
private fun IslandsBar(
    newSession: () -> Unit,
    openBookmarks: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Row(
        modifier.fillMaxSize().padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BarChip("Bookmarks", openBookmarks) { Text("★", style = MaterialTheme.typography.titleLarge) }
        Surface(
            onClick = newSession,
            modifier = Modifier.weight(1f).height(48.dp),
            color = colors.surfaceContainerHigh,
            shape = RoundedCornerShape(18.dp),
        ) {
            Box(Modifier.padding(horizontal = 14.dp), contentAlignment = Alignment.CenterStart) {
                Text("Search or start a tree", style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        BarChip("New tree", newSession) { Mark(Glyph.Plus, 26.dp, colors.primary) }
    }
}

@Composable
private fun BarChip(label: String, click: () -> Unit, content: @Composable () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(
        onClick = click,
        modifier = Modifier.size(48.dp).semantics { contentDescription = label },
        color = colors.primaryContainer,
        contentColor = colors.onPrimaryContainer,
        shape = RoundedCornerShape(14.dp),
    ) {
        Box(contentAlignment = Alignment.Center) { content() }
    }
}
