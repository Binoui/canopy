package dev.binoui.canopy

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.os.Build
import androidx.activity.compose.LocalActivity
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusManager
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalFocusManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import uniffi.canopy_android.ActionSheet
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.CaptureId
import uniffi.canopy_android.ChromeEffect
import uniffi.canopy_android.FlowCard
import uniffi.canopy_android.ImageOffer
import uniffi.canopy_android.LinkOffer
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.PageAct
import uniffi.canopy_android.PageId
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status
import uniffi.canopy_android.TreeAct
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.Undo
import uniffi.canopy_android.ViewAct
import uniffi.canopy_android.ViewKey
import uniffi.canopy_android.WorkspaceAction

internal sealed interface ChromeSheet {
    data class Link(val offer: LinkOffer) : ChromeSheet
    data class Image(val offer: ImageOffer) : ChromeSheet
    data class Actions(val sheet: ActionSheet) : ChromeSheet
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

/** What stands beside the pane. */
internal enum class Place { Page, Map, History, NewPage }

/** Where the reader is: at the page on its way, or else at the one that is shown. */
internal val Showing.here: PageId? get() = opening ?: page?.id

/** Whether [page] is there already, or on its way. One that failed can be tried again. */
internal fun Showing?.standsAt(page: PageId) = this != null && here == page && status !is Status.Failed

/** A page that is on its way, and what was there before it. */
internal data class OpeningPage(val target: PageId, val from: Showing?)

/** Everything around the page, and the ways from one place to the next. */
@Stable
internal class Chrome(
    val browser: BrowserController,
    val snackbar: SnackbarHostState,
    val pickImage: (AddressScope) -> Unit,
    private val activity: Activity,
    private val focus: FocusManager,
    private val scope: CoroutineScope,
    start: MutableState<StartRequest?>,
    level: MutableState<ZoomLevel>,
    history: MutableState<Boolean>,
    paneHidden: MutableState<Boolean>,
) {
    val pane = PaneState()
    var pageBounds = Rect.Zero
    var splitRoom by mutableStateOf(false)
    var split by mutableStateOf<NoteSplit?>(null)
        private set

    fun openBeside(page: PageId) {
        if (!splitRoom || moving || showing?.page?.isNative != false) return
        toPage()
        closePane()
        browser.stopFind()
        split = NoteSplit(page, Side.Note)
    }

    fun focusSide(side: Side) {
        val note = split ?: return
        if (note.focus == side) return
        focus.clearFocus()
        split = note.copy(focus = side)
    }

    fun closeSplit() {
        focus.clearFocus()
        split = null
    }

    val slide = PaneSlide(scope)
    val motion = ZoomMotion(scope)

    /** What the New page screen is making, or null when it is not open. */
    var start by start
    var level by level
    var history by history

    /** Whether the docked pane is put away. */
    var paneHidden by paneHidden

    /** Whether the window has room for the pane beside the page. */
    var docked by mutableStateOf(false)
    var sheet by mutableStateOf<ChromeSheet?>(null)
    var opening by mutableStateOf<OpeningPage?>(null)

    /** The map as it was moved, or null while it still centres on the page being read. */
    var mapView by mutableStateOf<MapView?>(null)
    var treeMap by mutableStateOf<TreeId?>(null)
    private var binding: Pair<ShelfPin.Site, ViewKey>? = null
    var mapRoom by mutableStateOf<MapRoom?>(null)

    var bookmarksQuery by mutableStateOf("")
    var bookmarksFeedback by mutableStateOf(BookmarksSheetFeedback())

    /** Whether Back opened the pane because there was nothing further back. The next one leaves. */
    var leaves by mutableStateOf(false)
    private var systemBack = false

    val showing get() = browser.frame.value?.showing
    val moving get() = motion.scene != null

    fun place(showing: Showing?): Place = when {
        start != null -> Place.NewPage
        history -> Place.History
        showing == null -> Place.NewPage
        level == ZoomLevel.Map && showing.tree != null -> Place.Map
        else -> Place.Page
    }

    fun say(message: String) {
        snackbar.currentSnackbarData?.dismiss()
        scope.launch { snackbar.showSnackbar(message) }
    }

    fun offerUndo(message: String, undo: suspend () -> Unit, forget: () -> Unit = {}) {
        snackbar.currentSnackbarData?.dismiss()
        scope.launch {
            when (snackbar.showSnackbar(message, "Undo", duration = SnackbarDuration.Long)) {
                SnackbarResult.ActionPerformed -> undo()
                SnackbarResult.Dismissed -> forget()
            }
        }
    }

    private fun offerUndo(undo: Undo) = offerUndo(
        undo.message, { browser.send(BrowserInput.Undo(undo.token)) }, { browser.send(BrowserInput.ForgetUndo(undo.token)) },
    )

    fun copy(label: String, text: String, said: String) {
        activity.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(ClipData.newPlainText(label, text))
        // From Android 13 the system shows what was copied, over the same corner.
        if (Build.VERSION.SDK_INT < 33) say(said)
    }

    fun share(text: String) {
        val share = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text)
        try {
            activity.startActivity(Intent.createChooser(share, null))
        } catch (_: ActivityNotFoundException) {
            say("No app can share this.")
        }
    }

