package dev.binoui.canopy

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Rect
import android.net.Uri
import android.net.http.SslError
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.os.SystemClock
import android.view.ActionMode
import android.view.KeyEvent
import android.view.Menu
import android.view.MenuItem
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.webkit.GeolocationPermissions
import android.webkit.HttpAuthHandler
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.MimeTypeMap
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.annotation.MainThread
import androidx.webkit.Navigation
import androidx.webkit.NavigationListener
import androidx.webkit.Page
import androidx.webkit.UserAgentMetadata
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.util.IdentityHashMap
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.roundToLong
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.CaptureKind
import uniffi.canopy_android.CaptureTicket
import uniffi.canopy_android.Decision
import uniffi.canopy_android.DocumentKey
import uniffi.canopy_android.EngineEffect
import uniffi.canopy_android.EngineFailure
import uniffi.canopy_android.EngineHistory
import uniffi.canopy_android.NavigationEvent
import uniffi.canopy_android.Observation
import uniffi.canopy_android.Operation
import uniffi.canopy_android.PopupOpener
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status
import uniffi.canopy_android.ViewKey
import uniffi.canopy_android.captureScript
import uniffi.canopy_android.decide

private const val REMEMBER_SELECTION_MENU_ID = 0x43414E50

internal fun shouldDeliverCapture(
    alive: Boolean,
    startEpoch: Long,
    currentEpoch: Long,
    expectedUrl: String?,
    currentUrl: String?,
): Boolean = alive && startEpoch == currentEpoch && expectedUrl != null && currentUrl == expectedUrl

internal data class EngineChrome(
    val progress: Int = 100,
    val find: FindState? = null,
    val popup: PopupChrome? = null,
    val prompt: SitePrompt? = null,
    val dialog: WebDialog? = null,
    val activeSurfaceId: Long? = null,
)

