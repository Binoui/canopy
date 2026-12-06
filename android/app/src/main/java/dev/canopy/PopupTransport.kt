package dev.canopy

import android.content.Context
import android.graphics.Bitmap
import android.os.Handler
import android.os.Message
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.annotation.MainThread
import uniffi.canopy_android.Decision
import uniffi.canopy_android.decide

@MainThread
internal class PopupTransport(
    private val context: Context,
    private val main: Handler,
    private val outside: (String) -> Unit,
) {
    private var current: WebView? = null
    private val expire = Runnable { close() }

    fun start(result: Message, target: (String) -> Unit): Boolean {
        val transport = result.obj as? WebView.WebViewTransport ?: return false
        if (current != null) return false
        val child = WebView(context)
        current = child
        child.settings.javaScriptEnabled = true
        child.settings.allowFileAccess = false
        child.settings.allowContentAccess = false
        child.webViewClient = object : WebViewClient() {
            private var consumed = false

            private fun take(url: String) {
                if (consumed || current !== child || url == "about:blank") return
                consumed = true
                main.removeCallbacks(expire)
                main.post(expire)
                when (decide(url, true)) {
                    Decision.PROCEED -> target(url)
                    Decision.OUTSIDE -> outside(url)
                    Decision.REFUSE -> Unit
                }
            }

            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                if (!request.isForMainFrame || request.url.toString() == "about:blank") return false
                take(request.url.toString())
                return true
            }

            override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
                take(url)
            }

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (current === child) close()
                return true
            }
        }
        transport.webView = child
        result.sendToTarget()
        main.postDelayed(expire, 5_000)
        return true
    }

    fun close() {
        main.removeCallbacks(expire)
        val child = current
        current = null
        child?.destroy()
    }
}
