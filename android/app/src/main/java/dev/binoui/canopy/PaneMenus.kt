package dev.binoui.canopy

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import uniffi.canopy_android.PaneAction
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.WorkspaceAction

/** What can be done with a page, or with the whole tree its first page stands for. */
@Composable
internal fun PageMenu(chrome: Chrome, item: PaneItem.Page, sessions: List<SessionName>) {
    val pane = chrome.pane
    val open = pane.menu == item.key
    val dismiss = { pane.menu = null }
    var moving by remember(open) { mutableStateOf(false) }
    val tree = item.group.tree
    val page = item.row.page
    fun arrange(action: PaneAction) {
        dismiss()
        chrome.browser.arrange(action)
    }
    PopupMenu(open, dismiss, width = 272.dp) {
        if (moving) {
            MenuCaption("Move to session")
            val others = sessions.filter { it.id != item.session }
            others.forEach { session -> MenuItem(Glyph.Folder, session.title) { arrange(PaneAction.MoveTree(tree.id, session.id)) } }
            if (others.isNotEmpty()) MenuLine()
            MenuItem(Glyph.Plus, "New session") {
                pane.naming = tree.id
                arrange(PaneAction.NewSession(tree.id, null))
            }
            return@PopupMenu
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
            QuickAction(Glyph.Pencil, "Rename") { dismiss(); pane.renaming = item.key }
            QuickAction(Glyph.Branch, "Branch") { dismiss(); chrome.begin(StartRequest(StartMode.Branch, tree)) }
            QuickAction(Glyph.Note, "Note") { dismiss(); chrome.addNote(tree.id, page.id.takeUnless { item.row.waiting }) }
            QuickAction(Glyph.Pin, if (item.row.pinned) "Unpin" else "Pin", enabled = item.row.pinned || !item.row.waiting) {
                dismiss()
                chrome.pin(page.id, !item.row.pinned)
            }
        }
        MenuLine()
        if (page.kind == TabKind.NOTE && chrome.splitRoom && chrome.showing?.page?.isNative == false) {
            MenuItem(Glyph.Column, "Open beside page") { dismiss(); chrome.openBeside(page.id) }
        }
        sitePin(page.url, tree.id)?.let { ShelfAction(chrome, it, dismiss) }
        ShelfAction(chrome, ShelfPin.Tree(tree.id, tree.name), dismiss)
        if (item.whole) {
            MenuItem(Glyph.Move, "Move to session") { moving = true }
            if (item.session != null) MenuItem(Glyph.Ungroup, "Remove from session") { arrange(PaneAction.MoveTree(tree.id, null)) }
        } else {
            MenuItem(Glyph.Outward, "Make it its own tree") { arrange(PaneAction.DetachTab(page.id, null)) }
        }
        if (item.whole && item.count > 1) MenuItem(Glyph.Close, "Close all ${item.count} pages") { dismiss(); chrome.closeTree(tree.id) }
        MenuItem(Glyph.Close, "Close page") { dismiss(); chrome.close(page.id) }
    }
}

@Composable
internal fun SessionMenu(chrome: Chrome, item: PaneItem.Folder) {
    val pane = chrome.pane
    val dismiss = { pane.menu = null }
    val session = item.session
    val name = SessionName(session.id, session.title)
    PopupMenu(pane.menu == item.key, dismiss, width = 240.dp, offset = DpOffset(0.dp, 0.dp)) {
        MenuItem(Glyph.Branch, "New branch") { dismiss(); chrome.begin(StartRequest(StartMode.Branch, session.branchTree(chrome.showing?.tree?.id))) }
        MenuItem(Glyph.Plus, "New tree here") { dismiss(); chrome.begin(StartRequest(StartMode.Tree, session = name)) }
        MenuLine()
        ShelfAction(chrome, ShelfPin.Session(session.id, session.title), dismiss)
        MenuItem(Glyph.Pencil, "Rename session") { dismiss(); pane.renaming = item.key }
        val keep = session.keepImages
        MenuItem(Glyph.Download, "Keep images offline", end = { if (keep) Mark(Glyph.Check, 20.dp, palette.green) }) {
            dismiss()
            chrome.browser.workspace(WorkspaceAction.KeepSessionImages(session.id, !keep))
            chrome.say(if (keep) "Images download when opened" else "Images in this session stay on this device")
        }
        MenuItem(Glyph.Ungroup, "Ungroup") { dismiss(); chrome.browser.arrange(PaneAction.Ungroup(session.id)) }
    }
}

/** The profile in use, which opens the others and everything that is not a page. */
@Composable
internal fun AccountButton(chrome: Chrome) {
    val host = LocalProfileHost.current
    val registry = host.registry ?: return
    val current = registry.profiles.single { it.id == registry.activeId }
    var open by remember { mutableStateOf(false) }
    val dismiss = { open = false }
    fun show(sheet: ChromeSheet) {
        dismiss()
        chrome.sheet = sheet
    }
    Box {
        Box(
            Modifier.size(44.dp, 48.dp).clip(CircleShape).clickable(role = Role.Button) { open = true }
                .semantics { contentDescription = "Profile ${current.name} and settings" },
            contentAlignment = Alignment.Center,
        ) { ProfileAvatar(current, 30.dp) }
        PopupMenu(open, dismiss, width = 240.dp, offset = DpOffset(0.dp, 0.dp)) {
            MenuCaption("Profile")
            registry.profiles.forEach { profile ->
                val available = profile.canOpen(host.multiProfile)
                MenuRow(
                    profile.name,
                    Modifier.clickable(enabled = available, role = Role.Button) {
                        dismiss()
                        if (profile.id != current.id) host.choose(profile)
                    },
                    enabled = available,
                    end = { if (profile.id == current.id) Mark(Glyph.Check, 20.dp, palette.green) },
                ) { Box(Modifier.size(20.dp), Alignment.Center) { Box(Modifier.requiredSize(24.dp)) { ProfileAvatar(profile, 24.dp) } } }
            }
            MenuItem(Glyph.Person, "Manage profiles") { dismiss(); host.showPicker() }
            MenuLine()
            MenuItem(Glyph.Bookmark, "Bookmarks") { dismiss(); chrome.openBookmarks(null) }
            MenuItem(Glyph.Download, "Downloads") { show(ChromeSheet.Downloads) }
            MenuItem(Glyph.Key, "Passwords") { show(ChromeSheet.Passwords) }
            MenuItem(Glyph.Settings, "Settings") { show(ChromeSheet.Settings) }
        }
    }
}
