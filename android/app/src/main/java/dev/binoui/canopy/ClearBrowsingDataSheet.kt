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

internal data class ClearBrowsingDataSelection(
    val cookies: Boolean = true,
    val siteStorage: Boolean = true,
    val cache: Boolean = true,
) {
    val isEmpty: Boolean get() = !cookies && !siteStorage && !cache

    fun summary(): String {
        val parts = buildList {
            if (cookies) add("cookies")
            if (siteStorage) add("site storage")
            if (cache) add("cache")
        }
        return when (parts.size) {
            0 -> ""
            1 -> parts[0]
            2 -> "${parts[0]} and ${parts[1]}"
            else -> parts.dropLast(1).joinToString(", ") + ", and " + parts.last()
        }
    }
}

internal fun clearedBrowsingDataNotice(selection: ClearBrowsingDataSelection): String =
    "Cleared ${selection.summary()}."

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
        onComplete: (String) -> Unit,
    ): Boolean {
        if (selection.isEmpty) return false
        val notice = clearedBrowsingDataNotice(selection)
        if (selection.siteStorage) {
            store.clearSiteStorage()
        }
        if (selection.cache) {
            store.clearCache()
        }
        if (selection.cookies) {
            store.clearCookies { onComplete(notice) }
        } else {
            onComplete(notice)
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
            manager.flush()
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
                "Remove website data stored on this device. Saved trees, bookmarks, and passwords stay untouched.",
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
                subtitle = "Local storage, databases, and offline site data",
                checked = selection.siteStorage,
                onToggle = { selection = selection.copy(siteStorage = !selection.siteStorage) },
            )
            ClearDataCheckboxRow(
                title = "Cached images and files",
                subtitle = "Frees space; pages may reload slower next time",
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
