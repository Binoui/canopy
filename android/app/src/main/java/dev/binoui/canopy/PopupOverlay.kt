package dev.binoui.canopy

import android.graphics.Bitmap
import android.net.Uri
import android.net.http.SslError
import android.os.Handler
import android.os.Message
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
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewFeature
import java.net.URI
import java.net.URISyntaxException
import java.util.Locale
import uniffi.canopy_android.CertificateProblem
import uniffi.canopy_android.Decision
import uniffi.canopy_android.DocumentKey
import uniffi.canopy_android.Failure
import uniffi.canopy_android.FailureReason
import uniffi.canopy_android.PopupFirst
import uniffi.canopy_android.PopupOpener
import uniffi.canopy_android.PopupPlan
import uniffi.canopy_android.ViewKey
import uniffi.canopy_android.decide
import uniffi.canopy_android.planPopup

internal class PopupClassifier(
    private val opener: PopupOpener,
    private val plan: (PopupOpener, PopupFirst) -> PopupPlan = ::planPopup,
) {
    fun start(): PopupPlan = plan(opener, PopupFirst.NotYet)

    fun address(url: String): PopupPlan = plan(opener, PopupFirst.Address(url))

    fun timedOut(): PopupPlan = plan(opener, PopupFirst.TimedOut)
}

internal fun formatPopupOrigin(url: String?): String {
    val raw = url?.trim()
    if (raw.isNullOrEmpty() || raw.equals("about:blank", ignoreCase = true)) {
        return NEW_WINDOW_LABEL
    }
    val uri = try {
        URI(raw)
    } catch (_: URISyntaxException) {
        return NEW_WINDOW_LABEL
    }
    val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return NEW_WINDOW_LABEL
    if (scheme != "http" && scheme != "https") return NEW_WINDOW_LABEL
    val host = uri.host?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() } ?: return NEW_WINDOW_LABEL
    val port = uri.port
    val defaultPort = if (scheme == "http") 80 else 443
    return if (port > 0 && port != defaultPort) {
        "$scheme://$host:$port"
    } else {
        "$scheme://$host"
    }
}

internal data class PopupChrome(
    val origin: String,
    val title: String,
    val canGoBack: Boolean,
    val progress: Int = 100,
    val failure: Failure? = null,
    val surfaceId: Long = 0L,
)

