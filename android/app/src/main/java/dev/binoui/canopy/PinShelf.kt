package dev.binoui.canopy

import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.net.URI
import java.util.concurrent.atomic.AtomicLong
import org.json.JSONArray
import org.json.JSONException
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.PaneEntry
import uniffi.canopy_android.SiteLink
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TreeId

private val siteTokens = AtomicLong()

internal sealed interface ShelfPin {
    val key: String
    val label: String

    data class Site(val address: String, val tree: TreeId, override val label: String) : ShelfPin {
        val token = siteTokens.incrementAndGet().toULong()
        override val key get() = "site:$label"
    }

    data class Tree(val id: TreeId, override val label: String) : ShelfPin {
        override val key get() = "tree:${id.rootUlid}"
    }

    data class Session(val id: String, override val label: String) : ShelfPin {
        override val key get() = "session:$id"
    }
}

internal fun sitePin(address: String, tree: TreeId): ShelfPin.Site? {
    val url = runCatching { URI(address) }.getOrNull() ?: return null
    if (url.scheme !in listOf("https", "http") || url.rawUserInfo != null) return null
    val site = url.host?.lowercase()?.removePrefix("www.") ?: return null
    return ShelfPin.Site(address, tree, site)
}

internal fun List<ShelfPin>.relinked(link: SiteLink): List<ShelfPin> = map { pin ->
    if (pin is ShelfPin.Site && pin.token == link.token) pin.copy(tree = link.tree) else pin
}

internal enum class PinAction(val label: String) {
    Resume("Resume"), SavedAddress("Open saved address"), ShowMap("Show map"), Return("Return to page"),
}

internal data class PaneContext(private val entries: List<PaneEntry>) {
    val sessions = entries.filterIsInstance<PaneEntry.Session>().map { it.session }
    val groups = entries.flatMap {
        when (it) {
            is PaneEntry.Tree -> listOf(it.group)
            is PaneEntry.Session -> it.session.trees
        }
    }

    val notes = groups.flatMap { group ->
        group.rows.mapNotNull { row ->
            if (row.page.kind == TabKind.NOTE) OpenNote(row.page, group.tree.id) else null
        }
    }

    fun title(pin: ShelfPin): String = when (pin) {
        is ShelfPin.Site -> pin.label
        is ShelfPin.Tree -> groups.find { it.tree.id == pin.id }?.tree?.name ?: pin.label
        is ShelfPin.Session -> sessions.find { it.id == pin.id }?.title ?: pin.label
    }

    fun action(pin: ShelfPin, tree: TreeId?, page: PageBadge?, mapped: Boolean, treeMap: TreeId?): PinAction = when {
        !active(pin, tree, page) -> PinAction.Resume
        pin is ShelfPin.Site -> PinAction.SavedAddress
        mapped && treeMap == (pin as? ShelfPin.Tree)?.id -> PinAction.Return
        else -> PinAction.ShowMap
    }

    fun active(pin: ShelfPin, tree: TreeId?, page: PageBadge?): Boolean = when (pin) {
        is ShelfPin.Site -> tree == pin.tree && page != null && page.site == pin.label && !page.isNative
        is ShelfPin.Tree -> tree == pin.id
        is ShelfPin.Session -> sessions.find { it.id == pin.id }?.trees?.any { it.tree.id == tree } == true
    }
}

internal class PinShelf(private val preferences: SharedPreferences) {
    var pins by mutableStateOf(read())
        private set

    private fun read(): List<ShelfPin> {
        val saved = preferences.getString("pins", null) ?: return emptyList()
        val rows = try {
            JSONArray(saved)
        } catch (_: JSONException) {
            return emptyList()
        }
        return (0 until rows.length()).mapNotNull { index ->
            val row = rows.optJSONArray(index) ?: return@mapNotNull null
            val id = row.optString(1).takeIf { it.isNotBlank() } ?: return@mapNotNull null
            val value = row.optString(2).takeIf { it.isNotBlank() } ?: return@mapNotNull null
            when (row.optString(0)) {
                "site" -> sitePin(value, TreeId(id))
                "tree" -> ShelfPin.Tree(TreeId(id), value)
                "session" -> ShelfPin.Session(id, value)
                else -> null
            }
        }.distinctBy { it.key }
    }

    fun put(pin: ShelfPin) = save(pins.filterNot { it.key == pin.key } + pin)
    fun remove(pin: ShelfPin) = save(pins.filterNot { it.key == pin.key })

    fun relink(link: SiteLink) {
        val updated = pins.relinked(link)
        if (updated != pins) save(updated)
    }

    private fun save(items: List<ShelfPin>) {
        val rows = JSONArray()
        for (pin in items) rows.put(when (pin) {
            is ShelfPin.Site -> JSONArray().put("site").put(pin.tree.rootUlid).put(pin.address)
            is ShelfPin.Tree -> JSONArray().put("tree").put(pin.id.rootUlid).put(pin.label)
            is ShelfPin.Session -> JSONArray().put("session").put(pin.id).put(pin.label)
        })
        preferences.edit().putString("pins", rows.toString()).apply()
        pins = items
    }
}