    fun openPane(leaves: Boolean = false) {
        focus.clearFocus()
        browser.stopFind()
        this.leaves = leaves
        slide.move(true)
    }

    /** Slides the page back over the pane. A docked one stays as it is. */
    fun closePane() {
        focus.clearFocus()
        slide.move(false)
    }

    /** Opens the New page screen. */
    fun begin(request: StartRequest) {
        if (moving) return
        focusSide(Side.Page)
        browser.stopFind()
        snackbar.currentSnackbarData?.dismiss()
        sheet = null
        start = request
        closePane()
    }

    fun cancelStart() {
        focus.clearFocus()
        start = null
    }

    fun toggleStart() {
        if (start == null || start?.mode == StartMode.Edit) begin(StartRequest(StartMode.Tree)) else cancelStart()
    }

    private fun toPage() {
        focusSide(Side.Page)
        start = null
        history = false
        sheet = null
        if (!moving) arrive(ZoomLevel.Page)
    }

    /** Reads an open page. */
    fun select(page: PageId) {
        if (moving) return
        toPage()
        closePane()
        if (split?.page == page && splitRoom) {
            focusSide(Side.Note)
            return
        }
        if (!showing.standsAt(page)) browser.send(BrowserInput.SelectTab(page))
    }

    fun openPin(pin: ShelfPin, saved: Boolean = false) {
        if (moving) return
        val context = browser.pane.value?.full ?: return
        val action = context.action(pin, showing?.tree?.id, showing?.page, place(showing) == Place.Map, treeMap)
        closePane()
        when (action) {
            PinAction.Return -> return goTo(ZoomLevel.Page)
            PinAction.ShowMap -> {
                treeMap = (pin as? ShelfPin.Tree)?.id
                mapView = null
                return showMap()
            }
            PinAction.Resume, PinAction.SavedAddress -> Unit
        }
        scope.launch {
            val input = when (pin) {
                is ShelfPin.Tree -> BrowserInput.OpenTree(pin.id, null)
                is ShelfPin.Session -> {
                    val tree = browser.readWorkspace { sessionPinTree(pin.id) }
                        .getOrElse { say(it.message ?: "Could not read the session."); return@launch }
                    if (tree == null) {
                        say("This session is no longer available.")
                        return@launch
                    }
                    BrowserInput.OpenTree(tree, null)
                }
                is ShelfPin.Site -> {
                    val linked = context.groups.any { it.tree.id == pin.tree }
                    val page = if (!linked) null else browser.readWorkspace {
                        sitePinPage(pin.tree, pin.address, saved || action == PinAction.SavedAddress)
                    }.getOrElse { say(it.message ?: "Could not read this site."); return@launch }
                    if (page != null) BrowserInput.OpenPage(page)
                    else {
                        val destination = if (linked) AddressScope.Branch(pin.tree, null) else AddressScope.NewTree
                        BrowserInput.Pick(OmniboxPick.Navigate(pin.address, destination))
                    }
                }
            }
            if (pin !in browser.shelf.pins) return@launch
            val previous = showing?.view
            browser.sendResult(input).getOrElse {
                say(it.message ?: "This pin is no longer available.")
                return@launch
            }
            if (pin is ShelfPin.Site && input is BrowserInput.Pick) {
                val started = showing ?: return@launch
                if (started.view != previous && (started.status as? Status.Loading)?.url == pin.address) {
                    binding = pin to started.view
                }
            }
        }
    }

    fun bindPin(showing: Showing?) {
        val (pin, view) = binding ?: return
        if (showing?.view == view && showing.status is Status.Loading) return
        binding = null
        if (showing?.view == view && showing.status == Status.Ready && showing.page?.site == pin.label) {
            showing.tree?.id?.let { if (pin.tree != it) browser.shelf.relink(pin, it) }
        }
    }

