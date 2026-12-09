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
)

internal fun incomingUrl(
    facts: IncomingFacts,
    restored: Boolean,
    decide: (String, Boolean) -> Decision = ::decide,
): String? {
    if (restored || facts.fromHistory) return null
    if (facts.action != Intent.ACTION_VIEW) return null
    val url = facts.data?.takeIf { it.isNotBlank() } ?: return null
    return url.takeIf { decide(it, true) == Decision.PROCEED }
}

internal fun extractIncomingUrl(intent: Intent?, restored: Boolean): String? {
    if (intent == null) return null
    val fromHistory = (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0
    return incomingUrl(
        facts = IncomingFacts(
            action = intent.action,
            data = intent.dataString,
            fromHistory = fromHistory,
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
