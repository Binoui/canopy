package dev.binoui.canopy

import android.app.UiModeManager
import uniffi.canopy_android.CertificateProblem
import uniffi.canopy_android.Failure
import uniffi.canopy_android.FailureReason
import uniffi.canopy_android.ThemeMode

internal object Appearance {
    private val androidPlatform = Regex("""\([^)]*Android[^)]*\)""")
    private val webViewToken = Regex(""";\s*wv\b""")
    private val mobileToken = Regex("""\s+Mobile\b""")
    private const val FALLBACK_DESKTOP_UA =
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36"

    fun dark(mode: ThemeMode, systemNight: Boolean): Boolean = when (mode) {
        ThemeMode.SYSTEM -> systemNight
        ThemeMode.LIGHT -> false
        ThemeMode.DARK -> true
    }

    fun siteIconNeedsBacking(appDarkTheme: Boolean, ink: IconInk): Boolean =
        ink == if (appDarkTheme) IconInk.DARK else IconInk.WHITE

    fun nightMode(mode: ThemeMode): Int = when (mode) {
        ThemeMode.SYSTEM -> UiModeManager.MODE_NIGHT_AUTO
        ThemeMode.LIGHT -> UiModeManager.MODE_NIGHT_NO
        ThemeMode.DARK -> UiModeManager.MODE_NIGHT_YES
    }

    fun desktopUserAgent(defaultUa: String): String {
        if (defaultUa.isBlank()) return FALLBACK_DESKTOP_UA
        return defaultUa
            .replace(androidPlatform, "(X11; Linux x86_64)")
            .replace(webViewToken, "")
            .replace(mobileToken, "")
            .trim()
    }
}

internal data class FailureDisplay(val title: String, val detail: String)

internal fun describeFailure(failure: Failure): FailureDisplay = when (val reason = failure.reason) {
    FailureReason.Offline -> FailureDisplay(
        title = "You’re offline",
        detail = "Check your connection and try again.",
    )
    FailureReason.HostNotFound -> FailureDisplay(
        title = "Site not found",
        detail = "Check the web address and try again.",
    )
    FailureReason.CannotConnect -> FailureDisplay(
        title = "Can’t reach this site",
        detail = "The server refused or dropped the connection.",
    )
    FailureReason.TimedOut -> FailureDisplay(
        title = "Connection timed out",
        detail = "This site took too long to respond.",
    )
    FailureReason.TooManyRedirects -> FailureDisplay(
        title = "Too many redirects",
        detail = "This site redirected too many times.",
    )
    FailureReason.Unsafe -> FailureDisplay(
        title = "Blocked unsafe page",
        detail = "Safe Browsing blocked this page.",
    )
    is FailureReason.Certificate -> FailureDisplay(
        title = "Connection isn’t private",
        detail = when (reason.problem) {
            CertificateProblem.EXPIRED -> "This site’s security certificate has expired."
            CertificateProblem.NOT_YET_VALID -> "This site’s security certificate isn’t valid yet."
            CertificateProblem.WRONG_HOST -> "This site’s security certificate doesn’t match its address."
            CertificateProblem.UNTRUSTED -> "This site’s security certificate isn’t trusted."
            CertificateProblem.INVALID -> "This site’s security certificate is invalid."
        },
    )
    is FailureReason.Other -> FailureDisplay(
        title = "Could not load",
        detail = reason.description.ifBlank { "This page couldn’t be loaded." },
    )
    FailureReason.Unknown -> FailureDisplay(
        title = "Could not load",
        detail = "This page couldn’t be loaded.",
    )
}

internal data class FindState(
    val query: String,
    val active: Int,
    val total: Int,
    val counting: Boolean,
)

internal sealed interface FindCommand {
    data object None : FindCommand
    data object Clear : FindCommand
    data class Search(val query: String) : FindCommand
}

/**
 * Serializes WebView find-in-page requests so only one `findAllAsync` runs at a time.
 * Android's `FindListener` has no query id, so coalescing edits while a search is in flight
 * prevents stale match counts from overwriting a newer query.
 */
internal class FindSession {
    var open: Boolean = false
        private set
    var query: String = ""
        private set
    private var inFlight: String? = null
    private var pendingQuery: String? = null
    private var settled: Boolean = false
    private var active: Int = 0
    private var total: Int = 0
    private var counting: Boolean = false

    fun state(): FindState? = if (open) FindState(query, active, total, counting) else null

    fun canStep(): Boolean = open && inFlight == null && settled && total > 0

    fun open(): FindCommand {
        open = true
        query = ""
        inFlight = null
        pendingQuery = null
        settled = false
        active = 0
        total = 0
        counting = false
        return FindCommand.Clear
    }

    fun updateQuery(text: String): FindCommand {
        if (!open) open = true
        if (text == query && (inFlight != null || settled || text.isEmpty())) {
            return FindCommand.None
        }
        query = text
        if (text.isEmpty()) {
            inFlight = null
            pendingQuery = null
            settled = false
            active = 0
            total = 0
            counting = false
            return FindCommand.Clear
        }
        settled = false
        active = 0
        total = 0
        counting = true
        if (inFlight == null) {
            inFlight = text
            pendingQuery = null
            return FindCommand.Search(text)
        }
        pendingQuery = text
        return FindCommand.None
    }

    fun onResult(activeOrdinal: Int, numberOfMatches: Int, isDoneCounting: Boolean): FindCommand {
        if (!open || query.isEmpty()) return FindCommand.None
        if (inFlight != null) {
            val queued = pendingQuery
            if (queued != null) {
                if (!isDoneCounting) return FindCommand.None
                pendingQuery = null
                inFlight = queued
                active = 0
                total = 0
                counting = true
                return FindCommand.Search(queued)
            }
            active = if (numberOfMatches > 0) activeOrdinal + 1 else 0
            total = numberOfMatches
            counting = !isDoneCounting
            if (isDoneCounting) {
                inFlight = null
                settled = true
            }
            return FindCommand.None
        }
        if (!settled) return FindCommand.None
        active = if (numberOfMatches > 0) activeOrdinal + 1 else 0
        total = numberOfMatches
        counting = !isDoneCounting
        return FindCommand.None
    }

    fun close(): FindCommand {
        open = false
        query = ""
        inFlight = null
        pendingQuery = null
        settled = false
        active = 0
        total = 0
        counting = false
        return FindCommand.Clear
    }
}
