package dev.binoui.canopy

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import java.net.URISyntaxException
import uniffi.canopy_android.Decision
import uniffi.canopy_android.decide

internal data class IncomingFacts(
    val action: String?,
    val data: String?,
    val fromHistory: Boolean,
    val sharedText: String? = null,
    val sharedSubject: String? = null,
)

internal sealed interface IncomingAction {
    data class OpenUrl(val url: String) : IncomingAction
    data object Ignore : IncomingAction
}

private val SHARED_URL_PATTERN = Regex(
    "https?://[^\\s<>\"'\\u201C\\u201D\\u2018\\u2019]+",
    RegexOption.IGNORE_CASE,
)

internal fun extractSharedUrl(
    text: String?,
    decide: (String, Boolean) -> Decision = ::decide,
): String? {
    if (text.isNullOrBlank()) return null
    for (match in SHARED_URL_PATTERN.findAll(text)) {
        val candidate = trimTrailingUrlPunctuation(match.value)
        val authority = candidate.substringAfter("://", missingDelimiterValue = "")
        if (authority.isEmpty() || authority.startsWith("/")) continue
        if (decide(candidate, true) == Decision.PROCEED) {
            return candidate
        }
    }
    return null
}

private fun trimTrailingUrlPunctuation(raw: String): String {
    var end = raw.length
    while (end > 0) {
        val last = raw[end - 1]
        val shouldStrip = when (last) {
            '.', ',', ';', ':', '!', '?', '>', '\'', '"', '\u201D', '\u2019' -> true
            ')' -> countChar(raw, end, ')') > countChar(raw, end, '(')
            ']' -> countChar(raw, end, ']') > countChar(raw, end, '[')
            '}' -> countChar(raw, end, '}') > countChar(raw, end, '{')
            else -> false
        }
        if (!shouldStrip) break
        end--
    }
    return raw.substring(0, end)
}

private fun countChar(value: String, limit: Int, target: Char): Int {
    var count = 0
    for (i in 0 until limit) {
        if (value[i] == target) count++
    }
    return count
}

internal fun resolveIncomingAction(
    facts: IncomingFacts,
    restored: Boolean,
    decide: (String, Boolean) -> Decision = ::decide,
): IncomingAction {
    if (restored || facts.fromHistory) return IncomingAction.Ignore
    return when (facts.action) {
        Intent.ACTION_VIEW -> {
            val url = facts.data?.trim()?.takeIf { it.isNotEmpty() }
                ?.takeIf { decide(it, true) == Decision.PROCEED }
            if (url != null) IncomingAction.OpenUrl(url) else IncomingAction.Ignore
        }
        Intent.ACTION_SEND -> {
            val url = extractSharedUrl(facts.sharedText, decide)
                ?: extractSharedUrl(facts.sharedSubject, decide)
            if (url != null) IncomingAction.OpenUrl(url) else IncomingAction.Ignore
        }
        else -> IncomingAction.Ignore
    }
}

internal fun incomingUrl(
    facts: IncomingFacts,
    restored: Boolean,
    decide: (String, Boolean) -> Decision = ::decide,
): String? = (resolveIncomingAction(facts, restored, decide) as? IncomingAction.OpenUrl)?.url

