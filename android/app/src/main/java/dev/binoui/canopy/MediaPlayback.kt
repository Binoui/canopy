package dev.binoui.canopy

import android.webkit.WebView
import androidx.annotation.MainThread
import androidx.webkit.JavaScriptExecutionWorld
import androidx.webkit.ScriptHandler
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

internal const val MEDIA_BRIDGE_NAME = "canopyMediaBridge"
internal const val MEDIA_EXECUTION_WORLD = "canopy-media-v1"
private val MEDIA_ALLOWED_ORIGINS = setOf("*")

internal enum class WebViewPauseAction {
    NONE,
    PAUSE,
    RESUME,
}

internal class WebViewPauseTracker(
    initialVisible: Boolean = false,
    initialForeground: Boolean = false,
    initialPaused: Boolean = true,
) {
    private var visible = initialVisible
    private var foreground = initialForeground
    private var mediaPlaying = false
    var paused: Boolean = initialPaused
        private set

    fun setVisible(visible: Boolean): WebViewPauseAction {
        this.visible = visible
        return reconcile()
    }

    fun setForeground(foreground: Boolean): WebViewPauseAction {
        this.foreground = foreground
        return reconcile()
    }

    fun setMediaPlaying(playing: Boolean): WebViewPauseAction {
        if (mediaPlaying == playing) return WebViewPauseAction.NONE
        mediaPlaying = playing
        return reconcile()
    }

    fun onNewDocument(): WebViewPauseAction {
        if (!mediaPlaying) return WebViewPauseAction.NONE
        mediaPlaying = false
        return reconcile()
    }

    private fun reconcile(): WebViewPauseAction {
        val shouldRun = visible && (foreground || mediaPlaying)
        return when {
            shouldRun && paused -> {
                paused = false
                WebViewPauseAction.RESUME
            }
            !shouldRun && !paused -> {
                paused = true
                WebViewPauseAction.PAUSE
            }
            else -> WebViewPauseAction.NONE
        }
    }
}

internal fun parseMediaPlaybackMessage(raw: String?): Boolean? = when (raw?.trim()) {
    "1" -> true
    "0" -> false
    else -> null
}

@MainThread
internal object MediaPlaybackBridge {
    private const val SCRIPT = """
        (function() {
          if (window.__canopyMediaHooked) return;
          window.__canopyMediaHooked = true;
          var tracked = new Set();
          var last = null;
          function audible(el) {
            return el && !el.paused && !el.ended && !el.muted && el.volume > 0;
          }
          function report() {
            var active = false;
            var nodes = document.querySelectorAll('audio,video');
            for (var i = 0; i < nodes.length; i++) {
              if (audible(nodes[i])) { active = true; break; }
            }
            if (!active) {
              tracked.forEach(function(el) {
                if (audible(el)) active = true;
                else if (!el || el.ended) tracked.delete(el);
              });
            }
            var msg = active ? '1' : '0';
            if (msg !== last) {
              last = msg;
              try { canopyMediaBridge.postMessage(msg); } catch (_) {}
            }
          }
          function onEvent(ev) {
            var target = ev && ev.target;
            if (target && (target.tagName === 'AUDIO' || target.tagName === 'VIDEO')) {
              if (ev.type === 'play' || ev.type === 'playing') tracked.add(target);
              else if (ev.type === 'ended' || ev.type === 'emptied' || ev.type === 'error') tracked.delete(target);
            }
            report();
          }
          var events = ['play', 'playing', 'pause', 'ended', 'emptied', 'abort', 'error', 'volumechange'];
          for (var i = 0; i < events.length; i++) {
            document.addEventListener(events[i], onEvent, true);
          }
          window.addEventListener('pagehide', function() {
            tracked.clear();
            if (last !== '0') {
              last = '0';
              try { canopyMediaBridge.postMessage('0'); } catch (_) {}
            }
          });
        })();
    """

    class Handle internal constructor(
        private val isolated: Boolean,
        private var scriptHandler: ScriptHandler?,
        private var executionWorld: JavaScriptExecutionWorld?,
    ) {
        private var detached = false

        fun detach(webView: WebView) {
            if (detached) return
            detached = true
            scriptHandler?.remove()
            scriptHandler = null
            val world = executionWorld
            executionWorld = null
            try {
                if (isolated && world != null) {
                    WebViewCompat.removeWebMessageListener(webView, world, MEDIA_BRIDGE_NAME)
                } else if (!isolated) {
                    WebViewCompat.removeWebMessageListener(webView, MEDIA_BRIDGE_NAME)
                }
            } catch (_: UnsupportedOperationException) {
            }
        }
    }

    fun attach(webView: WebView, onPlayingChanged: (Boolean) -> Unit): Handle? {
        val listener = WebViewCompat.WebMessageListener { _, message, _, isMainFrame, _ ->
            if (!isMainFrame) return@WebMessageListener
            parseMediaPlaybackMessage(message.data)?.let(onPlayingChanged)
        }

        if (WebViewFeature.isFeatureSupported(WebViewFeature.JS_INJECTION_IN_FRAME_AND_WORLD)) {
            var world: JavaScriptExecutionWorld? = null
            var listenerAdded = false
            try {
                val isolated = WebViewCompat.getExecutionWorld(webView, MEDIA_EXECUTION_WORLD)
                world = isolated
                WebViewCompat.addWebMessageListener(
                    webView,
                    MEDIA_BRIDGE_NAME,
                    MEDIA_ALLOWED_ORIGINS,
                    isolated,
                    listener,
                )
                listenerAdded = true
                val handler = WebViewCompat.addJavaScriptOnEvent(
                    webView,
                    SCRIPT,
                    WebViewCompat.INJECTION_EVENT_DOCUMENT_START,
                    MEDIA_ALLOWED_ORIGINS,
                    isolated,
                )
                return Handle(isolated = true, scriptHandler = handler, executionWorld = isolated)
            } catch (_: UnsupportedOperationException) {
                if (listenerAdded && world != null) {
                    try {
                        WebViewCompat.removeWebMessageListener(webView, world, MEDIA_BRIDGE_NAME)
                    } catch (_: UnsupportedOperationException) {
                    }
                }
            }
        }

        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) &&
            WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)
        ) {
            var listenerAdded = false
            try {
                WebViewCompat.addWebMessageListener(
                    webView,
                    MEDIA_BRIDGE_NAME,
                    MEDIA_ALLOWED_ORIGINS,
                    listener,
                )
                listenerAdded = true
                val handler = WebViewCompat.addDocumentStartJavaScript(
                    webView,
                    SCRIPT,
                    MEDIA_ALLOWED_ORIGINS,
                )
                return Handle(isolated = false, scriptHandler = handler, executionWorld = null)
            } catch (_: UnsupportedOperationException) {
                if (listenerAdded) {
                    try {
                        WebViewCompat.removeWebMessageListener(webView, MEDIA_BRIDGE_NAME)
                    } catch (_: UnsupportedOperationException) {
                    }
                }
            }
        }

        return null
    }
}
