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
    fun extractSharedUrlHandlesBareEmbeddedPunctuatedAndBalancedUrls() {
        assertEquals(
            "https://example.org/shared",
            extractSharedUrl("https://example.org/shared", fakeDecide),
        )
        assertEquals(
            "https://example.org/a",
            extractSharedUrl("Check this out: (https://example.org/a).", fakeDecide),
        )
        assertEquals(
            "https://en.wikipedia.org/wiki/Rust_(programming_language)",
            extractSharedUrl("Read https://en.wikipedia.org/wiki/Rust_(programming_language).", fakeDecide),
        )
        assertEquals(
            "http://example.org/first",
            extractSharedUrl("First http://example.org/first and second https://example.org/second", fakeDecide),
        )
        assertEquals(
            "https://example.org/quoted",
            extractSharedUrl("Shared \"https://example.org/quoted\"!", fakeDecide),
        )
        assertEquals(
            "https://example.org/balanced[1]{a}",
            extractSharedUrl("See [https://example.org/balanced[1]{a}]})", fakeDecide),
        )
        val manyClosingParens = "https://example.org/fast" + ")".repeat(20_000)
        assertEquals(
            "https://example.org/fast",
            extractSharedUrl(manyClosingParens, fakeDecide),
        )
    }

    @Test
    fun resolveIncomingActionAcceptsStyledCharSequenceShares() {
        class StyledText(private val delegate: String) : CharSequence by delegate {
            override fun toString(): String = delegate
        }

        assertEquals(
            IncomingAction.OpenUrl("https://example.org/styled-text"),
            resolveIncomingAction(
                IncomingFacts(
                    action = Intent.ACTION_SEND,
                    data = null,
                    fromHistory = false,
                    sharedText = StyledText("Read this: https://example.org/styled-text."),
                ),
                restored = false,
                decide = fakeDecide,
            ),
        )
        assertEquals(
            IncomingAction.OpenUrl("https://example.org/styled-subject"),
            resolveIncomingAction(
                IncomingFacts(
                    action = Intent.ACTION_SEND,
                    data = null,
                    fromHistory = false,
                    sharedText = StyledText("Notes only"),
                    sharedSubject = StyledText("https://example.org/styled-subject"),
                ),
                restored = false,
                decide = fakeDecide,
            ),
        )
    }

    @Test
    fun resolveIncomingActionHandlesActionSendAndRejectsUnsafeOrRestored() {
        assertEquals(
            IncomingAction.OpenUrl("https://example.org/from-text"),
            resolveIncomingAction(
                IncomingFacts(
                    action = Intent.ACTION_SEND,
                    data = null,
                    fromHistory = false,
                    sharedText = "Great read https://example.org/from-text",
                    sharedSubject = "https://example.org/from-subject",
                ),
                restored = false,
                decide = fakeDecide,
            ),
        )
        assertEquals(
            IncomingAction.OpenUrl("https://example.org/from-subject"),
            resolveIncomingAction(
                IncomingFacts(
                    action = Intent.ACTION_SEND,
                    data = null,
                    fromHistory = false,
                    sharedText = "No link in body",
                    sharedSubject = "https://example.org/from-subject",
                ),
                restored = false,
                decide = fakeDecide,
            ),
        )

        for (badText in listOf(
            null,
            "",
            "   ",
            "just plain notes without a link",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "mailto:hi@example.org",
            "content://media/external/file/1",
            "https://",
        )) {
            assertEquals(
                "Expected ignore for $badText",
                IncomingAction.Ignore,
                resolveIncomingAction(
                    IncomingFacts(
                        action = Intent.ACTION_SEND,
                        data = null,
                        fromHistory = false,
                        sharedText = badText,
                    ),
                    restored = false,
                    decide = fakeDecide,
                ),
            )
        }

        assertEquals(
            IncomingAction.Ignore,
            resolveIncomingAction(
                IncomingFacts(
                    action = Intent.ACTION_SEND,
                    data = null,
                    fromHistory = false,
                    sharedText = "https://example.org/restored",
                ),
                restored = true,
                decide = fakeDecide,
            ),
        )
        assertEquals(
            IncomingAction.Ignore,
            resolveIncomingAction(
                IncomingFacts(
                    action = Intent.ACTION_SEND,
                    data = null,
                    fromHistory = true,
                    sharedText = "https://example.org/history",
                ),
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
