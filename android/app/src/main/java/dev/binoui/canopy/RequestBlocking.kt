package dev.binoui.canopy

import android.webkit.WebResourceResponse
import java.io.ByteArrayInputStream
import java.util.concurrent.atomic.AtomicReference

internal typealias SubresourceBlocker = (
    topUrl: String,
    url: String,
    method: String,
    secFetchDest: String?,
    accept: String?,
) -> Boolean

internal data class TopUrlState(
    val committed: String? = null,
    val provisional: String? = null,
    val provisionalNavId: Long? = null,
    val ambiguous: Boolean = false,
) {
    fun effectiveTopUrl(): String? = when {
        ambiguous -> null
        provisional != null -> provisional
        else -> committed
    }
}

internal fun headerIgnoreCase(headers: Map<String, String>?, name: String): String? {
    if (headers.isNullOrEmpty()) return null
    headers[name]?.let { return it }
    for ((key, value) in headers) {
        if (key.equals(name, ignoreCase = true)) return value
    }
    return null
}

/**
 * Tracks one WebView's top-level URL across main-thread lifecycle callbacks and IO-thread
 * interceptions without ever touching `WebView.getUrl()` off the main thread.
 */
internal class RequestBlocking(
    private val blocks: SubresourceBlocker,
) {
    private val state = AtomicReference(TopUrlState())

    fun effectiveTopUrl(): String? = state.get().effectiveTopUrl()

    fun seed(url: String) {
        if (url.isBlank()) return
        state.updateAndGet { current ->
            current.copy(provisional = url, provisionalNavId = null, ambiguous = false)
        }
    }

    fun mainFrameRequest(url: String) {
        if (url.isBlank()) return
        state.updateAndGet { current ->
            if (current.provisionalNavId == null) {
                current.copy(provisional = url, ambiguous = false)
            } else if (!current.ambiguous) {
                current.copy(provisional = url)
            } else {
                current
            }
        }
    }

    fun navigationStarted(navigationId: Long, url: String, sameDocument: Boolean) {
        if (sameDocument) {
            state.updateAndGet { current ->
                if (current.provisional == null) current.copy(committed = url) else current
            }
            return
        }
        state.updateAndGet { current ->
            val overlap = current.provisionalNavId != null && current.provisionalNavId != navigationId
            current.copy(
                provisional = url,
                provisionalNavId = navigationId,
                ambiguous = overlap,
            )
        }
    }

    fun navigationRedirected(navigationId: Long, url: String) {
        state.updateAndGet { current ->
            when (current.provisionalNavId) {
                null, navigationId -> current.copy(provisional = url, provisionalNavId = navigationId)
                else -> current.copy(ambiguous = true)
            }
        }
    }

    fun navigationCompleted(
        navigationId: Long,
        url: String,
        committed: Boolean,
        errorPage: Boolean,
        sameDocument: Boolean,
    ) {
        state.updateAndGet { current ->
            when {
                committed && !errorPage -> TopUrlState(
                    committed = url,
                    provisional = if (sameDocument) current.provisional else null,
                    provisionalNavId = if (sameDocument) current.provisionalNavId else null,
                    ambiguous = if (sameDocument) current.ambiguous else false,
                )
                committed && errorPage -> TopUrlState()
                current.provisionalNavId == null || current.provisionalNavId == navigationId ->
                    current.copy(provisional = null, provisionalNavId = null, ambiguous = false)
                else -> current.copy(ambiguous = false)
            }
        }
    }

    fun pageStarted(url: String) {
        if (url.isBlank()) return
        state.updateAndGet { current ->
            if (current.committed == url && current.provisional == null) {
                current.copy(ambiguous = false)
            } else {
                current.copy(provisional = url, provisionalNavId = null, ambiguous = false)
            }
        }
    }

    fun pageCommitted(url: String) {
        if (url.isBlank()) return
        state.set(TopUrlState(committed = url))
    }

    fun pageEnded() {
        state.updateAndGet { current ->
            current.copy(provisional = null, provisionalNavId = null, ambiguous = false)
        }
    }

    fun <T> interceptWith(
        isForMainFrame: Boolean,
        url: String?,
        method: String?,
        headers: Map<String, String>?,
        blockedResponse: () -> T,
    ): T? {
        val target = url?.takeIf { it.isNotBlank() } ?: return null
        if (isForMainFrame) {
            mainFrameRequest(target)
            return null
        }
        val topUrl = effectiveTopUrl() ?: return null
        val secFetchDest = headerIgnoreCase(headers, "Sec-Fetch-Dest")
        val accept = headerIgnoreCase(headers, "Accept")
        return if (blocks(topUrl, target, method ?: "GET", secFetchDest, accept)) {
            blockedResponse()
        } else {
            null
        }
    }

    fun intercept(
        isForMainFrame: Boolean,
        url: String?,
        method: String?,
        headers: Map<String, String>?,
    ): WebResourceResponse? = interceptWith(isForMainFrame, url, method, headers, ::emptyBlockedResponse)
}

private fun emptyBlockedResponse(): WebResourceResponse = WebResourceResponse(
    "text/plain",
    "utf-8",
    204,
    "No Content",
    emptyMap(),
    ByteArrayInputStream(ByteArray(0)),
)