@MainThread
internal class WebViewHost(
    private val container: FrameLayout,
    private val popupsLayer: FrameLayout,
    private val pictures: MapPictures,
    private val fullscreen: FullscreenVideo,
    private val port: ActivityPort,
    private val downloads: Downloads,
    private val logins: LoginSurfaceRegistry,
    private val blocksSubresource: SubresourceBlocker = { _, _, _, _, _ -> false },
    private val onChrome: (EngineChrome) -> Unit = {},
    private val send: (BrowserInput) -> Unit,
) {
    private val main = Handler(Looper.getMainLooper())
    private val views = mutableMapOf<ViewKey, MountedView>()
    private var popupChrome: PopupChrome? = null
    private var promptChrome: SitePrompt? = null
    private var dialogChrome: WebDialog? = null
    private val requests = PageRequests(
        port = port,
        isVisible = { it == visible },
        publish = { prompt ->
            promptChrome = prompt
            publishChrome()
        },
    )
    private val dialogs: WebDialogs = WebDialogs(
        isOwnerActive = { owner ->
            when (owner) {
                is DialogOwner.Page -> owner.view == visible && views[owner.view]?.slot?.alive == true
                is DialogOwner.Popup -> popups.isActive(owner.id)
            }
        },
        publish = { dialog ->
            dialogChrome = dialog
            publishChrome()
        },
    )
    private val popups: PopupOverlay = PopupOverlay(
        layer = popupsLayer,
        main = main,
        requests = requests,
        dialogs = dialogs,
        downloads = downloads,
        logins = logins,
        blocksSubresource = blocksSubresource,
        asPage = { from, url ->
            views[from.view]?.slot?.emit(BrowserInput.PageAsked(from, url))
        },
        publish = { chrome ->
            popupChrome = chrome
            publishChrome()
        },
    )
    private val find = FindSession()
    private var visible: ViewKey? = null
    private var showing: Showing? = null
    private var activityVisible = false
    private var darkPages = false

    fun run(effect: EngineEffect) {
        when (effect) {
            is EngineEffect.Mount -> views.getOrPut(effect.view) { MountedView(effect.view) }
            is EngineEffect.Retire -> retire(effect.view)
            is EngineEffect.Issue -> {
                if (effect.view == visible) capture()
                val mounted = views[effect.view]
                if (mounted == null) {
                    send(BrowserInput.Issued(effect.view, effect.id, false))
                } else {
                    if (effect.operation is Operation.LoadUrl) {
                        mounted.blocking.seed(effect.operation.url)
                    }
                    mounted.updateProgress(0)
                    val accepted = mounted.slot.issue(effect.id, effect.operation)
                    if (accepted) mounted.advanceNavEpoch()
                    else mounted.updateProgress(mounted.webView.progress)
                }
            }
            is EngineEffect.Stop -> {
                views[effect.view]?.let { mounted ->
                    mounted.slot.stop()
                    mounted.updateProgress(100)
                }
            }
            is EngineEffect.Configure -> {
                views[effect.view]?.configure(effect.desktop)
            }
            is EngineEffect.Capture -> {
                views[effect.ticket.document.view]?.runCapture(effect.ticket, effect.kind)
            }
            is EngineEffect.Show -> {
                if (effect.view == visible) return
                capture()
                saveScroll()
                if (find.open) applyFind(find.close())
                visible?.let { previous ->
                    fullscreen.hide(previous)
                    popups.closeFor(previous)
                    requests.retire(previous)
                    dialogs.cancelOwner(DialogOwner.Page(previous))
                    views[previous]?.let { prev ->
                        prev.setVisible(false)
                        prev.webView.visibility = View.INVISIBLE
                    }
                }
                visible = effect.view
                views[effect.view]?.let { mounted ->
                    mounted.webView.visibility = View.VISIBLE
                    mounted.setVisible(true)
                    mounted.sampleProgress()
                }
                publishChrome()
            }
            is EngineEffect.ScrollTo -> views[effect.view]?.scrollTo(effect.y)
            is EngineEffect.ForgetPages -> pictures.removePages(effect.pages)
        }
    }

    fun present(showing: Showing?) {
        val previous = this.showing
        this.showing = showing
        if (find.open) {
            val documentChanged = showing == null ||
                showing.view != visible ||
                showing.document != previous?.document ||
                showing.status is Status.Failed
            if (documentChanged) stopFind()
        }
    }

    fun openFind() {
        val mounted = visible?.let { views[it] } ?: return
        applyFind(find.open(), mounted.webView)
    }

    fun find(query: String) {
        val mounted = visible?.let { views[it] } ?: return
        applyFind(find.updateQuery(query), mounted.webView)
    }

    fun findNext(forward: Boolean) {
        if (!find.canStep()) return
        visible?.let { views[it]?.webView }?.findNext(forward)
    }

    fun stopFind() {
        if (!find.open) return
        applyFind(find.close())
    }

    fun capture(): Bitmap? {
        val current = showing?.takeIf { it.view == visible && it.status == Status.Ready && it.document != null } ?: return null
        val page = current.page ?: return null
        val mounted = views[current.view] ?: return null
        val view = mounted.webView
        if (view.width <= 0 || view.height <= 0) return null
        if (view.url != page.url && mounted.startedUrl != page.url) return null
        val scale = min(1f, 360f / maxOf(view.width.toFloat(), view.height * 0.6f))
        val bitmap = Bitmap.createBitmap(
            (view.width * scale).roundToInt().coerceAtLeast(1),
            (view.height * scale).roundToInt().coerceAtLeast(1),
            Bitmap.Config.ARGB_8888,
        )
        bitmap.eraseColor(Color.WHITE)
        val canvas = Canvas(bitmap)
        canvas.scale(scale, scale)
        view.draw(canvas)
        pictures.savePage(page.id, bitmap)
        return bitmap
    }

    fun saveScroll() {
        visible?.let { views[it]?.saveScroll() }
    }

    fun captureSelectionNow() {
        visible?.let { views[it]?.captureSelectionNow() }
    }

    fun whenPageDrawn(ready: () -> Unit) {
        val key = visible ?: return
        val mounted = views[key] ?: return
        mounted.webView.postVisualStateCallback(SystemClock.uptimeMillis(), object : WebView.VisualStateCallback() {
            override fun onComplete(requestId: Long) {
                if (visible == key && mounted.slot.alive) ready()
            }
        })
    }

    fun setForeground(foreground: Boolean) {
        activityVisible = foreground
        views.values.forEach { it.setForeground(foreground) }
        popups.setForeground(foreground)
    }

    fun updateAppearance(dark: Boolean) {
        darkPages = dark
        views.values.forEach { it.webView.updateAppearance(dark) }
        popups.updateAppearance(dark)
    }

    private fun WebView.updateAppearance(dark: Boolean) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
            WebSettingsCompat.setAlgorithmicDarkeningAllowed(settings, dark)
        }
    }

    @Suppress("DEPRECATION")
    fun pageAtMinimumScale(): Boolean = visible?.let { views[it]?.webView?.canZoomOut() } == false

    fun pageAtScrollTop(): Boolean = visible?.let { key ->
        views[key]?.webView?.let { view -> view.scrollY == 0 && !view.canScrollVertically(-1) }
    } == true

    fun back() {
        visible?.let { views[it]?.slot?.back() }
    }

    fun popupBack(): Boolean = popups.back()

    fun closePopup() {
        popups.close()
    }

    fun retryPopup() {
        popups.retry()
    }

    fun answerPrompt(id: Long, allow: Boolean) {
        requests.answer(id, allow)
    }

    fun answerDialog(id: Long, answer: WebDialogAnswer) {
        dialogs.answer(id, answer)
    }

    fun activeUserAgent(): String? = visible?.let { views[it]?.webView?.settings?.userAgentString }

    fun clearCache(): Boolean {
        val live = views.values.firstOrNull()?.webView
        if (live != null) {
            live.clearCache(true)
            return true
        }
        if (popups.clearCache()) {
            return true
        }
        val temporary = WebView(container.context)
        try {
            temporary.clearCache(true)
        } finally {
            temporary.destroy()
        }
        return true
    }

    fun close() {
        popups.close()
        popupChrome = null
        requests.close()
        promptChrome = null
        dialogs.close()
        dialogChrome = null
        if (find.open) find.close()
        views.keys.toList().forEach(::retire)
        onChrome(EngineChrome())
    }

    private fun applyFind(command: FindCommand, view: WebView? = visible?.let { views[it]?.webView }) {
        when (command) {
            FindCommand.None -> Unit
            FindCommand.Clear -> view?.clearMatches()
            is FindCommand.Search -> view?.findAllAsync(command.query)
        }
        publishChrome()
    }

    private fun publishChrome() {
        val active = visible?.let { views[it] }
        val progress = active?.progress ?: 100
        onChrome(
            EngineChrome(
                progress = progress,
                find = find.state(),
                popup = popupChrome,
                prompt = promptChrome,
                dialog = dialogChrome,
                activeSurfaceId = active?.surfaceId,
            ),
        )
    }

    private fun retire(key: ViewKey) {
        val mounted = views.remove(key) ?: return
        fullscreen.hide(key)
        popups.closeFor(key)
        requests.retire(key)
        dialogs.cancelOwner(DialogOwner.Page(key))
        mounted.detachMedia()
        logins.unregisterSurface(mounted.surfaceId, mounted.webView)
        mounted.advanceNavEpoch()
        mounted.slot.retire()
        if (visible == key) {
            if (find.open) applyFind(find.close(), mounted.webView)
            visible = null
            publishChrome()
        }
        container.removeView(mounted.webView)
        mounted.webView.destroy()
    }

    private inner class MountedView(private val key: ViewKey) {
        val surfaceId = logins.allocateSurfaceId()
        private val configuration = ViewConfiguration.get(container.context)
        private val slopSquared = configuration.scaledTouchSlop.toFloat().let { it * it }
        private var tap: TouchDown? = null
        var startedUrl: String? = null
            private set
        private var committedUrl: String? = null
        private var scale = container.resources.displayMetrics.density
        var progress = 100
            private set
        private var desktop = false
        private var navEpoch = 0L

        fun advanceNavEpoch() {
            navEpoch++
        }

        inner class ObservingWebView : WebView(container.context), PageEngine {
            override fun url(): String? = super.getUrl()

            override fun history(): EngineHistory {
                val history = copyBackForwardList()
                return EngineHistory(
                    List(history.size) { history.getItemAtIndex(it).url },
                    history.currentIndex,
                )
            }

            override fun startActionMode(callback: ActionMode.Callback?): ActionMode? =
                super.startActionMode(callback?.let(::wrapSelectionActionMode))

            override fun startActionMode(callback: ActionMode.Callback?, type: Int): ActionMode? =
                super.startActionMode(callback?.let(::wrapSelectionActionMode), type)

            override fun dispatchTouchEvent(event: MotionEvent): Boolean {
                when (event.actionMasked) {
                    MotionEvent.ACTION_DOWN -> tap = TouchDown(event.x, event.y, event.eventTime)
                    MotionEvent.ACTION_MOVE -> if (tap?.contains(event, slopSquared) == false) tap = null
                    MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_CANCEL -> tap = null
                    MotionEvent.ACTION_UP -> {
                        val down = tap
                        tap = null
                        if (down != null && down.contains(event, slopSquared) &&
                            event.eventTime - down.time < ViewConfiguration.getLongPressTimeout()
                        ) {
                            capture()
                            observe(Observation.Press)
                        }
                    }
                }
                return super.dispatchTouchEvent(event)
            }

            override fun overScrollBy(
                deltaX: Int,
                deltaY: Int,
                scrollX: Int,
                scrollY: Int,
                scrollRangeX: Int,
                scrollRangeY: Int,
                maxOverScrollX: Int,
                maxOverScrollY: Int,
                isTouchEvent: Boolean,
            ): Boolean {
                if (key == visible) {
                    (container as? PullToRefreshFrameLayout)?.onWebViewOverscroll(
                        deltaX = deltaX,
                        deltaY = deltaY,
                        scrollY = scrollY,
                    )
                }
                return super.overScrollBy(
                    deltaX,
                    deltaY,
                    scrollX,
                    scrollY,
                    scrollRangeX,
                    scrollRangeY,
                    maxOverScrollX,
                    maxOverScrollY,
                    isTouchEvent,
                )
            }

            override fun dispatchKeyEvent(event: KeyEvent): Boolean {
                if (event.keyCode == KeyEvent.KEYCODE_ENTER && event.action == KeyEvent.ACTION_DOWN &&
                    event.repeatCount == 0
                ) {
                    observe(Observation.Press)
                }
                return super.dispatchKeyEvent(event)
            }
        }

        val webView = ObservingWebView()
        private val defaultUserAgent = webView.settings.userAgentString.orEmpty()
        val slot = WebViewSlot(key, webView, send)
        val blocking = RequestBlocking(blocksSubresource)
        private val pauseTracker = WebViewPauseTracker(
            initialVisible = false,
            initialForeground = activityVisible,
            initialPaused = true,
        )
        private var mediaBridge: MediaPlaybackBridge.Handle? = null
        private val navigations = ObjectIds<Navigation>()
        private val pages = ObjectIds<Page>()
        private val listening: Boolean

        init {
            webView.visibility = View.INVISIBLE
            webView.onPause()
            webView.settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                allowFileAccess = false
                allowContentAccess = false
                useWideViewPort = true
                loadWithOverviewMode = true
                builtInZoomControls = true
                displayZoomControls = false
                setSupportMultipleWindows(true)
            }
            webView.updateAppearance(darkPages)
            webView.webViewClient = client()
            webView.webChromeClient = chromeClient()
            mediaBridge = MediaPlaybackBridge.attach(webView) { playing ->
                if (slot.alive) applyPauseAction(pauseTracker.setMediaPlaying(playing))
            }
            webView.setFindListener { activeOrdinal, numberOfMatches, isDoneCounting ->
                if (slot.alive && key == visible) {
                    applyFind(find.onResult(activeOrdinal, numberOfMatches, isDoneCounting), webView)
                }
            }
            webView.setDownloadListener { url, userAgent, contentDisposition, mimetype, contentLength ->
                if (!slot.alive) return@setDownloadListener
                val page = showing?.takeIf { it.view == key }?.page?.id ?: return@setDownloadListener
                downloads.start(
                    DownloadOrder(
                        page = page,
                        url = url,
                        userAgent = userAgent,
                        contentDisposition = contentDisposition,
                        mimeType = mimetype,
                        contentLength = contentLength,
                    ),
                )
            }
            listening = WebViewFeature.isFeatureSupported(WebViewFeature.NAVIGATION_LISTENER) && try {
                WebViewCompat.addNavigationListener(webView, NavigationEvents())
                true
            } catch (_: UnsupportedOperationException) {
                false
            }
            if (listening) observe(Observation.Listening)
            logins.registerSurface(surfaceId, webView) { committedUrl ?: webView.url }
            webView.setOnLongClickListener { offerLink() }
            container.addView(
                webView,
                FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT),
            )
        }

        fun setVisible(isVisible: Boolean) {
            applyPauseAction(pauseTracker.setVisible(isVisible))
        }

        fun setForeground(isForeground: Boolean) {
            applyPauseAction(pauseTracker.setForeground(isForeground))
        }

        fun onNewDocument() {
            applyPauseAction(pauseTracker.onNewDocument())
        }

        fun detachMedia() {
            mediaBridge?.detach(webView)
            mediaBridge = null
        }

        private fun applyPauseAction(action: WebViewPauseAction) {
            when (action) {
                WebViewPauseAction.PAUSE -> webView.onPause()
                WebViewPauseAction.RESUME -> webView.onResume()
                WebViewPauseAction.NONE -> Unit
            }
        }

        fun sampleProgress() {
            progress = webView.progress.coerceIn(0, 100)
        }

        fun updateProgress(value: Int) {
            val clamped = value.coerceIn(0, 100)
            if (progress != clamped) {
                progress = clamped
                if (key == visible) publishChrome()
            }
        }

        fun configure(desktop: Boolean) {
            if (this.desktop == desktop) return
            this.desktop = desktop
            val settings = webView.settings
            settings.userAgentString = if (desktop) {
                Appearance.desktopUserAgent(defaultUserAgent)
            } else {
                defaultUserAgent
            }
            settings.useWideViewPort = true
            settings.loadWithOverviewMode = true
            if (WebViewFeature.isFeatureSupported(WebViewFeature.USER_AGENT_METADATA)) {
                try {
                    val current = WebSettingsCompat.getUserAgentMetadata(settings)
                    val updated = UserAgentMetadata.Builder(current)
                        .setMobile(!desktop)
                        .build()
                    WebSettingsCompat.setUserAgentMetadata(settings, updated)
                } catch (_: UnsupportedOperationException) {
                } catch (_: IllegalArgumentException) {
                }
            }
        }

        fun saveScroll() {
            webView.url?.let { observe(Observation.Scrolled(it, (webView.scrollY / scale).roundToLong())) }
        }

        fun scrollTo(y: Long) {
            webView.scrollTo(webView.scrollX, (y * scale).roundToInt())
        }

        fun runCapture(ticket: CaptureTicket, kind: CaptureKind) {
            if (!slot.alive || webView.url != ticket.expectedUrl) return
            val startEpoch = navEpoch
            webView.evaluateJavascript(captureScript(kind)) { rawJson ->
                if (!shouldDeliverCapture(slot.alive, startEpoch, navEpoch, ticket.expectedUrl, webView.url)) {
                    return@evaluateJavascript
                }
                slot.emit(BrowserInput.Captured(ticket, rawJson ?: "null"))
            }
        }

        fun captureSelectionNow(onDone: () -> Unit = {}) {
            val doc = document()
            val expectedUrl = webView.url
            if (doc == null || expectedUrl == null || !slot.alive) {
                onDone()
                return
            }
            val startEpoch = navEpoch
            webView.evaluateJavascript(captureScript(CaptureKind.SELECTION)) { rawJson ->
                try {
                    if (shouldDeliverCapture(slot.alive, startEpoch, navEpoch, expectedUrl, webView.url) &&
                        document() == doc
                    ) {
                        slot.emit(BrowserInput.RememberSelection(doc, rawJson ?: "null"))
                    }
                } finally {
                    onDone()
                }
            }
        }

        private fun wrapSelectionActionMode(callback: ActionMode.Callback): ActionMode.Callback {
            fun addMenuItem(menu: Menu) {
                val existing = menu.findItem(REMEMBER_SELECTION_MENU_ID)
                if (document() != null) {
                    if (existing == null) {
                        menu.add(Menu.NONE, REMEMBER_SELECTION_MENU_ID, Menu.NONE, "Remember selection")
                    }
                } else if (existing != null) {
                    menu.removeItem(REMEMBER_SELECTION_MENU_ID)
                }
            }

            return if (callback is ActionMode.Callback2) {
                object : ActionMode.Callback2() {
                    override fun onCreateActionMode(mode: ActionMode, menu: Menu): Boolean {
                        val created = callback.onCreateActionMode(mode, menu)
                        if (created) addMenuItem(menu)
                        return created
                    }

                    override fun onPrepareActionMode(mode: ActionMode, menu: Menu): Boolean {
                        val updated = callback.onPrepareActionMode(mode, menu)
                        addMenuItem(menu)
                        return updated
                    }

                    override fun onActionItemClicked(mode: ActionMode, item: MenuItem): Boolean {
                        if (item.itemId == REMEMBER_SELECTION_MENU_ID) {
                            captureSelectionNow(onDone = { mode.finish() })
                            return true
                        }
                        return callback.onActionItemClicked(mode, item)
                    }

                    override fun onDestroyActionMode(mode: ActionMode) {
                        callback.onDestroyActionMode(mode)
                    }

                    override fun onGetContentRect(mode: ActionMode?, view: View?, outRect: Rect?) {
                        callback.onGetContentRect(mode, view, outRect)
                    }
                }
            } else {
                object : ActionMode.Callback {
                    override fun onCreateActionMode(mode: ActionMode, menu: Menu): Boolean {
                        val created = callback.onCreateActionMode(mode, menu)
                        if (created) addMenuItem(menu)
                        return created
                    }

                    override fun onPrepareActionMode(mode: ActionMode, menu: Menu): Boolean {
                        val updated = callback.onPrepareActionMode(mode, menu)
                        addMenuItem(menu)
                        return updated
                    }

                    override fun onActionItemClicked(mode: ActionMode, item: MenuItem): Boolean {
                        if (item.itemId == REMEMBER_SELECTION_MENU_ID) {
                            captureSelectionNow(onDone = { mode.finish() })
                            return true
                        }
                        return callback.onActionItemClicked(mode, item)
                    }

                    override fun onDestroyActionMode(mode: ActionMode) {
                        callback.onDestroyActionMode(mode)
                    }
                }
            }
        }

        private fun document(): DocumentKey? {
            if (!slot.alive || visible != key) return null
            return showing?.document?.takeIf { it.view == key }
        }

        private fun observe(observation: Observation) {
            slot.observe(uptimeMs(), observation)
        }

        private inner class NavigationEvents : NavigationListener {
            override fun onNavigationStarted(navigation: Navigation) {
                val ev = event(navigation)
                if (!ev.sameDocument) advanceNavEpoch()
                blocking.navigationStarted(ev.navigation.toLong(), ev.url, ev.sameDocument)
                observe(Observation.NavigationStarted(ev))
            }

            override fun onNavigationRedirected(navigation: Navigation) {
                val ev = event(navigation)
                blocking.navigationRedirected(ev.navigation.toLong(), ev.url)
                observe(Observation.NavigationRedirected(ev))
            }

            override fun onNavigationCompleted(navigation: Navigation) {
                val ev = event(navigation)
                if (ev.committed && !ev.errorPage) {
                    committedUrl = ev.url
                }
                if (!ev.sameDocument && (ev.committed || ev.errorPage)) advanceNavEpoch()
                blocking.navigationCompleted(
                    ev.navigation.toLong(),
                    ev.url,
                    ev.committed,
                    ev.errorPage,
                    ev.sameDocument,
                )
                navigations.forget(navigation)
                observe(Observation.NavigationCompleted(ev, webView.history()))
            }

            override fun onPageDeleted(page: Page) {
                pages.forget(page)
            }
        }

        private fun event(navigation: Navigation): NavigationEvent {
            val webError = if (WebViewFeature.isFeatureSupported(WebViewFeature.NAVIGATION_GET_WEB_RESOURCE_ERROR)) {
                navigation.webResourceError
            } else {
                null
            }
            val errorCode = webError?.takeIf {
                WebViewFeature.isFeatureSupported(WebViewFeature.WEB_RESOURCE_ERROR_GET_CODE)
            }?.errorCode
            val errorDescription = webError?.takeIf {
                WebViewFeature.isFeatureSupported(WebViewFeature.WEB_RESOURCE_ERROR_GET_DESCRIPTION)
            }?.description?.toString()
            return NavigationEvent(
                navigation = navigations.of(navigation),
                url = navigation.url,
                page = navigation.page?.let(pages::of),
                sameDocument = navigation.isSameDocument,
                reload = navigation.isReload,
                history = navigation.isHistory,
                back = navigation.isBack,
                forward = navigation.isForward,
                initiatedByPage = navigation.wasInitiatedByPage(),
                committed = navigation.didCommit(),
                errorPage = navigation.didCommitErrorPage(),
                status = navigation.statusCode,
                errorCode = errorCode,
                errorDescription = errorDescription,
            )
        }

        private fun offerLink(): Boolean {
            tap = null
            val from = document() ?: return false
            val hit = webView.hitTestResult
            if (hit.type == WebView.HitTestResult.IMAGE_TYPE) {
                val src = hit.extra?.takeIf { it.isNotBlank() } ?: return false
                if (decide(src, true) != Decision.PROCEED) return false
                slot.emit(BrowserInput.OfferImage(from, src))
                return true
            }
            if (hit.type != WebView.HitTestResult.SRC_ANCHOR_TYPE &&
                hit.type != WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE
            ) return false
            val fallback = hit.extra
            val reply = Handler(main.looper) { message ->
                slot.offerLink(
                    from,
                    document(),
                    message.data.getString("url") ?: fallback,
                    message.data.getString("title").orEmpty(),
                )
                true
            }
            webView.requestFocusNodeHref(reply.obtainMessage())
            return true
        }

        private fun client() = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                if (!slot.alive) return true
                val url = request.url.toString()
                return when (decide(url, request.isForMainFrame)) {
                    Decision.PROCEED -> {
                        if (request.isForMainFrame) {
                            blocking.mainFrameRequest(url)
                            if (key == visible && !request.isRedirect) capture()
                            if (!listening) observe(Observation.Requested(url, request.isRedirect))
                        }
                        false
                    }
                    Decision.OUTSIDE -> {
                        launchOutside(container.context, url) { fallback ->
                            document()?.let { slot.emit(BrowserInput.PageAsked(it, fallback)) }
                        }
                        true
                    }
                    Decision.REFUSE -> true
                }
            }

            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                if (request.isForMainFrame && request.method == "POST") {
                    val at = uptimeMs()
                    main.post { slot.observe(at, Observation.FormPost) }
                }
                return blocking.intercept(
                    isForMainFrame = request.isForMainFrame,
                    url = request.url?.toString(),
                    method = request.method,
                    headers = request.requestHeaders,
                )
            }

            override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
                startedUrl = url
                committedUrl = url
                dialogs.cancelOwner(DialogOwner.Page(key))
                onNewDocument()
                logins.onNewDocument(surfaceId)
                advanceNavEpoch()
                blocking.pageStarted(url)
                updateProgress(0)
                if (!listening) observe(Observation.Started(url))
            }

            override fun onPageCommitVisible(view: WebView, url: String) {
                committedUrl = url
            }

            override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
                committedUrl = url
                blocking.pageCommitted(url)
                if (slot.alive && !listening) observe(Observation.HistoryChanged(url, webView.history()))
            }

            override fun onPageFinished(view: WebView, url: String) {
                committedUrl = url
                blocking.pageEnded()
                updateProgress(100)
                observe(Observation.Finished(url))
            }

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame) {
                    advanceNavEpoch()
                    blocking.pageEnded()
                    updateProgress(100)
                    observe(
                        Observation.Failed(
                            request.url.toString(),
                            EngineFailure.Request(error.errorCode, error.description?.toString().orEmpty()),
                        ),
                    )
                }
            }

            override fun onReceivedHttpAuthRequest(
                view: WebView,
                handler: HttpAuthHandler,
                host: String,
                realm: String,
            ) {
                if (!slot.alive) {
                    handler.cancel()
                    return
                }
                val origin = (committedUrl ?: startedUrl ?: view.url)?.let(::formatPopupOrigin) ?: host
                dialogs.showHttpAuth(
                    owner = DialogOwner.Page(key),
                    origin = origin,
                    host = host,
                    realm = realm,
                    proceed = { user, pass -> handler.proceed(user, pass) },
                    cancel = { handler.cancel() },
                )
            }

            override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
                val url = error.url.orEmpty()
                if (!slot.alive) {
                    handler.cancel()
                    return
                }
                val mainFrameUrl = blocking.effectiveTopUrl() ?: startedUrl ?: committedUrl ?: view.url
                when (classifySslError(url, mainFrameUrl)) {
                    SslErrorAction.SILENT_CANCEL -> {
                        handler.cancel()
                        return
                    }
                    SslErrorAction.FAIL_PAGE -> {
                        handler.cancel()
                        advanceNavEpoch()
                        blocking.pageEnded()
                        updateProgress(100)
                        observe(Observation.Failed(url, EngineFailure.Certificate(error.primaryError)))
                        return
                    }
                    SslErrorAction.PROMPT_LOCAL_BYPASS -> {
                        val host = extractHostFromUrl(url).orEmpty()
                        dialogs.showLocalSslWarning(
                            owner = DialogOwner.Page(key),
                            origin = formatPopupOrigin(url),
                            url = url,
                            host = host,
                            primaryError = error.primaryError,
                            proceed = { handler.proceed() },
                            cancel = { reportFailure ->
                                handler.cancel()
                                if (reportFailure && slot.alive) {
                                    advanceNavEpoch()
                                    blocking.pageEnded()
                                    updateProgress(100)
                                    observe(Observation.Failed(url, EngineFailure.Certificate(error.primaryError)))
                                }
                            },
                        )
                    }
                }
            }

            override fun onScaleChanged(view: WebView, oldScale: Float, newScale: Float) {
                scale = newScale
            }

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (slot.alive) {
                    retire(key)
                    send(BrowserInput.ViewLost(key))
                }
                return true
            }
        }

        private fun chromeClient() = object : WebChromeClient() {
            override fun onProgressChanged(view: WebView, newProgress: Int) {
                if (slot.alive) updateProgress(newProgress)
            }

            override fun onShowCustomView(view: View, callback: CustomViewCallback) {
                if (!slot.alive || key != visible || !webView.isShown) callback.onCustomViewHidden()
                else fullscreen.show(key, view, callback)
            }

            override fun onHideCustomView() {
                fullscreen.hide(key)
            }

            override fun onReceivedIcon(view: WebView, icon: Bitmap) {
                val site = view.url?.let(::iconSite)
                if (slot.alive && !site.isNullOrEmpty()) pictures.saveIcon(site, icon)
            }

            override fun onReceivedTitle(view: WebView, title: String?) {
                if (slot.alive && title != null) view.url?.let { observe(Observation.Title(it, title)) }
            }

            override fun onCreateWindow(view: WebView, isDialog: Boolean, isUserGesture: Boolean, result: Message): Boolean {
                if (!isUserGesture) return false
                val from = document() ?: return false
                val hit = webView.hitTestResult
                val opener = if (isDialog) {
                    PopupOpener.Script
                } else when (hit.type) {
                    WebView.HitTestResult.SRC_ANCHOR_TYPE -> PopupOpener.Link(hit.extra)
                    WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE -> PopupOpener.Link(null)
                    else -> PopupOpener.Script
                }
                return popups.open(key, from, opener, darkPages, result)
            }

            override fun onShowFileChooser(
                webView: WebView,
                filePathCallback: ValueCallback<Array<Uri>>,
                fileChooserParams: FileChooserParams,
            ): Boolean {
                if (!slot.alive) {
                    filePathCallback.onReceiveValue(null)
                    return true
                }
                val order = FileOrder(
                    acceptMimeTypes = normalizeAcceptTypes(
                        fileChooserParams.acceptTypes,
                        MimeTypeMap.getSingleton()::getMimeTypeFromExtension,
                    ),
                    multiple = fileChooserParams.mode == FileChooserParams.MODE_OPEN_MULTIPLE,
                )
                return requests.openFileChooser(key, order) { filePathCallback.onReceiveValue(it) }
            }

            override fun onPermissionRequest(request: PermissionRequest) {
                if (!slot.alive) {
                    request.deny()
                    return
                }
                requests.requestMedia(
                    view = key,
                    origin = formatPopupOrigin(request.origin?.toString()),
                    resources = request.resources.toSet(),
                    grant = { request.grant(it) },
                    deny = { request.deny() },
                )
            }

            override fun onPermissionRequestCanceled(request: PermissionRequest) {
                requests.cancelMedia(formatPopupOrigin(request.origin?.toString()))
            }

            override fun onGeolocationPermissionsShowPrompt(
                origin: String,
                callback: GeolocationPermissions.Callback,
            ) {
                if (!slot.alive) {
                    callback.invoke(origin, false, false)
                    return
                }
                requests.requestLocation(key, formatPopupOrigin(origin)) { allow ->
                    callback.invoke(origin, allow, false)
                }
            }

            override fun onGeolocationPermissionsHidePrompt() {
                requests.cancelLocation()
            }

            override fun onJsAlert(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
                if (!slot.alive) {
                    result.cancel()
                    return true
                }
                dialogs.showAlert(
                    owner = DialogOwner.Page(key),
                    origin = formatPopupOrigin(url ?: committedUrl ?: view.url),
                    message = message.orEmpty(),
                    confirm = { result.confirm() },
                    cancel = { result.cancel() },
                )
                return true
            }

            override fun onJsConfirm(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
                if (!slot.alive) {
                    result.cancel()
                    return true
                }
                dialogs.showConfirm(
                    owner = DialogOwner.Page(key),
                    origin = formatPopupOrigin(url ?: committedUrl ?: view.url),
                    message = message.orEmpty(),
                    confirm = { result.confirm() },
                    cancel = { result.cancel() },
                )
                return true
            }

            override fun onJsPrompt(
                view: WebView,
                url: String?,
                message: String?,
                defaultValue: String?,
                result: JsPromptResult,
            ): Boolean {
                if (!slot.alive) {
                    result.cancel()
                    return true
                }
                dialogs.showPrompt(
                    owner = DialogOwner.Page(key),
                    origin = formatPopupOrigin(url ?: committedUrl ?: view.url),
                    message = message.orEmpty(),
                    defaultValue = defaultValue.orEmpty(),
                    confirm = { result.confirm(it) },
                    cancel = { result.cancel() },
                )
                return true
            }

            override fun onJsBeforeUnload(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
                if (!slot.alive) {
                    result.cancel()
                    return true
                }
                dialogs.showBeforeUnload(
                    owner = DialogOwner.Page(key),
                    origin = formatPopupOrigin(url ?: committedUrl ?: view.url),
                    message = message.orEmpty(),
                    confirm = { result.confirm() },
                    cancel = { result.cancel() },
                )
                return true
            }
        }
    }

    private data class TouchDown(val x: Float, val y: Float, val time: Long) {
        fun contains(event: MotionEvent, slopSquared: Float): Boolean {
            val dx = event.x - x
            val dy = event.y - y
            return dx * dx + dy * dy <= slopSquared
        }
    }
}

/** Numbers objects by identity until the caller forgets them. */
internal class ObjectIds<T : Any> {
    private val ids = IdentityHashMap<T, ULong>()
    private var last = 0uL

    fun of(value: T): ULong = ids.getOrPut(value) { ++last }

    fun forget(value: T) {
        ids.remove(value)
    }
}

private fun uptimeMs(): ULong = SystemClock.uptimeMillis().toULong()
