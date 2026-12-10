package dev.binoui.canopy

import android.content.Context
import android.webkit.CookieManager
import android.webkit.WebStorage
import android.webkit.WebView
import androidx.annotation.MainThread
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

internal enum class BrowsingDataCategory(val label: String) {
    Cookies("cookies"),
    SiteStorage("site storage"),
    Cache("cache"),
}

internal data class ClearBrowsingDataOutcome(
    val cleared: List<BrowsingDataCategory>,
    val failed: List<BrowsingDataCategory>,
) {
    val hasFailures: Boolean get() = failed.isNotEmpty()
}

internal fun formatCategoryList(categories: List<BrowsingDataCategory>): String {
    val parts = categories.map(BrowsingDataCategory::label)
    return when (parts.size) {
        0 -> ""
        1 -> parts[0]
        2 -> "${parts[0]} and ${parts[1]}"
        else -> parts.dropLast(1).joinToString(", ") + ", and " + parts.last()
    }
}

internal data class ClearBrowsingDataSelection(
    val cookies: Boolean = true,
    val siteStorage: Boolean = true,
    val cache: Boolean = true,
) {
    val isEmpty: Boolean get() = !cookies && !siteStorage && !cache

    fun categories(): List<BrowsingDataCategory> = buildList {
        if (cookies) add(BrowsingDataCategory.Cookies)
        if (siteStorage) add(BrowsingDataCategory.SiteStorage)
        if (cache) add(BrowsingDataCategory.Cache)
    }

    fun summary(): String = formatCategoryList(categories())
}

internal fun clearedBrowsingDataNotice(outcome: ClearBrowsingDataOutcome): String = when {
    outcome.cleared.isNotEmpty() && outcome.failed.isEmpty() ->
        "Cleared ${formatCategoryList(outcome.cleared)}."
    outcome.cleared.isNotEmpty() && outcome.failed.isNotEmpty() ->
        "Cleared ${formatCategoryList(outcome.cleared)}. Could not clear ${formatCategoryList(outcome.failed)}."
    outcome.failed.isNotEmpty() ->
        "Could not clear ${formatCategoryList(outcome.failed)}."
    else -> ""
}

internal fun clearedBrowsingDataNotice(selection: ClearBrowsingDataSelection): String =
    clearedBrowsingDataNotice(ClearBrowsingDataOutcome(cleared = selection.categories(), failed = emptyList()))

internal interface BrowsingDataStore {
    fun clearCookies(onComplete: () -> Unit)
    fun clearSiteStorage()
    fun clearCache()
}

internal class ClearBrowsingDataDispatcher(
    private val store: BrowsingDataStore,
) {
    fun clear(
        selection: ClearBrowsingDataSelection,
        onComplete: (ClearBrowsingDataOutcome) -> Unit,
    ): Boolean {
        if (selection.isEmpty) return false
        val cleared = linkedSetOf<BrowsingDataCategory>()
        val failed = linkedSetOf<BrowsingDataCategory>()

        if (selection.siteStorage) {
            try {
                store.clearSiteStorage()
                cleared.add(BrowsingDataCategory.SiteStorage)
            } catch (_: Throwable) {
                failed.add(BrowsingDataCategory.SiteStorage)
            }
        }
        if (selection.cache) {
            try {
                store.clearCache()
                cleared.add(BrowsingDataCategory.Cache)
            } catch (_: Throwable) {
                failed.add(BrowsingDataCategory.Cache)
            }
        }

        fun finish() {
            val orderedCleared = BrowsingDataCategory.entries.filter { it in cleared }
            val orderedFailed = BrowsingDataCategory.entries.filter { it in failed }
            onComplete(ClearBrowsingDataOutcome(orderedCleared, orderedFailed))
        }

        if (selection.cookies) {
            var completed = false
            try {
                store.clearCookies {
                    if (completed) return@clearCookies
                    completed = true
                    cleared.add(BrowsingDataCategory.Cookies)
                    finish()
                }
            } catch (_: Throwable) {
                if (!completed) {
                    completed = true
                    failed.add(BrowsingDataCategory.Cookies)
                    finish()
                }
            }
        } else {
            finish()
        }
        return true
    }
}

@MainThread
internal class AndroidBrowsingDataStore(
    private val context: Context,
    private val clearAttachedWebViewsCache: () -> Boolean,
) : BrowsingDataStore {
    override fun clearCookies(onComplete: () -> Unit) {
        val manager = CookieManager.getInstance()
        manager.removeAllCookies {
            runCatching { manager.flush() }
            onComplete()
        }
    }

    override fun clearSiteStorage() {
        WebStorage.getInstance().deleteAllData()
    }

    override fun clearCache() {
        if (clearAttachedWebViewsCache()) return
        val fallback = WebView(context)
        try {
            fallback.clearCache(true)
        } finally {
            fallback.destroy()
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ClearBrowsingDataSheet(
    dismiss: () -> Unit,
    onClear: (ClearBrowsingDataSelection) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    var selection by remember { mutableStateOf(ClearBrowsingDataSelection()) }
    var confirming by remember { mutableStateOf(false) }

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                "Clear browsing data",
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.padding(horizontal = 4.dp),
            )
            Text(
                "Remove website data stored on this device. Your trees, reading history, and saved passwords stay untouched.",
                style = MaterialTheme.typography.bodySmall,
                color = colors.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 4.dp),
            )
            ClearDataCheckboxRow(
                title = "Cookies",
                subtitle = "Signs you out of most websites",
                checked = selection.cookies,
                onToggle = { selection = selection.copy(cookies = !selection.cookies) },
            )
            ClearDataCheckboxRow(
                title = "Site storage",
                subtitle = "WebView site data (localStorage, IndexedDB, WebSQL, and origin storage)",
                checked = selection.siteStorage,
                onToggle = { selection = selection.copy(siteStorage = !selection.siteStorage) },
            )
            ClearDataCheckboxRow(
                title = "Cached images and files",
                subtitle = "Frees space. Pages may load slower next time.",
                checked = selection.cache,
                onToggle = { selection = selection.copy(cache = !selection.cache) },
            )
            Row(
                Modifier.fillMaxWidth().padding(top = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(
                    onClick = dismiss,
                    modifier = Modifier.heightIn(min = 44.dp),
                ) {
                    Text("Cancel")
                }
                Button(
                    onClick = { confirming = true },
                    enabled = !selection.isEmpty,
                    modifier = Modifier.heightIn(min = 44.dp),
                ) {
                    Text("Clear data")
                }
            }
        }
    }

    if (confirming) {
        AlertDialog(
            onDismissRequest = { confirming = false },
            title = { Text("Clear browsing data?") },
            text = {
                Text("This will permanently clear ${selection.summary()} from this device.")
            },
            dismissButton = {
                TextButton(onClick = { confirming = false }) {
                    Text("Cancel")
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        confirming = false
                        onClear(selection)
                    },
                ) {
                    Text("Clear")
                }
            },
        )
    }
}

@Composable
private fun ClearDataCheckboxRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onToggle: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        onClick = onToggle,
        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
        color = colors.surfaceContainerLow,
        contentColor = colors.onSurface,
        shape = RoundedCornerShape(14.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(start = 8.dp, end = 14.dp, top = 8.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Checkbox(checked = checked, onCheckedChange = null)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, style = MaterialTheme.typography.titleSmall)
                Text(
                    subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                )
            }
        }
    }
}