    fun showHistory() {
        if (moving) return
        focusSide(Side.Page)
        browser.stopFind()
        start = null
        arrive(ZoomLevel.Page)
        history = true
        closePane()
    }

    fun showMap() {
        if (moving || showing?.tree == null) return
        focusSide(Side.Page)
        browser.stopFind()
        val slides = slide.visible
        start = null
        history = false
        closePane()
        // The page is already moving, back over the pane.
        if (slides) {
            mapView = null
            level = ZoomLevel.Map
        } else goTo(ZoomLevel.Map)
    }

    fun toggleMap() {
        if (place(showing) == Place.Map) goTo(ZoomLevel.Page) else showMap()
    }

    /** Sets the map up to grow out of the page, or a page out of its card on the map. */
    fun freeze(page: PageId? = null): Boolean {
        val room = mapRoom ?: return false
        val showing = showing ?: return false
        val map = browser.map.value?.takeIf { it.tree == showing.tree?.id }?.scoped(treeMap) ?: return false
        val card = map.cards.find { if (page == null) it.here else it.visit == page } ?: return false
        val live = if (card.visit == showing.page?.id) browser.capturePage() else null
        val placement = MapPlacement(map, room)
        val picture = live ?: browser.pictures.cachedPage(card.visit)
        motion.start(ZoomScene(placement, placement.clamp(mapView ?: placement.home), card, picture), level)
        return true
    }

    /** Follows a finger between the page and the map, when it is [free] to. */
    fun zooms(free: Boolean) = ZoomGestures(
        start = { at ->
            val ready = free && !moving && freeze()
            if (ready) motion.begin(at)
            ready
        },
        move = motion::move,
        release = { at, canceled -> motion.release(at, canceled, ::arrive) },
    )

    fun arrive(level: ZoomLevel) {
        this.level = level
        if (level == ZoomLevel.Page) {
            mapView = null
            treeMap = null
        }
    }

    fun goTo(target: ZoomLevel, page: PageId? = null, then: () -> Unit = {}) {
        if (moving) return
        val done = { level: ZoomLevel ->
            arrive(level)
            then()
        }
        if (target != level && freeze(page)) motion.settle(target, done) else done(target)
    }

    /** Opens a card of the map, which may stand for a page that was closed. */
    fun open(card: FlowCard) {
        goTo(ZoomLevel.Page, card.visit) {
            val showing = showing
            if (showing.standsAt(card.visit)) return@goTo
            opening = OpeningPage(card.visit, showing)
            browser.send(if (card.open) BrowserInput.OpenPage(card.visit) else BrowserInput.OpenTree(card.tree, card.visit))
        }
    }

    fun openWaiting(page: PageId) {
        toPage()
        opening = OpeningPage(page, showing)
        browser.send(BrowserInput.OpenPage(page))
    }

    /** Asks something of the page being read. */
    fun act(act: ViewAct) {
        showing?.let { browser.send(BrowserInput.ViewAct(it.view, act)) }
    }

    fun close(page: PageId) {
        if (split?.page == page) {
            browser.saveActiveNote()
            closeSplit()
        }
        browser.send(BrowserInput.CloseTab(page))
    }

    fun closeTree(tree: TreeId) {
        browser.saveActiveNote()
        browser.send(BrowserInput.TreeAct(tree, TreeAct.Settle))
    }

    fun pin(page: PageId, on: Boolean) = browser.send(BrowserInput.PageAct(page, if (on) PageAct.KEEP else PageAct.UNKEEP))

    fun addNote(tree: TreeId, parent: PageId?) = browser.workspace(WorkspaceAction.CreateNote(AddressScope.Branch(tree, parent)))

    /** Makes a tab of the copied image, or hands copied text to [write]. */
    fun paste(destination: AddressScope, write: (String) -> Unit) {
        scope.launch {
            copiedImage(activity, destination).onSuccess { image ->
                val text = copiedText(activity)
                if (image != null) browser.workspace(image) else if (text.isBlank()) say("Nothing to paste.") else write(text)
            }.onFailure { say(it.message ?: "Could not read the copied image.") }
        }
    }

    fun openBookmarks(destination: AddressScope?) {
        if (moving) return
        bookmarksQuery = ""
        bookmarksFeedback = BookmarksSheetFeedback()
        sheet = ChromeSheet.Bookmarks(destination)
    }

    /** Closes the bookmarks and lets what they still offer to undo outlive them. */
    fun closeBookmarks() {
        val (next, undo) = bookmarksFeedback.takeForClose()
        bookmarksFeedback = next
        sheet = null
        if (undo != null) offerUndo(undo)
    }

