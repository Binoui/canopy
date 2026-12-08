package dev.canopy

import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.net.Uri
import android.net.http.SslError
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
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
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.net.URISyntaxException
import java.util.IdentityHashMap
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.roundToLong
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.Decision
import uniffi.canopy_android.DocumentKey
import uniffi.canopy_android.EngineEffect
import uniffi.canopy_android.EngineHistory
import uniffi.canopy_android.NavigationEvent
import uniffi.canopy_android.Observation
import uniffi.canopy_android.Showing
import uniffi.canopy_android.Status
import uniffi.canopy_android.ViewKey
import uniffi.canopy_android.decide

@MainThread
internal class WebViewHost(
    private val container: FrameLayout,
    private val pictures: MapPictures,
    private val fullscreen: FullscreenVideo,
    private val send: (BrowserInput) -> Unit,
) {
    private val main = Handler(Looper.getMainLooper())
    private val views = mutableMapOf<ViewKey, MountedView>()
    private val popup = PopupTransport(container.context, main, ::outside)
    private var visible: ViewKey? = null
    private var showing: Showing? = null
    private var activityVisible = false

    fun run(effect: EngineEffect) {
        when (effect) {
            is EngineEffect.Mount -> views.getOrPut(effect.view) { MountedView(effect.view) }
            is EngineEffect.Retire -> retire(effect.view)
            is EngineEffect.Issue -> {
                if (effect.view == visible) capture()
                val slot = views[effect.view]?.slot
                if (slot == null) send(BrowserInput.Issued(effect.view, effect.id, false))
                else slot.issue(effect.id, effect.operation)
            }
            is EngineEffect.Show -> {
                if (effect.view == visible) return
                capture()
                saveScroll()
                visible?.let { previous ->
                    fullscreen.hide(previous)
                    views[previous]?.webView?.apply {
                        if (activityVisible) onPause()
                        visibility = View.INVISIBLE
                    }
                }
                visible = effect.view
                views[effect.view]?.webView?.apply {
                    visibility = View.VISIBLE
                    if (activityVisible) onResume()
                }
            }
            is EngineEffect.ScrollTo -> views[effect.view]?.scrollTo(effect.y)
            is EngineEffect.ForgetPages -> pictures.removePages(effect.pages)
        }
    }

    fun present(showing: Showing?) {
        this.showing = showing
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
        visible?.let { views[it]?.webView }?.let { if (foreground) it.onResume() else it.onPause() }
    }

    fun updateAppearance() {
        views.values.forEach { it.webView.updateAppearance() }
    }

    private fun WebView.updateAppearance() {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
            val nightMode = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
            WebSettingsCompat.setAlgorithmicDarkeningAllowed(settings, nightMode == Configuration.UI_MODE_NIGHT_YES)
        }
    }

    @Suppress("DEPRECATION")
    fun pageAtMinimumScale(): Boolean = visible?.let { views[it]?.webView?.canZoomOut() } == false

    fun back() {
        visible?.let { views[it]?.slot?.back() }
    }

    fun close() {
        popup.close()
        views.keys.toList().forEach(::retire)
    }

    private fun retire(key: ViewKey) {
        val mounted = views.remove(key) ?: return
        fullscreen.hide(key)
        mounted.slot.retire()
        if (visible == key) visible = null
        container.removeView(mounted.webView)
        mounted.webView.destroy()
    }

    private fun outside(url: String) {
        try {
            val parsed = if (url.startsWith("intent:", ignoreCase = true)) {
                Intent.parseUri(url, Intent.URI_INTENT_SCHEME)
            } else {
                Intent(Intent.ACTION_VIEW, Uri.parse(url))
            }
            val target = parsed.data ?: return
            if (decide(target.toString(), true) == Decision.REFUSE) return
            val intent = Intent(Intent.ACTION_VIEW, target)
                .addCategory(Intent.CATEGORY_BROWSABLE)
                .setPackage(parsed.`package`)
            container.context.startActivity(intent)
        } catch (_: ActivityNotFoundException) {
        } catch (_: SecurityException) {
        } catch (_: URISyntaxException) {
        }
    }

    private inner class MountedView(private val key: ViewKey) {
        private val configuration = ViewConfiguration.get(container.context)
        private val slopSquared = configuration.scaledTouchSlop.toFloat().let { it * it }
        private var tap: TouchDown? = null
        var startedUrl: String? = null
            private set
        private var scale = container.resources.displayMetrics.density

        inner class ObservingWebView : WebView(container.context), PageEngine {
            override fun history(): EngineHistory {
                val history = copyBackForwardList()
                return EngineHistory(
                    List(history.size) { history.getItemAtIndex(it).url },
                    history.currentIndex,
                )
            }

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
        val slot = WebViewSlot(key, webView, send)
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
            webView.updateAppearance()
            webView.webViewClient = client()
            webView.webChromeClient = chromeClient()
            listening = WebViewFeature.isFeatureSupported(WebViewFeature.NAVIGATION_LISTENER) && try {
                WebViewCompat.addNavigationListener(webView, NavigationEvents())
                true
            } catch (_: UnsupportedOperationException) {
                false
            }
            if (listening) observe(Observation.Listening)
            webView.setOnLongClickListener { offerLink() }
            container.addView(
                webView,
                FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT),
            )
        }

        fun saveScroll() {
            webView.url?.let { observe(Observation.Scrolled(it, (webView.scrollY / scale).roundToLong())) }
        }

        fun scrollTo(y: Long) {
            webView.scrollTo(webView.scrollX, (y * scale).roundToInt())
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
                observe(Observation.NavigationStarted(event(navigation)))
            }

            override fun onNavigationRedirected(navigation: Navigation) {
                observe(Observation.NavigationRedirected(event(navigation)))
            }

            override fun onNavigationCompleted(navigation: Navigation) {
                val event = event(navigation)
                navigations.forget(navigation)
                observe(Observation.NavigationCompleted(event, webView.history()))
            }

            override fun onPageDeleted(page: Page) {
                pages.forget(page)
            }
        }

        private fun event(navigation: Navigation) = NavigationEvent(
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
        )

        private fun offerLink(): Boolean {
            tap = null
            val from = document() ?: return false
            val hit = webView.hitTestResult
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
                            if (key == visible && !request.isRedirect) capture()
                            if (!listening) observe(Observation.Requested(url, request.isRedirect))
                        }
                        false
                    }
                    Decision.OUTSIDE -> {
                        outside(url)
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
                return null
            }

            override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
                startedUrl = url
                if (!listening) observe(Observation.Started(url))
            }

            override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
                if (slot.alive && !listening) observe(Observation.HistoryChanged(url, webView.history()))
            }

            override fun onPageFinished(view: WebView, url: String) {
                observe(Observation.Finished(url))
            }

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame && !listening) observe(Observation.Failed(request.url.toString()))
            }

            override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
                handler.cancel()
                if (!listening) observe(Observation.Failed(error.url))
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
                return popup.start(result) { url ->
                    slot.emit(BrowserInput.PopupTarget(from, url))
                }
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