@MainThread
internal class PopupOverlay(
    private val layer: FrameLayout,
    private val profile: WebViewProfile,
    private val main: Handler,
    private val requests: PageRequests,
    private val dialogs: WebDialogs,
    private val downloads: Downloads,
    private val logins: LoginSurfaceRegistry,
    private val blocksSubresource: SubresourceBlocker = { _, _, _, _, _ -> false },
    private val asPage: (DocumentKey, String) -> Unit,
    private val publish: (PopupChrome?) -> Unit,
) {
    private class ActivePopup(
        val id: Long,
        val surfaceId: Long,
        val owner: ViewKey,
        val from: DocumentKey,
        val webView: WebView,
        val classifier: PopupClassifier,
        val blocking: RequestBlocking,
        val pauseTracker: WebViewPauseTracker,
        var mediaBridge: MediaPlaybackBridge.Handle? = null,
        var shown: Boolean = false,
        var origin: String = NEW_WINDOW_LABEL,
        var committedUrl: String? = null,
        var title: String = "",
        var progress: Int = 0,
        var failure: Failure? = null,
    ) {
        fun applyPauseAction(action: WebViewPauseAction) {
            when (action) {
                WebViewPauseAction.PAUSE -> webView.onPause()
                WebViewPauseAction.RESUME -> webView.onResume()
                WebViewPauseAction.NONE -> Unit
            }
        }
    }

    private var current: ActivePopup? = null
    private var nextId = 0L
    private var pendingTimeout: Runnable? = null
    private var activityVisible = false

    fun isActive(id: Long): Boolean = current?.id == id

    fun open(
        opener: ViewKey,
        from: DocumentKey,
        kind: PopupOpener,
        darkPages: Boolean,
        result: Message,
    ): Boolean {
        if (current != null) return false
        val transport = result.obj as? WebView.WebViewTransport ?: return false

        val child = WebView(layer.context).also(profile::bind)
        child.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            useWideViewPort = true
            loadWithOverviewMode = true
            setSupportMultipleWindows(false)
        }
        applyDarkening(child, darkPages)

        val active = ActivePopup(
            id = ++nextId,
            surfaceId = logins.allocateSurfaceId(),
            owner = opener,
            from = from,
            webView = child,
            classifier = PopupClassifier(kind),
            blocking = RequestBlocking(blocksSubresource),
            pauseTracker = WebViewPauseTracker(
                initialVisible = true,
                initialForeground = activityVisible,
                initialPaused = !activityVisible,
            ),
        )
        if (!activityVisible) child.onPause()
        current = active
        active.mediaBridge = MediaPlaybackBridge.attach(child) { playing ->
            if (current === active) {
                active.applyPauseAction(active.pauseTracker.setMediaPlaying(playing))
            }
        }
        logins.registerSurface(active.surfaceId, child) { active.committedUrl ?: child.url }
        child.webViewClient = popupClient(active)
        child.webChromeClient = popupChromeClient(active)
        child.setDownloadListener { url, userAgent, contentDisposition, mimetype, contentLength ->
            if (current !== active) return@setDownloadListener
            downloads.start(
                DownloadOrder(
                    page = active.from.page,
                    url = url,
                    userAgent = userAgent,
                    contentDisposition = contentDisposition,
                    mimeType = mimetype,
                    contentLength = contentLength,
                ),
            )
        }

        when (active.classifier.start()) {
            PopupPlan.OVERLAY -> reveal(active)
            PopupPlan.WAIT -> {
                val timeout = Runnable {
                    if (current !== active || active.shown) return@Runnable
                    when (active.classifier.timedOut()) {
                        PopupPlan.OVERLAY -> reveal(active)
                        else -> closeIf(active)
                    }
                }
                pendingTimeout = timeout
                main.postDelayed(timeout, CLASSIFY_TIMEOUT_MS)
            }
            PopupPlan.CHILD, PopupPlan.OUTSIDE, PopupPlan.REFUSE -> {
                closeIf(active)
                return false
            }
        }

        transport.webView = child
        result.sendToTarget()
        return true
    }

    fun back(): Boolean {
        val active = current ?: return false
        if (active.shown && active.webView.canGoBack()) {
            active.failure = null
            active.webView.goBack()
            publishActive(active)
            return true
        }
        close()
        return true
    }

    fun retry() {
        val active = current ?: return
        val failed = active.failure ?: return
        active.failure = null
        active.progress = 0
        publishActive(active)
        if (active.webView.url == failed.url) {
            active.webView.reload()
        } else {
            active.blocking.seed(failed.url)
            active.webView.loadUrl(failed.url)
        }
    }

    fun updateAppearance(dark: Boolean) {
        current?.webView?.let { applyDarkening(it, dark) }
    }

    fun setForeground(foreground: Boolean) {
        activityVisible = foreground
        current?.let { active ->
            active.applyPauseAction(active.pauseTracker.setForeground(foreground))
        }
    }

    fun closeFor(owner: ViewKey) {
        if (current?.owner == owner) close()
    }

    fun clearCache(): Boolean {
        val active = current ?: return false
        active.webView.clearCache(true)
        return true
    }

    fun close(scriptClosed: Boolean = false) {
        cancelTimeout()
        val active = current ?: return
        current = null
        dialogs.cancelOwner(DialogOwner.Popup(active.id))
        active.mediaBridge?.detach(active.webView)
        active.mediaBridge = null
        logins.unregisterSurface(active.surfaceId, active.webView, scriptClosed = scriptClosed)
        requests.retire(active.owner)
        layer.removeView(active.webView)
        publish(null)
        active.webView.destroy()
    }

    private fun closeIf(active: ActivePopup, scriptClosed: Boolean = false) {
        if (current === active) close(scriptClosed = scriptClosed)
    }

    private fun cancelTimeout() {
        pendingTimeout?.let(main::removeCallbacks)
        pendingTimeout = null
    }

    private fun reveal(active: ActivePopup, initialUrl: String? = null) {
        if (current !== active) return
        cancelTimeout()
        initialUrl?.let { active.origin = formatPopupOrigin(it) }
        if (!active.shown) {
            active.shown = true
            layer.removeAllViews()
            layer.addView(
                active.webView,
                FrameLayout.LayoutParams(
                    FrameLayout.LayoutParams.MATCH_PARENT,
                    FrameLayout.LayoutParams.MATCH_PARENT,
                ),
            )
        }
        publishActive(active)
    }

    private fun publishActive(active: ActivePopup) {
        if (current !== active || !active.shown) return
        publish(
            PopupChrome(
                origin = active.origin,
                title = active.title,
                canGoBack = active.webView.canGoBack(),
                progress = active.progress,
                failure = active.failure,
                surfaceId = active.surfaceId,
            ),
        )
    }

    private fun handleUnshownAddress(active: ActivePopup, url: String): Boolean {
        return when (active.classifier.address(url)) {
            PopupPlan.WAIT -> false
            PopupPlan.CHILD -> {
                closeIf(active)
                asPage(active.from, url)
                true
            }
            PopupPlan.OUTSIDE -> {
                closeIf(active)
                launchOutside(layer.context, url) { fallback ->
                    asPage(active.from, fallback)
                }
                true
            }
            PopupPlan.REFUSE -> {
                closeIf(active)
                true
            }
            PopupPlan.OVERLAY -> {
                reveal(active, url)
                false
            }
        }
    }

    private fun popupClient(active: ActivePopup) = object : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            if (current !== active) return true
            val url = request.url.toString()
            if (!request.isForMainFrame) {
                return decide(url, false) != Decision.PROCEED
            }
            if (!active.shown) {
                val handled = handleUnshownAddress(active, url)
                if (!handled) active.blocking.mainFrameRequest(url)
                return handled
            }
            return when (decide(url, true)) {
                Decision.PROCEED -> {
                    active.blocking.mainFrameRequest(url)
                    false
                }
                Decision.OUTSIDE -> {
                    launchOutside(layer.context, url) { fallback ->
                        if (current === active) active.webView.loadUrl(fallback)
                    }
                    true
                }
                Decision.REFUSE -> true
            }
        }

        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? =
            active.blocking.intercept(
                isForMainFrame = request.isForMainFrame,
                url = request.url?.toString(),
                method = request.method,
                headers = request.requestHeaders,
            )

        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            if (current !== active) return
            dialogs.cancelOwner(DialogOwner.Popup(active.id))
            active.applyPauseAction(active.pauseTracker.onNewDocument())
            active.blocking.pageStarted(url)
            if (!active.shown) {
                if (handleUnshownAddress(active, url)) return
                if (!active.shown) return
            }
            active.committedUrl = url
            logins.onNewDocument(active.surfaceId)
            active.origin = formatPopupOrigin(url)
            active.progress = 0
            if (active.failure?.url != url) {
                active.failure = null
            }
            publishActive(active)
        }

        override fun onPageCommitVisible(view: WebView, url: String) {
            if (current !== active) return
            active.committedUrl = url
        }

        override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
            if (current !== active) return
            active.committedUrl = url
            active.blocking.pageCommitted(url)
            active.origin = formatPopupOrigin(url)
            publishActive(active)
        }

        override fun onPageFinished(view: WebView, url: String) {
            if (current !== active) return
            active.committedUrl = url
            active.blocking.pageEnded()
            active.origin = formatPopupOrigin(url)
            active.progress = 100
            publishActive(active)
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (current !== active || !request.isForMainFrame) return
            active.blocking.pageEnded()
            val url = request.url.toString()
            val existing = active.failure
            if (existing != null && existing.url == url && existing.reason is FailureReason.Certificate) {
                return
            }
            active.progress = 100
            active.failure = popupRequestFailure(url, error.errorCode, error.description?.toString().orEmpty())
            publishActive(active)
        }

        override fun onReceivedHttpAuthRequest(
            view: WebView,
            handler: HttpAuthHandler,
            host: String,
            realm: String,
        ) {
            if (current !== active) {
                handler.cancel()
                return
            }
            val origin = active.committedUrl?.let(::formatPopupOrigin) ?: host
            dialogs.showHttpAuth(
                owner = DialogOwner.Popup(active.id),
                origin = origin,
                host = host,
                realm = realm,
                proceed = { user, pass -> handler.proceed(user, pass) },
                cancel = { handler.cancel() },
            )
        }

        override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
            val url = error.url.orEmpty()
            if (current !== active) {
                handler.cancel()
                return
            }
            val mainFrameUrl = active.blocking.effectiveTopUrl() ?: active.committedUrl ?: view.url
            when (classifySslError(url, mainFrameUrl)) {
                SslErrorAction.SILENT_CANCEL -> {
                    handler.cancel()
                    return
                }
                SslErrorAction.FAIL_PAGE -> {
                    handler.cancel()
                    active.blocking.pageEnded()
                    active.progress = 100
                    active.failure = popupCertificateFailure(url, error.primaryError)
                    publishActive(active)
                    return
                }
                SslErrorAction.PROMPT_LOCAL_BYPASS -> {
                    val host = extractHostFromUrl(url).orEmpty()
                    dialogs.showLocalSslWarning(
                        owner = DialogOwner.Popup(active.id),
                        origin = formatPopupOrigin(url),
                        url = url,
                        host = host,
                        primaryError = error.primaryError,
                        proceed = { handler.proceed() },
                        cancel = { reportFailure ->
                            handler.cancel()
                            if (reportFailure && current === active) {
                                active.blocking.pageEnded()
                                active.progress = 100
                                active.failure = popupCertificateFailure(url, error.primaryError)
                                publishActive(active)
                            }
                        },
                    )
                }
            }
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            closeIf(active)
            return true
        }
    }

    private fun popupChromeClient(active: ActivePopup) = object : WebChromeClient() {
        override fun onReceivedTitle(view: WebView, title: String?) {
            if (current !== active) return
            active.title = title.orEmpty()
            publishActive(active)
        }

        override fun onProgressChanged(view: WebView, newProgress: Int) {
            if (current !== active) return
            active.progress = newProgress.coerceIn(0, 100)
            publishActive(active)
        }

        override fun onCloseWindow(window: WebView?) {
            closeIf(active, scriptClosed = true)
        }

        override fun onJsAlert(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
            if (current !== active) {
                result.cancel()
                return true
            }
            dialogs.showAlert(
                owner = DialogOwner.Popup(active.id),
                origin = formatPopupOrigin(url ?: active.committedUrl),
                message = message.orEmpty(),
                confirm = { result.confirm() },
                cancel = { result.cancel() },
            )
            return true
        }

        override fun onJsConfirm(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
            if (current !== active) {
                result.cancel()
                return true
            }
            dialogs.showConfirm(
                owner = DialogOwner.Popup(active.id),
                origin = formatPopupOrigin(url ?: active.committedUrl),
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
            if (current !== active) {
                result.cancel()
                return true
            }
            dialogs.showPrompt(
                owner = DialogOwner.Popup(active.id),
                origin = formatPopupOrigin(url ?: active.committedUrl),
                message = message.orEmpty(),
                defaultValue = defaultValue.orEmpty(),
                confirm = { result.confirm(it) },
                cancel = { result.cancel() },
            )
            return true
        }

        override fun onJsBeforeUnload(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
            if (current !== active) {
                result.cancel()
                return true
            }
            dialogs.showBeforeUnload(
                owner = DialogOwner.Popup(active.id),
                origin = formatPopupOrigin(url ?: active.committedUrl),
                message = message.orEmpty(),
                confirm = { result.confirm() },
                cancel = { result.cancel() },
            )
            return true
        }

        override fun onShowFileChooser(
            webView: WebView,
            filePathCallback: ValueCallback<Array<Uri>>,
            fileChooserParams: FileChooserParams,
        ): Boolean {
            if (current !== active) {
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
            return requests.openFileChooser(active.owner, order) { filePathCallback.onReceiveValue(it) }
        }

        override fun onPermissionRequest(request: PermissionRequest) {
            if (current !== active) {
                request.deny()
                return
            }
            requests.requestMedia(
                view = active.owner,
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
            if (current !== active) {
                callback.invoke(origin, false, false)
                return
            }
            requests.requestLocation(active.owner, formatPopupOrigin(origin)) { allow ->
                callback.invoke(origin, allow, false)
            }
        }

        override fun onGeolocationPermissionsHidePrompt() {
            requests.cancelLocation()
        }
    }

    private fun applyDarkening(view: WebView, dark: Boolean) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
            WebSettingsCompat.setAlgorithmicDarkeningAllowed(view.settings, dark)
        }
    }

    private companion object {
        const val CLASSIFY_TIMEOUT_MS = 1_500L
    }
}

