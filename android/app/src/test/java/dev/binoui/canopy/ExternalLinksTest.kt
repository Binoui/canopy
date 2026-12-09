package dev.binoui.canopy

import android.content.Intent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.canopy_android.Decision

class ExternalLinksTest {
    private val fakeDecide: (String, Boolean) -> Decision = { url, _ ->
        val lower = url.lowercase()
        when {
            lower.startsWith("http://") || lower.startsWith("https://") -> Decision.PROCEED
            lower.startsWith("file://") ||
                lower.startsWith("javascript:") ||
                lower.startsWith("content://") ||
                lower.startsWith("data:") -> Decision.REFUSE
            else -> Decision.OUTSIDE
        }
    }

    @Test
    fun incomingUrlAcceptsHttpAndHttpsViewIntents() {
        assertEquals(
            "https://example.org/article",
            incomingUrl(
                IncomingFacts(Intent.ACTION_VIEW, "https://example.org/article", fromHistory = false),
                restored = false,
                decide = fakeDecide,
            ),
        )
        assertEquals(
            "http://example.org/",
            incomingUrl(
                IncomingFacts(Intent.ACTION_VIEW, "http://example.org/", fromHistory = false),
                restored = false,
                decide = fakeDecide,
            ),
        )
    }

    @Test
    fun incomingUrlRejectsRestoredHistoryNonViewAndNonWebSchemes() {
        assertNull(
            incomingUrl(
                IncomingFacts(Intent.ACTION_VIEW, "https://example.org/", fromHistory = false),
                restored = true,
                decide = fakeDecide,
            ),
        )
        assertNull(
            incomingUrl(
                IncomingFacts(Intent.ACTION_VIEW, "https://example.org/", fromHistory = true),
                restored = false,
                decide = fakeDecide,
            ),
        )
        assertNull(
            incomingUrl(
                IncomingFacts(Intent.ACTION_MAIN, "https://example.org/", fromHistory = false),
                restored = false,
                decide = fakeDecide,
            ),
        )
        assertNull(
            incomingUrl(
                IncomingFacts(Intent.ACTION_VIEW, "file:///etc/hosts", fromHistory = false),
                restored = false,
                decide = fakeDecide,
            ),
        )
        assertNull(
            incomingUrl(
                IncomingFacts(Intent.ACTION_VIEW, "javascript:alert(1)", fromHistory = false),
                restored = false,
                decide = fakeDecide,
            ),
        )
        assertNull(
            incomingUrl(
                IncomingFacts(Intent.ACTION_VIEW, "mailto:hi@example.org", fromHistory = false),
                restored = false,
                decide = fakeDecide,
            ),
        )
    }

    @Test
    fun planOutsideLoadsValidFallbackWhenIntentHasNoData() {
        val parsed = ParsedExternalIntent(
            dataUrl = null,
            packageName = "com.example.app",
            fallbackUrl = "https://example.org/web",
        )
        assertEquals(
            OutsidePlan.LoadFallback("https://example.org/web"),
            planOutside("intent:#Intent;package=com.example.app;S.browser_fallback_url=https://example.org/web;end", parsed, "dev.binoui.canopy", fakeDecide),
        )
    }

    @Test
    fun planOutsidePreservesValidFallbackAndDropsUnsafeFallback() {
        val withValidFallback = ParsedExternalIntent(
            dataUrl = "myapp://open/42",
            packageName = "com.example.app",
            fallbackUrl = "https://example.org/fallback",
        )
        assertEquals(
            OutsidePlan.LaunchApp(
                dataUrl = "myapp://open/42",
                packageName = "com.example.app",
                requireNonBrowser = false,
                fallbackUrl = "https://example.org/fallback",
            ),
            planOutside("intent://open/42", withValidFallback, "dev.binoui.canopy", fakeDecide),
        )

        val withJavascriptFallback = ParsedExternalIntent(
            dataUrl = "myapp://open/42",
            packageName = "com.example.app",
            fallbackUrl = "javascript:alert(1)",
        )
        assertEquals(
            OutsidePlan.LaunchApp(
                dataUrl = "myapp://open/42",
                packageName = "com.example.app",
                requireNonBrowser = false,
                fallbackUrl = null,
            ),
            planOutside("intent://open/42", withJavascriptFallback, "dev.binoui.canopy", fakeDecide),
        )

        val withFileFallback = ParsedExternalIntent(
            dataUrl = null,
            packageName = "com.example.app",
            fallbackUrl = "file:///data/data/dev.binoui.canopy/files/forest.sqlite3",
        )
        assertEquals(
            OutsidePlan.Ignore,
            planOutside("intent:#Intent;end", withFileFallback, "dev.binoui.canopy", fakeDecide),
        )
    }

    @Test
    fun planOutsideNeverLaunchesSelfPackageAndStripsComponentAndSelector() {
        val selfWithFallback = ParsedExternalIntent(
            dataUrl = "https://example.org/page",
            packageName = "dev.binoui.canopy",
            fallbackUrl = "https://example.org/fallback",
            hasComponent = true,
            hasSelector = true,
        )
        assertEquals(
            OutsidePlan.LoadFallback("https://example.org/fallback"),
            planOutside("intent://example.org/page", selfWithFallback, "dev.binoui.canopy", fakeDecide),
        )

        val selfWithoutFallback = ParsedExternalIntent(
            dataUrl = "https://example.org/page",
            packageName = "dev.binoui.canopy",
            fallbackUrl = null,
        )
        assertEquals(
            OutsidePlan.Ignore,
            planOutside("intent://example.org/page", selfWithoutFallback, "dev.binoui.canopy", fakeDecide),
        )

        val withComponentAndSelector = ParsedExternalIntent(
            dataUrl = "myapp://item/1",
            packageName = "com.example.app",
            fallbackUrl = null,
            hasComponent = true,
            hasSelector = true,
        )
        assertEquals(
            OutsidePlan.LaunchApp(
                dataUrl = "myapp://item/1",
                packageName = "com.example.app",
                requireNonBrowser = false,
                fallbackUrl = null,
            ),
            planOutside("intent://item/1", withComponentAndSelector, "dev.binoui.canopy", fakeDecide),
        )
    }

    @Test
    fun planOutsideRequiresNonBrowserForPackagelessHttpIntentAndHandlesMailto() {
        val packagelessWeb = ParsedExternalIntent(
            dataUrl = "https://maps.example.org/place",
            packageName = null,
            fallbackUrl = null,
        )
        assertEquals(
            OutsidePlan.LaunchApp(
                dataUrl = "https://maps.example.org/place",
                packageName = null,
                requireNonBrowser = true,
                fallbackUrl = "https://maps.example.org/place",
            ),
            planOutside("intent://maps.example.org/place", packagelessWeb, "dev.binoui.canopy", fakeDecide),
        )

        assertEquals(
            OutsidePlan.LaunchApp(
                dataUrl = "mailto:hello@example.org",
                packageName = null,
                requireNonBrowser = false,
                fallbackUrl = null,
            ),
            planOutside("mailto:hello@example.org", parsed = null, selfPackage = "dev.binoui.canopy", decide = fakeDecide),
        )
        assertEquals(
            OutsidePlan.Ignore,
            planOutside("file:///etc/passwd", parsed = null, selfPackage = "dev.binoui.canopy", decide = fakeDecide),
        )
    }
}
