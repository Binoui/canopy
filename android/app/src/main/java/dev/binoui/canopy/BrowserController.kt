package dev.binoui.canopy

import android.app.ActivityManager
import android.app.Application
import android.graphics.Bitmap
import android.util.Log
import android.widget.FrameLayout
import androidx.annotation.MainThread
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.canopy_android.BlocklistRefresh
import uniffi.canopy_android.BookmarksList
import uniffi.canopy_android.BrowserException
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.CaptureId
import uniffi.canopy_android.ChromeEffect
import uniffi.canopy_android.DownloadEntry
import uniffi.canopy_android.EngineHistory
import uniffi.canopy_android.FlowMap
import uniffi.canopy_android.Frame
import uniffi.canopy_android.LibraryList
import uniffi.canopy_android.LibraryPlace
import uniffi.canopy_android.LibraryQuery
import uniffi.canopy_android.MobileBrowser
import uniffi.canopy_android.MobileVault
import uniffi.canopy_android.Omnibox
import uniffi.canopy_android.OmniboxPick
import uniffi.canopy_android.OmniboxQuery
import uniffi.canopy_android.PageId
import uniffi.canopy_android.PaneAction
import uniffi.canopy_android.PaneEntry
import uniffi.canopy_android.SavedTextView
import uniffi.canopy_android.StartScreenData
import uniffi.canopy_android.SyncCodeAction
import uniffi.canopy_android.SyncCodePreview
import uniffi.canopy_android.SyncRequest
import uniffi.canopy_android.SyncState
import uniffi.canopy_android.SyncStatus
import uniffi.canopy_android.SyncWaker
import uniffi.canopy_android.TreeAct
import uniffi.canopy_android.Update
import uniffi.canopy_android.WorkspaceAction

internal class OrderedMailbox<T> {
    private val pending = Channel<T>(Channel.UNLIMITED)

    fun send(message: T): Boolean = pending.trySend(message).isSuccess

    fun close() {
        pending.close()
    }

    suspend fun receiveAll(handle: suspend (T) -> Unit) {
        for (message in pending) handle(message)
    }
}

/** The side pane's open pages. With a [query] it holds what that finds. */
internal data class PaneList(val query: String, val entries: List<PaneEntry>, val full: PaneContext)

internal data class PublishedOmnibox(val generation: Long, val query: OmniboxQuery, val result: Omnibox)

internal class OmniboxTracker {
    private val current = MutableStateFlow<PublishedOmnibox?>(null)
    private var generation = 0L

    val state: StateFlow<PublishedOmnibox?> = current.asStateFlow()

    fun nextGeneration(): Long = ++generation

    fun isCurrent(gen: Long): Boolean = gen == generation

    fun publish(gen: Long, query: OmniboxQuery, result: Omnibox): Boolean {
        if (gen != generation) return false
        current.value = PublishedOmnibox(gen, query, result)
        return true
    }

    fun shouldSurfaceError(gen: Long): Boolean = gen == generation

    fun clear() {
        generation++
        current.value = null
    }

    fun resolveSubmit(query: OmniboxQuery): OmniboxPick? =
        current.value?.takeIf { it.generation == generation && it.query == query }?.result?.defaultPick
}

internal sealed interface Panel {
    data object Start : Panel
    data class Bookmarks(val query: String) : Panel
    data class History(val query: String, val limit: Int) : Panel
    data object Queue : Panel
    data class SavedText(val page: PageId, val capture: CaptureId?) : Panel
    data object Downloads : Panel
}

internal sealed interface PanelData {
    data class Start(val data: StartScreenData) : PanelData
    data class Bookmarks(val list: BookmarksList) : PanelData
    data class History(val saved: LibraryList, val closed: LibraryList) : PanelData
    data class Queue(val queue: uniffi.canopy_android.Queue?) : PanelData
    data class SavedText(val page: PageId, val requested: CaptureId?, val view: SavedTextView?) : PanelData
    data class Downloads(val entries: List<DownloadEntry>) : PanelData
}