private const val NEW_WINDOW_LABEL = "New window"

private fun popupRequestFailure(url: String, code: Int, description: String): Failure {
    val trimmed = description.trim()
    val reason = when {
        trimmed.contains("ERR_INTERNET_DISCONNECTED") -> FailureReason.Offline
        trimmed.contains("ERR_NAME_NOT_RESOLVED") -> FailureReason.HostNotFound
        trimmed.contains("ERR_CONNECTION_TIMED_OUT") || trimmed.contains("ERR_TIMED_OUT") -> FailureReason.TimedOut
        trimmed.contains("ERR_CONNECTION_REFUSED") ||
            trimmed.contains("ERR_CONNECTION_RESET") ||
            trimmed.contains("ERR_ADDRESS_UNREACHABLE") -> FailureReason.CannotConnect
        trimmed.contains("ERR_TOO_MANY_REDIRECTS") -> FailureReason.TooManyRedirects
        code == -2 -> FailureReason.HostNotFound
        code == -6 -> FailureReason.CannotConnect
        code == -8 -> FailureReason.TimedOut
        code == -9 -> FailureReason.TooManyRedirects
        code == -16 -> FailureReason.Unsafe
        trimmed.isNotEmpty() -> FailureReason.Other(trimmed)
        else -> FailureReason.Unknown
    }
    return Failure(url = url, reason = reason)
}

private fun popupCertificateFailure(url: String, primaryError: Int): Failure {
    val problem = when (primaryError) {
        0 -> CertificateProblem.NOT_YET_VALID
        1 -> CertificateProblem.EXPIRED
        2 -> CertificateProblem.WRONG_HOST
        3 -> CertificateProblem.UNTRUSTED
        else -> CertificateProblem.INVALID
    }
    return Failure(url = url, reason = FailureReason.Certificate(problem))
}
