package dev.binoui.canopy

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.launch
import uniffi.canopy_android.BlockingState
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.Frame
import uniffi.canopy_android.LinkChoice
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.SearchEngine
import uniffi.canopy_android.SearchPreset
import uniffi.canopy_android.Status
import uniffi.canopy_android.ThemeMode
import uniffi.canopy_android.TreeAct
import uniffi.canopy_android.syncServerPreset

/** Whichever sheet or dialog [Chrome.sheet] names. */
@Composable
internal fun ChromeSheets(chrome: Chrome, frame: Frame?, panel: PanelData?, theme: ThemeMode) {
    val browser = chrome.browser
    val pictures = browser.pictures
    val showing = frame?.showing
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val dismiss = { chrome.sheet = null }
    var syncServer by remember { mutableStateOf(syncServerPreset().orEmpty()) }
    var syncEmail by rememberSaveable { mutableStateOf("") }
    var syncAuthMode by rememberSaveable { mutableStateOf<SyncAuthMode>(SyncAuthMode.Code.Create) }
    when (val sheet = chrome.sheet) {
        null -> Unit
        is ChromeSheet.Link -> LinkSheet(chrome, sheet.offer) { browser.send(BrowserInput.ChooseLink(sheet.offer.id, it)) }
        is ChromeSheet.Image -> ImageSheet(
            offer = sheet.offer,
            pictures = pictures,
            dismiss = dismiss,
            onOpen = { browser.send(BrowserInput.ChooseLink(sheet.offer.id, LinkChoice.OPEN)) },
            onNewTree = { browser.send(BrowserInput.ChooseLink(sheet.offer.id, LinkChoice.NEW_TREE)) },
            onDownload = { browser.downloadImage(sheet.offer.page, sheet.offer.url) },
            onCopy = { chrome.copy("Image link", sheet.offer.url, "Image link copied") },
            onShare = { chrome.share(sheet.offer.url) },
        )
        is ChromeSheet.Actions -> ActionSheetView(
            sheet = sheet.sheet,
            pictures = pictures,
            dismiss = dismiss,
            onPageAct = { page, act ->
                dismiss()
                browser.send(dispatchPageAction(page, act))
            },
            onTreeAct = { tree, act ->
                when (val outcome = dispatchTreeAction(tree, act)) {
                    is TreeActionOutcome.OpenNote -> chrome.sheet = ChromeSheet.Note(outcome.tree, outcome.text)
                    is TreeActionOutcome.OpenRename -> chrome.sheet = ChromeSheet.Rename(outcome.tree, outcome.initialName)
                    is TreeActionOutcome.Send -> {
                        dismiss()
                        browser.send(outcome.input)
                    }
                }
            },
        )
        is ChromeSheet.Note -> TreeNoteDialog(sheet.text, dismiss) { text ->
            dismiss()
            browser.send(BrowserInput.TreeAct(sheet.tree, TreeAct.Note(text)))
        }
        is ChromeSheet.Rename -> RenameDialog(sheet.initialName, dismiss) { name ->
            dismiss()
            browser.send(BrowserInput.TreeAct(sheet.tree, TreeAct.Rename(name)))
        }
        ChromeSheet.Queue -> QueueSheet(
            queue = (panel as? PanelData.Queue)?.queue?.takeIf { it.tree.id == showing?.tree?.id },
            waiting = showing?.next?.waiting ?: 0u,
            pictures = pictures,
            dismiss = dismiss,
            onOpen = chrome::openWaiting,
            onQuick = { page, act -> browser.send(BrowserInput.PageAct(page, act)) },
        )
        ChromeSheet.PageMenu -> if (showing != null) {
            val engine by browser.engine.collectAsState()
            PageMenuSheet(chrome, showing, loading = showing.status is Status.Loading || engine.progress in 1..99)
        }
        is ChromeSheet.Bookmarks -> BookmarksSheet(
            bookmarks = (panel as? PanelData.Bookmarks)?.list,
            query = chrome.bookmarksQuery,
            pictures = pictures,
            activeUndo = chrome.bookmarksFeedback.undo,
            notice = chrome.bookmarksFeedback.notice,
            onQueryChange = { chrome.bookmarksQuery = it },
            dismiss = chrome::closeBookmarks,
            onOpen = { bookmark ->
                chrome.closeBookmarks()
                chrome.closePane()
                browser.send(BrowserInput.Pick(sheet.destination?.let { OmniboxPick.Navigate(bookmark.url, it) } ?: bookmark.open))
            },
            onBookmarkAction = { action ->
                val prior = chrome.bookmarksFeedback
                val result = browser.sendResult(BrowserInput.Bookmark(action))
                chrome.bookmarksFeedback = chrome.bookmarksFeedback.afterMutation(prior, result)
                result
            },
            onUndo = { token ->
                chrome.bookmarksFeedback = chrome.bookmarksFeedback.copy(undo = null)
                browser.send(BrowserInput.Undo(token))
            },
            onDismissUndo = { token ->
                chrome.bookmarksFeedback = chrome.bookmarksFeedback.copy(undo = null)
                browser.send(BrowserInput.ForgetUndo(token))
            },
            onDismissNotice = { chrome.bookmarksFeedback = chrome.bookmarksFeedback.copy(notice = null) },
        )
        ChromeSheet.Downloads -> {
            val active by browser.activeDownloads.collectAsState()
            DownloadsSheet(
                activeDownloads = active,
                downloads = (panel as? PanelData.Downloads)?.entries,
                dismiss = dismiss,
                onCancelActive = browser::cancelDownload,
                onOpen = { entry -> scope.launch { openDownloadFile(context, entry)?.let(chrome::say) } },
                onShare = { entry -> scope.launch { shareDownloadFile(context, entry)?.let(chrome::say) } },
                onRemove = browser::removeDownload,
            )
        }
        ChromeSheet.Passwords -> PasswordsSheet(
            passwords = browser.passwords,
            pictures = pictures,
            dismiss = dismiss,
            onNotice = chrome::say,
            onDeleted = { token ->
                chrome.offerUndo("Password deleted", {
                    browser.passwords.undoDelete(token).onFailure { chrome.say(it.message ?: "Could not restore password.") }
                })
            },
        )
        ChromeSheet.Settings -> {
            val sync by browser.syncStatus.collectAsState()
            val passwords by browser.passwords.state.collectAsState()
            SettingsSheet(
                browser = browser,
                revision = frame?.revision ?: 0uL,
                theme = theme,
                blocking = frame?.blocking ?: BlockingState(on = true, detail = null),
                captureEnabled = frame?.captureEnabled ?: true,
                searchEngine = frame?.searchEngine ?: SearchEngine.Preset(SearchPreset.DUCK_DUCK_GO),
                syncStatus = sync,
                autofillEnabled = passwords.autofillEnabled,
                dismiss = dismiss,
                onTheme = { browser.send(BrowserInput.Theme(it)) },
                onBlocking = { browser.send(BrowserInput.SetBlocking(it)) },
                onCaptureEnabled = { browser.send(BrowserInput.SetCaptureEnabled(it)) },
                onSearchEngine = { browser.send(BrowserInput.SetSearchEngine(it)) },
                onSync = { chrome.sheet = ChromeSheet.Sync },
                onDownloads = { chrome.sheet = ChromeSheet.Downloads },
                onPasswords = { chrome.sheet = ChromeSheet.Passwords },
                onClearBrowsingData = { chrome.sheet = ChromeSheet.ClearBrowsingData },
            )
        }
        ChromeSheet.ClearBrowsingData -> ClearBrowsingDataSheet(
            dismiss = dismiss,
            onClear = { selection ->
                dismiss()
                browser.clearBrowsingData(selection, chrome::say)
            },
        )
        ChromeSheet.Sync -> {
            val sync by browser.syncStatus.collectAsState()
            val error by browser.error.collectAsState()
            SyncSheet(
                status = sync,
                requestError = error,
                server = syncServer,
                email = syncEmail,
                authMode = syncAuthMode,
                onServerChange = { syncServer = it },
                onEmailChange = { syncEmail = it },
                onModeChange = { syncAuthMode = it },
                onBack = { chrome.sheet = ChromeSheet.Settings },
                dismiss = dismiss,
                onRequest = browser::sync,
                previewCode = browser::previewSyncCode,
                onCopySecret = browser.passwords::copySecret,
            )
        }
        is ChromeSheet.SavedText -> {
            val saved = (panel as? PanelData.SavedText)?.takeIf { it.page == sheet.page && it.requested == sheet.capture }
            SavedTextSheet(
                view = saved?.view,
                loading = saved == null,
                dismiss = dismiss,
                onSelectCapture = { chrome.sheet = ChromeSheet.SavedText(sheet.page, it) },
                onCopy = { chrome.copy("Saved text", it, "Saved text copied") },
                onOpenLive = { browser.send(BrowserInput.OpenSavedLive(it)) },
            )
        }
    }
}