@MainThread
internal class BrowserController(
    private val application: Application,
    private val storage: ProfileStorage,
    downloadTracker: ActiveDownloadTracker,
) {
    private sealed interface Message {
        data class AttachVault(val vault: MobileVault) : Message
        data class Send(
            val attachment: Long,
            val input: BrowserInput,
            val reply: CompletableDeferred<Result<Unit>>? = null,
        ) : Message
        data class SaveNote(val draft: NoteDraft) : Message
        data class SendGlobal(val input: BrowserInput) : Message
        data class Sync(val request: SyncRequest) : Message
        data object SyncPump : Message
        data class ReadPanel(val attachment: Long, val generation: Long, val panel: Panel) : Message
        data class ReadMap(val attachment: Long) : Message
        data class ReadPane(val attachment: Long, val query: String) : Message
        data class ReadOmnibox(val attachment: Long, val generation: Long, val query: OmniboxQuery) : Message
        data class SubmitOmnibox(val attachment: Long, val query: OmniboxQuery) : Message
    }

    private data class ChromeMessage(val attachment: Long, val effect: ChromeEffect)

    private val webProfile = WebViewProfile(storage)
    private val lifetime = SupervisorJob()
    private val scope = CoroutineScope(lifetime + Dispatchers.Main)
    private var messages: Job? = null
    private var memoryRecovery: Job? = null
    private var closing = false
    private val drafts = mutableMapOf<PageId, NoteDraft>()
    private var activeNote: NoteDraft? = null
    private val imageNetwork = ImageNetwork(application) { wifi ->
        scope.launch { sendGlobal(BrowserInput.Workspace(WorkspaceAction.SetImageWifi(wifi))) }
    }
    private val worker = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "Canopy store")
    }.asCoroutineDispatcher()
    private val mailbox = OrderedMailbox<Message>()
    private val chromeEvents = Channel<ChromeMessage>(Channel.UNLIMITED)
    private val noticesChannel = Channel<String>(Channel.UNLIMITED)
    private val currentFrame = MutableStateFlow<Frame?>(null)
    private val currentPanel = MutableStateFlow<PanelData?>(null)
    private val currentMap = MutableStateFlow<FlowMap?>(null)
    private val currentPane = MutableStateFlow<PaneList?>(null)
    private val currentError = MutableStateFlow<String?>(null)
    private val currentEngine = MutableStateFlow(EngineChrome())
    private val currentSyncStatus = MutableStateFlow(SyncStatus(SyncState.Off, null, null))
    private val transfers = MutableStateFlow(0L)
    val imageTransfers = transfers.asStateFlow()
    private val syncPumpScheduled = AtomicBoolean(false)
    @Volatile
    private var browserStore: MobileBrowser? = null
    private val blocklistRefreshRunning = AtomicBoolean(false)
    private val omniboxTracker = OmniboxTracker()
    private var attachment = 0L
    private var panelGeneration = 0L
    private var host: WebViewHost? = null
    val isAttached: Boolean get() = host != null
    private val downloads = Downloads(
        context = application,
        profile = webProfile,
        folder = storage.namespace,
        tracker = downloadTracker,
        onSaved = { page, file -> sendGlobal(BrowserInput.Saved(page, file)) },
        onNotice = { noticesChannel.trySend(it) },
    )
    private val browsingData = ClearBrowsingDataDispatcher(
        AndroidBrowsingDataStore(application, webProfile) { host?.clearCache() == true },
    )

    lateinit var shelf: PinShelf
        private set
    val pictures = MapPictures(storage.directory, scope)
    val passwords = PasswordsController(application, storage, scope, worker) { vault ->
        mailbox.send(Message.AttachVault(vault))
    }
    val map = currentMap.asStateFlow()
    val pane = currentPane.asStateFlow()
    val frame = currentFrame.asStateFlow()
    val panel = currentPanel.asStateFlow()
    val omnibox = omniboxTracker.state
    val error = currentError.asStateFlow()
    val engine = currentEngine.asStateFlow()
    val syncStatus = currentSyncStatus.asStateFlow()
    val activeDownloads = downloads.active
    val notices = noticesChannel.receiveAsFlow()
    val chrome = chromeEvents.receiveAsFlow().filter { it.attachment == attachment }.map { it.effect }

    suspend fun open() {
        val waker = object : SyncWaker {
            override fun wake() {
                scheduleSyncPump()
            }
        }
        shelf = withContext(worker) {
            val name = "canopy.pins.v1.${storage.namespace ?: DEFAULT_PROFILE_ID}"
            PinShelf(application.getSharedPreferences(name, android.content.Context.MODE_PRIVATE))
        }
        val store = withContext(worker) {
            MobileBrowser.openWithSync(
                dataDir = storage.directory.absolutePath,
                deviceName = resolveAndroidDeviceName(),
                installationId = resolveAndroidInstallationId(application),
                secrets = AndroidSecretStore(storage.directory, KeystoreVaultCipher(storage.syncKey)),
                waker = waker,
            )
        }
        browserStore = store
        currentSyncStatus.value = withContext(worker) { store.syncStatus() }
        downloads.attach()
        imageNetwork.start()
        scheduleSyncPump()
        messages = scope.launch {
            mailbox.receiveAll { message ->
                try {
                    when (message) {
                        is Message.AttachVault -> {
                            withContext(worker) { store.attachVault(message.vault) }
                            scheduleSyncPump()
                        }
                        is Message.Send -> {
                            val owner = message.attachment
                            val update = withContext(worker) {
                                val input = message.input
                                if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Input ${input.replayLine()}")
                                store.send(input).also {
                                    if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Update ${it.replayLine()}")
                                }
                            }
                            update.siteLink?.let(shelf::relink)
                            if (owner == attachment) publish(update)
                            if (message.input is BrowserInput.Resume ||
                                (message.input is BrowserInput.SetBlocking && message.input.on)
                            ) {
                                scheduleBlocklistRefresh()
                            }
                            message.reply?.complete(Result.success(Unit))
                        }
                        is Message.SaveNote -> {
                            val draft = message.draft
                            do {
                                val text = draft.text
                                val revisions = draft.revisions
                                val saved = withContext(worker) { store.saveNote(draft.page, revisions, text) }
                                draft.saved(saved.version)
                                if (host != null) publish(saved.update)
                            } while (draft.dirty && closing)
                            if (activeNote !== draft) leaveNote(draft)
                        }
                        is Message.SendGlobal -> {
                            val update = withContext(worker) {
                                val input = message.input
                                if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Input ${input.replayLine()}")
                                store.send(input).also {
                                    if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Update ${it.replayLine()}")
                                }
                            }
                            if (host != null) publish(update)
                        }
                        is Message.Sync -> {
                            withContext(worker) { store.syncRequest(message.request) }
                        }
                        Message.SyncPump -> {
                            syncPumpScheduled.set(false)
                            val pumped = withContext(worker) { store.syncPump() }
                            transfers.value++
                            if (host != null) publish(pumped.update)
                            pumped.status?.let { currentSyncStatus.value = it }
                            if (pumped.loginsChanged) {
                                passwords.onSyncedLoginsChanged()
                            }
                        }
                        is Message.ReadMap -> {
                            val owner = message.attachment
                            if (owner == attachment) {
                                val flow = withContext(worker) { store.flow() }
                                if (owner == attachment) currentMap.value = flow
                            }
                        }
                        is Message.ReadPane -> {
                            val owner = message.attachment
                            if (owner == attachment) {
                                val result = withContext(worker) {
                                    val all = store.pane("")
                                    val entries = if (message.query.isBlank()) all else store.pane(message.query)
                                    PaneList(message.query, entries, PaneContext(all))
                                }
                                if (owner == attachment) currentPane.value = result
                            }
                        }
                        is Message.ReadPanel -> {
                            val owner = message.attachment
                            if (owner == attachment && message.generation == panelGeneration) {
                                val data = when (val request = message.panel) {
                                    Panel.Downloads -> {
                                        val entries = withContext(worker) { store.downloads() }
                                        val resolved = withContext(Dispatchers.IO) {
                                            entries.map { entry ->
                                                entry.copy(fileExists = isDownloadAvailable(application, entry.path))
                                            }
                                        }
                                        PanelData.Downloads(resolved)
                                    }
                                    else -> withContext(worker) {
                                        when (request) {
                                            Panel.Start -> PanelData.Start(store.start())
                                            is Panel.Bookmarks -> PanelData.Bookmarks(store.bookmarks(request.query))
                                            is Panel.History -> {
                                                val limit = request.limit.toUInt()
                                                PanelData.History(
                                                    store.library(LibraryQuery(LibraryPlace.SHELF, request.query, limit)),
                                                    store.library(LibraryQuery(LibraryPlace.HISTORY, request.query, limit)),
                                                )
                                            }
                                            Panel.Queue -> PanelData.Queue(store.queue())
                                            is Panel.SavedText -> PanelData.SavedText(
                                                page = request.page,
                                                requested = request.capture,
                                                view = store.savedText(request.page, request.capture),
                                            )
                                            Panel.Downloads -> error("unreachable")
                                        }
                                    }
                                }
                                if (owner == attachment && message.generation == panelGeneration) {
                                    currentPanel.value = data
                                }
                            }
                        }
                        is Message.ReadOmnibox -> {
                            val owner = message.attachment
                            if (owner == attachment && omniboxTracker.isCurrent(message.generation)) {
                                val result = withContext(worker) { store.omnibox(message.query) }
                                if (owner == attachment) {
                                    omniboxTracker.publish(message.generation, message.query, result)
                                }
                            }
                        }
                        is Message.SubmitOmnibox -> {
                            val owner = message.attachment
                            if (owner == attachment) {
                                val update = withContext(worker) {
                                    val pick = store.omnibox(message.query).defaultPick
                                    val input = if (pick != null) BrowserInput.Pick(pick)
                                    else BrowserInput.Address(message.query.text, message.query.scope)
                                    if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Input ${input.replayLine()}")
                                    store.send(input).also {
                                        if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Update ${it.replayLine()}")
                                    }
                                }
                                if (owner == attachment) publish(update)
                            }
                        }
                    }
                } catch (error: BrowserException) {
                    if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Error ${error.message}")
                    if (message is Message.Send && message.reply != null) {
                        message.reply.complete(Result.failure(error))
                        return@receiveAll
                    }
                    if (message is Message.SaveNote) {
                        message.draft.failed(error.message ?: "Could not save your note.")
                    }
                    val shouldSurface = when (message) {
                        is Message.SaveNote -> message.draft !== activeNote
                        is Message.Send -> message.attachment == attachment
                        is Message.ReadMap -> message.attachment == attachment
                        is Message.ReadPane -> message.attachment == attachment
                        is Message.ReadPanel -> message.attachment == attachment && message.generation == panelGeneration
                        is Message.ReadOmnibox -> message.attachment == attachment && omniboxTracker.shouldSurfaceError(message.generation)
                        is Message.SubmitOmnibox -> message.attachment == attachment
                        is Message.AttachVault, is Message.SendGlobal, is Message.Sync, Message.SyncPump -> host != null
                    }
                    if (shouldSurface) {
                        currentError.value = error.message ?: "Canopy could not complete that action."
                    }
                }
            }
        }
    }

    suspend fun close() {
        if (closing) return
        closing = true
        imageNetwork.close()
        setForeground(attachment, false)
        detach(attachment)
        passwords.stop()
        downloads.close()
        mailbox.close()
        val cookies = webProfile.cookies
        withContext(Dispatchers.IO) {
            runCatching { cookies.flush() }.onFailure { Log.w(DRIVER_TAG, "Could not save profile cookies", it) }
        }
        messages?.join()
        lifetime.cancelAndJoin()
        chromeEvents.cancel()
        noticesChannel.cancel()
        try {
            withContext(worker) {
                val store = synchronized(this@BrowserController) {
                    browserStore.also { browserStore = null }
                }
                try {
                    store?.close()
                } finally {
                    passwords.closeVault()
                }
            }
        } finally {
            worker.close()
        }
    }

    fun attach(
        container: FrameLayout,
        popups: FrameLayout,
        fullscreen: FullscreenVideo,
        activityPort: ActivityPort,
    ): Long {
        check(!closing)
        detach(attachment)
        val owner = ++attachment
        currentEngine.value = EngineChrome()
        host = WebViewHost(
            container = container,
            popupsLayer = popups,
            pictures = pictures,
            profile = webProfile,
            fullscreen = fullscreen,
            port = activityPort,
            downloads = downloads,
            logins = passwords,
            blocksSubresource = ::blocksSubresource,
            onChrome = { chrome ->
                if (owner == attachment) currentEngine.value = chrome
            },
        ) { input ->
            if (owner == attachment) send(input)
        }
        send(BrowserInput.LocalZone(localZone()))
        send(BrowserInput.Resume)
        return owner
    }

    fun trimMemory() {
        send(BrowserInput.LiveLimit(1u))
        memoryRecovery?.cancel()
        memoryRecovery = scope.launch {
            val memory = ActivityManager.MemoryInfo()
            do {
                delay(30_000)
                application.getSystemService(ActivityManager::class.java).getMemoryInfo(memory)
            } while (memory.lowMemory)
            send(BrowserInput.LiveLimit(2u))
        }
    }

    fun saveScroll(owner: Long) {
        if (owner == attachment) host?.saveScroll()
    }

    fun setForeground(owner: Long, foreground: Boolean) {
        if (owner == attachment) {
            if (!foreground) saveActiveNote()
            host?.setForeground(foreground)
            passwords.setForeground(foreground)
            sync(SyncRequest.Foreground(foreground))
            if (!foreground) {
                sync(SyncRequest.Background)
            }
        }
    }

    fun setPageAppearance(owner: Long, dark: Boolean) {
        if (owner == attachment) host?.updateAppearance(dark)
    }

    fun detach(owner: Long) {
        if (owner != attachment) return
        val detached = host ?: return
        activeNote?.let(::leaveNote)
        detached.saveScroll()
        attachment++
        panelGeneration++
        omniboxTracker.clear()
        detached.close()
        host = null
        currentFrame.value = null
        currentPanel.value = null
        currentMap.value = null
        currentPane.value = null
        currentEngine.value = EngineChrome()
        send(BrowserInput.DetachHost)
    }

    fun workspace(action: WorkspaceAction) {
        send(BrowserInput.Workspace(action))
    }

    fun arrange(action: PaneAction) {
        send(BrowserInput.Pane(action))
    }

    suspend fun <T> readWorkspace(read: MobileBrowser.() -> T): Result<T> = withContext(worker) {
        try {
            val store = browserStore ?: throw BrowserException.Store("Profile closed.")
            Result.success(store.read())
        } catch (error: BrowserException) {
            Result.failure(error)
        }
    }

    fun noteDraft(page: PageId) = drafts[page] ?: NoteDraft(page)

    fun enterNote(draft: NoteDraft) {
        drafts[draft.page] = draft
        activeNote = draft
    }

    fun saveActiveNote() {
        activeNote?.let(::saveNote)
    }

    fun saveNote(draft: NoteDraft) {
        if (draft.dirty && !draft.pending) {
            draft.pending = mailbox.send(Message.SaveNote(draft))
        }
    }

    fun leaveNote(draft: NoteDraft) {
        if (activeNote === draft) activeNote = null
        if (draft.dirty) saveNote(draft)
        else if (!draft.pending) drafts.remove(draft.page, draft)
    }

    fun send(input: BrowserInput) {
        mailbox.send(Message.Send(attachment, input))
    }

    suspend fun sendResult(input: BrowserInput): Result<Unit> {
        val reply = CompletableDeferred<Result<Unit>>()
        if (!mailbox.send(Message.Send(attachment, input, reply))) {
            return Result.failure(IllegalStateException("Profile closed."))
        }
        return reply.await()
    }

    fun sendGlobal(input: BrowserInput) {
        mailbox.send(Message.SendGlobal(input))
    }

    suspend fun previewSyncCode(action: SyncCodeAction, input: String): SyncCodePreview =
        withContext(Dispatchers.IO) {
            browserStore?.previewSyncCode(action, input) ?: throw BrowserException.Store("Sync is unavailable.")
        }

    fun sync(request: SyncRequest) {
        mailbox.send(Message.Sync(request))
    }

    @Synchronized
    fun blocksSubresource(
        topUrl: String,
        url: String,
        method: String,
        secFetchDest: String?,
        accept: String?,
    ): Boolean = browserStore?.blocksSubresource(topUrl, url, method, secFetchDest, accept) == true

    private fun scheduleBlocklistRefresh() {
        if (closing) return
        val store = browserStore ?: return
        if (!blocklistRefreshRunning.compareAndSet(false, true)) return
        scope.launch(Dispatchers.IO) {
            try {
                val statusProbe = launch {
                    delay(50)
                    sendGlobal(BrowserInput.BlockingUpdated)
                }
                val outcome = store.refreshBlocklists()
                statusProbe.cancel()
                sendGlobal(BrowserInput.BlockingUpdated)
                if (outcome is BlocklistRefresh.Failed) {
                    noticesChannel.trySend(outcome.message)
                }
            } finally {
                blocklistRefreshRunning.set(false)
            }
        }
    }

    private fun scheduleSyncPump() {
        if (syncPumpScheduled.compareAndSet(false, true)) {
            mailbox.send(Message.SyncPump)
        }
    }

    fun answerPrompt(id: Long, allow: Boolean) {
        host?.answerPrompt(id, allow)
    }

    fun answerDialog(id: Long, answer: WebDialogAnswer) {
        host?.answerDialog(id, answer)
    }

    fun downloadImage(page: PageId, url: String) {
        downloads.start(
            DownloadOrder(
                page = page,
                url = url,
                userAgent = host?.activeUserAgent().orEmpty(),
                contentDisposition = null,
                mimeType = null,
                contentLength = -1L,
            ),
        )
    }

    fun cancelDownload(downloadId: Long) {
        downloads.cancel(downloadId)
    }

    fun removeDownload(id: Long) {
        send(BrowserInput.RemoveDownload(id))
    }

    fun back() {
        val showing = currentFrame.value?.showing
        if (showing != null && showing.page?.isNative == true) {
            send(BrowserInput.Back(showing.view, EngineHistory(emptyList(), -1)))
        } else host?.back()
    }

    fun popupBack(): Boolean = host?.popupBack() == true

    fun closePopup() {
        host?.closePopup()
    }

    fun retryPopup() {
        host?.retryPopup()
    }

    fun openFind() {
        host?.openFind()
    }

    fun find(query: String) {
        host?.find(query)
    }

    fun findNext(forward: Boolean) {
        host?.findNext(forward)
    }

    fun stopFind() {
        host?.stopFind()
    }

    fun capturePage(): Bitmap? = host?.capture()

    fun captureSelectionNow() {
        host?.captureSelectionNow()
    }

    fun whenPageDrawn(ready: () -> Unit) {
        if (currentFrame.value?.showing?.page?.isNative == true) ready() else host?.whenPageDrawn(ready)
    }

    fun pageAtMinimumScale(): Boolean = host?.pageAtMinimumScale() == true

    fun pageAtScrollTop(): Boolean = host?.pageAtScrollTop() == true

    fun readMap() {
        mailbox.send(Message.ReadMap(attachment))
    }

    fun readPane(query: String) {
        mailbox.send(Message.ReadPane(attachment, query))
    }

    fun readPanel(panel: Panel) {
        val generation = ++panelGeneration
        mailbox.send(Message.ReadPanel(attachment, generation, panel))
    }

    fun clearPanel() {
        panelGeneration++
        currentPanel.value = null
    }

    fun readOmnibox(query: OmniboxQuery) {
        val generation = omniboxTracker.nextGeneration()
        mailbox.send(Message.ReadOmnibox(attachment, generation, query))
    }

    fun clearOmnibox() {
        omniboxTracker.clear()
    }

    fun submitOmnibox(query: OmniboxQuery) {
        val pick = omniboxTracker.resolveSubmit(query)
        if (pick != null) {
            send(BrowserInput.Pick(pick))
        } else {
            mailbox.send(Message.SubmitOmnibox(attachment, query))
        }
    }

    fun clearBrowsingData(
        selection: ClearBrowsingDataSelection,
        onComplete: (String) -> Unit = { noticesChannel.trySend(it) },
    ): Boolean = browsingData.clear(selection) { outcome ->
        onComplete(clearedBrowsingDataNotice(outcome))
    }

    fun clearError() {
        currentError.value = null
    }

    private fun publish(update: Update) {
        if (closing) return
        update.engine.forEach { host?.run(it) }
        update.frame?.let {
            host?.present(it.showing)
            currentFrame.value = it
        }
        update.chrome.forEach { chromeEvents.trySend(ChromeMessage(attachment, it)) }
    }

    private companion object {
        const val DRIVER_TAG = "CanopyDriver"
    }
}

internal fun BrowserInput.replayLine(): String = when (this) {
    is BrowserInput.Workspace -> "Workspace(${action.javaClass.simpleName})"
    is BrowserInput.TreeAct -> if (act is TreeAct.Note) "TreeNote(tree=$tree)" else singleLine()
    is BrowserInput.Captured ->
        "Captured(document=${ticket.document}, serial=${ticket.serial}, bytes=${rawJson.length})"
    is BrowserInput.RememberSelection ->
        "RememberSelection(document=$document, bytes=${rawJson.length})"
    else -> singleLine()
}

// Tree action sheets carry the editable note. Keep the text out of the driver log.
private fun Update.replayLine(): String =
    when {
        chrome.any { it is ChromeEffect.Actions } -> "Actions"
        frame?.showing?.page?.isNative == true -> "Native tab"
        else -> singleLine()
    }

private fun Any.singleLine(): String = toString().replace("\r", "\\r").replace("\n", "\\n")