    /** Goes back within the tree. Only the system's Back may lead out of the app. */
    fun back(system: Boolean) {
        systemBack = system
        opening = null
        browser.back()
    }

    /** Follows what the browser asks of the screen. */
    suspend fun follow() = browser.chrome.collect { effect ->
        val reading = place(showing) == Place.Page && !moving && !slide.open
        when (effect) {
            is ChromeEffect.LinkSheet -> if (reading && sheet == null) sheet = ChromeSheet.Link(effect.offer)
            is ChromeEffect.ImageSheet -> if (reading && sheet == null) sheet = ChromeSheet.Image(effect.offer)
            is ChromeEffect.Actions -> if (!moving) sheet = ChromeSheet.Actions(effect.sheet)
            is ChromeEffect.SavedText -> if (!moving) sheet = ChromeSheet.SavedText(effect.page, effect.capture)
            is ChromeEffect.Undoable -> {
                if (sheet is ChromeSheet.Bookmarks) bookmarksFeedback = bookmarksFeedback.withUndoable(effect.undo)
                else offerUndo(effect.undo)
            }
            is ChromeEffect.Notice -> {
                if (sheet is ChromeSheet.Bookmarks) bookmarksFeedback = bookmarksFeedback.withNotice(effect.message)
                else say(effect.message)
            }
            ChromeEffect.LaterRefused -> say("The page changed. Link wasn’t saved.")
            is ChromeEffect.Reading -> {
                // Undoing a close in the open pane brings a page back without leaving the pane.
                if (!slide.open) toPage()
                val showing = showing
                if (showing?.page?.id != effect.page || showing.status != Status.Ready) opening = OpeningPage(effect.page, showing)
            }
            ChromeEffect.EnterPage -> {
                motion.cancel()
                toPage()
                opening = null
                browser.stopFind()
                browser.closePopup()
                closePane()
            }
            ChromeEffect.AtTreeStart -> when {
                !docked -> openPane(leaves = systemBack)
                systemBack -> activity.moveTaskToBack(true)
                else -> say("This is where the tree starts.")
            }
        }
    }
}

@Composable
internal fun rememberChrome(browser: BrowserController): Chrome {
    val activity = checkNotNull(LocalActivity.current)
    val focus = LocalFocusManager.current
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val pickImage = rememberImagePicker(browser) { message -> scope.launch { snackbar.showSnackbar(message) } }
    val start = rememberSaveable(stateSaver = StartRequest.saver) { mutableStateOf<StartRequest?>(null) }
    val level = rememberSaveable { mutableStateOf(ZoomLevel.Page) }
    val history = rememberSaveable { mutableStateOf(false) }
    val paneHidden = rememberSaveable { mutableStateOf(false) }
    val chrome = remember(browser) { Chrome(browser, snackbar, pickImage, activity, focus, scope, start, level, history, paneHidden) }
    LaunchedEffect(chrome) { chrome.follow() }
    return chrome
}

internal enum class PopupBack { None, History, Close }

internal enum class BackAction {
    DismissSheet, PopupBack, ClosePopup, Wait, StopTyping, ClosePane, CancelStart, CloseFind, CloseHistory, ZoomToPage, CloseSplit, PageBack,

    /** Nothing is left to go back from, so the system leaves the app. */
    Leave,
}

/** What Back does, from what lies on top to what lies beneath. */
internal fun decideBack(
    place: Place,
    sheetOpen: Boolean = false,
    popup: PopupBack = PopupBack.None,
    moving: Boolean = false,
    paneTyping: Boolean = false,
    paneOpen: Boolean = false,
    paneLeaves: Boolean = false,
    starting: Boolean = false,
    findOpen: Boolean = false,
    split: Boolean = false,
): BackAction = when {
    sheetOpen -> BackAction.DismissSheet
    popup == PopupBack.History -> BackAction.PopupBack
    popup == PopupBack.Close -> BackAction.ClosePopup
    moving -> BackAction.Wait
    paneTyping -> BackAction.StopTyping
    paneOpen -> if (paneLeaves) BackAction.Leave else BackAction.ClosePane
    place == Place.NewPage -> if (starting) BackAction.CancelStart else BackAction.Leave
    place == Place.History -> BackAction.CloseHistory
    place == Place.Map -> BackAction.ZoomToPage
    findOpen -> BackAction.CloseFind
    split -> BackAction.CloseSplit
    else -> BackAction.PageBack
}