internal fun extractIncomingUrl(intent: Intent?, restored: Boolean): String? {
    if (intent == null) return null
    val fromHistory = (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0
    return incomingUrl(
        facts = IncomingFacts(
            action = intent.action,
            data = intent.dataString,
            fromHistory = fromHistory,
            sharedText = intent.getStringExtra(Intent.EXTRA_TEXT),
            sharedSubject = intent.getStringExtra(Intent.EXTRA_SUBJECT),
        ),
        restored = restored,
    )
}

internal data class ParsedExternalIntent(
    val dataUrl: String?,
    val packageName: String?,
    val fallbackUrl: String?,
    val hasComponent: Boolean = false,
    val hasSelector: Boolean = false,
)

internal sealed interface OutsidePlan {
    data class LaunchApp(
        val dataUrl: String?,
        val packageName: String?,
        val requireNonBrowser: Boolean,
        val fallbackUrl: String?,
    ) : OutsidePlan

    data class LoadFallback(val url: String) : OutsidePlan

    data object Ignore : OutsidePlan
}

internal fun planOutside(
    rawUrl: String,
    parsed: ParsedExternalIntent?,
    selfPackage: String,
    decide: (String, Boolean) -> Decision = ::decide,
): OutsidePlan {
    val validFallback = parsed?.fallbackUrl
        ?.takeIf { it.isNotBlank() && decide(it, true) == Decision.PROCEED }

    if (parsed != null) {
        val targetPackage = parsed.packageName?.takeIf { it.isNotBlank() }
        if (targetPackage == selfPackage) {
            return validFallback?.let(OutsidePlan::LoadFallback) ?: OutsidePlan.Ignore
        }
        val data = parsed.dataUrl?.takeIf { it.isNotBlank() }
            ?: return validFallback?.let(OutsidePlan::LoadFallback) ?: OutsidePlan.Ignore

        return when (decide(data, true)) {
            Decision.REFUSE -> validFallback?.let(OutsidePlan::LoadFallback) ?: OutsidePlan.Ignore
            Decision.PROCEED -> if (targetPackage == null) {
                OutsidePlan.LaunchApp(
                    dataUrl = data,
                    packageName = null,
                    requireNonBrowser = true,
                    fallbackUrl = validFallback ?: data,
                )
            } else {
                OutsidePlan.LaunchApp(
                    dataUrl = data,
                    packageName = targetPackage,
                    requireNonBrowser = false,
                    fallbackUrl = validFallback,
                )
            }
            Decision.OUTSIDE -> OutsidePlan.LaunchApp(
                dataUrl = data,
                packageName = targetPackage,
                requireNonBrowser = false,
                fallbackUrl = validFallback,
            )
        }
    }

    if (rawUrl.isBlank() || decide(rawUrl, true) == Decision.REFUSE) return OutsidePlan.Ignore
    return OutsidePlan.LaunchApp(
        dataUrl = rawUrl,
        packageName = null,
        requireNonBrowser = false,
        fallbackUrl = null,
    )
}

internal fun launchOutside(
    context: Context,
    rawUrl: String,
    onFallback: (String) -> Unit,
) {
    val parsed = if (rawUrl.startsWith("intent:", ignoreCase = true)) {
        try {
            val intent = Intent.parseUri(rawUrl, Intent.URI_INTENT_SCHEME)
            ParsedExternalIntent(
                dataUrl = intent.dataString,
                packageName = intent.`package`,
                fallbackUrl = intent.getStringExtra("browser_fallback_url"),
                hasComponent = intent.component != null,
                hasSelector = intent.selector != null,
            )
        } catch (_: URISyntaxException) {
            return
        }
    } else {
        null
    }

    when (val plan = planOutside(rawUrl, parsed, context.packageName)) {
        OutsidePlan.Ignore -> Unit
        is OutsidePlan.LoadFallback -> onFallback(plan.url)
        is OutsidePlan.LaunchApp -> {
            // Rebuild a fresh browsable VIEW intent so parsed action, component, selector, extras, and grant flags never pass through.
            val intent = Intent(Intent.ACTION_VIEW, plan.dataUrl?.let(Uri::parse))
                .addCategory(Intent.CATEGORY_BROWSABLE)
            plan.packageName?.let(intent::setPackage)
            if (plan.requireNonBrowser && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                intent.addFlags(Intent.FLAG_ACTIVITY_REQUIRE_NON_BROWSER)
            }
            try {
                context.startActivity(intent)
            } catch (_: ActivityNotFoundException) {
                plan.fallbackUrl?.let(onFallback)
            } catch (_: SecurityException) {
                plan.fallbackUrl?.let(onFallback)
            }
        }
    }
}
