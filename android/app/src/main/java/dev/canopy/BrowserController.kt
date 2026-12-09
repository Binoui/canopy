package dev.canopy

import android.app.Application
import android.graphics.Bitmap
import android.util.Log
import android.widget.FrameLayout
import androidx.annotation.MainThread
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.canopy_android.BrowserException
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.ChromeEffect
import uniffi.canopy_android.FlowMap
import uniffi.canopy_android.Frame
import uniffi.canopy_android.Islands
import uniffi.canopy_android.LibraryQuery
import uniffi.canopy_android.MapRoom
import uniffi.canopy_android.MobileBrowser
import uniffi.canopy_android.TreeCard
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.Update

internal class OrderedMailbox<T> {
    private val pending = Channel<T>(Channel.UNLIMITED)

    fun send(message: T) {
        pending.trySend(message).getOrThrow()
    }

    suspend fun receiveAll(handle: suspend (T) -> Unit) {
        for (message in pending) handle(message)
    }
}

internal data class BrowserMaps(val room: MapRoom, val flow: FlowMap?, val islands: Islands)

internal sealed interface Panel {
    data object Trees : Panel
    data class Library(val query: LibraryQuery) : Panel
    data object Queue : Panel
}

internal sealed interface PanelData {
    data class Trees(val trees: List<TreeCard>) : PanelData
    data class Library(val library: uniffi.canopy_android.LibraryList) : PanelData
    data class Queue(val queue: uniffi.canopy_android.Queue?) : PanelData
}

@MainThread
internal class BrowserController(application: Application) {
    private sealed interface Message {
        val attachment: Long

        data class Send(override val attachment: Long, val input: BrowserInput) : Message
        data class ReadPanel(override val attachment: Long, val generation: Long, val panel: Panel) : Message
        data class ReadMaps(override val attachment: Long, val room: MapRoom, val tree: TreeId?) : Message
    }

    private data class ChromeMessage(val attachment: Long, val effect: ChromeEffect)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val worker = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "Canopy store")
    }.asCoroutineDispatcher()
    private val mailbox = OrderedMailbox<Message>()
    private val chromeEvents = Channel<ChromeMessage>(Channel.UNLIMITED)
    private val currentFrame = MutableStateFlow<Frame?>(null)
    private val currentPanel = MutableStateFlow<PanelData?>(null)
    private val currentMaps = MutableStateFlow<BrowserMaps?>(null)
    private val currentError = MutableStateFlow<String?>(null)
    private val currentEngine = MutableStateFlow(EngineChrome())
    private var attachment = 0L
    private var panelGeneration = 0L
    private var host: WebViewHost? = null

    val pictures = MapPictures(application, scope)
    val maps = currentMaps.asStateFlow()
    val frame = currentFrame.asStateFlow()
    val panel = currentPanel.asStateFlow()
    val error = currentError.asStateFlow()
    val engine = currentEngine.asStateFlow()
    val chrome = chromeEvents.receiveAsFlow().filter { it.attachment == attachment }.map { it.effect }

    init {
        scope.launch {
            val store = try {
                withContext(worker) { MobileBrowser.open(application.filesDir.absolutePath) }
            } catch (error: BrowserException) {
                currentError.value = error.message ?: "Could not open Canopy."
                return@launch
            }
            mailbox.receiveAll { message ->
                val owner = message.attachment
                try {
                    when (message) {
                        is Message.Send -> {
                            val update = withContext(worker) {
                                val input = message.input
                                if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Input ${input.replayLine()}")
                                store.send(input).also {
                                    if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Update ${it.replayLine()}")
                                }
                            }
                            if (owner == attachment) publish(update)
                        }
                        is Message.ReadMaps -> {
                            if (owner == attachment) {
                                val room = message.room
                                val maps = withContext(worker) {
                                    BrowserMaps(room, store.flow(room, message.tree), store.islands(room))
                                }
                                if (owner == attachment) currentMaps.value = maps
                            }
                        }
                        is Message.ReadPanel -> {
                            if (owner == attachment && message.generation == panelGeneration) {
                                val data = withContext(worker) {
                                    when (val request = message.panel) {
                                        Panel.Trees -> PanelData.Trees(store.trees())
                                        is Panel.Library -> PanelData.Library(store.library(request.query))
                                        Panel.Queue -> PanelData.Queue(store.queue())
                                    }
                                }
                                if (owner == attachment && message.generation == panelGeneration) {
                                    currentPanel.value = data
                                }
                            }
                        }
                    }
                } catch (error: BrowserException) {
                    if (BuildConfig.DEBUG) Log.d(DRIVER_TAG, "Error ${error.message}")
                    if (owner == attachment) {
                        currentError.value = error.message ?: "Canopy could not complete that action."
                    }
                }
            }
        }
    }

    fun attach(container: FrameLayout, popups: FrameLayout, fullscreen: FullscreenVideo): Long {
        detach(attachment)
        val owner = ++attachment
        currentEngine.value = EngineChrome()
        host = WebViewHost(
            container = container,
            popupsLayer = popups,
            pictures = pictures,
            fullscreen = fullscreen,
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

    fun saveScroll(owner: Long) {
        if (owner == attachment) host?.saveScroll()
    }

    fun setForeground(owner: Long, foreground: Boolean) {
        if (owner == attachment) host?.setForeground(foreground)
    }

    fun setPageAppearance(owner: Long, dark: Boolean) {
        if (owner == attachment) host?.updateAppearance(dark)
    }

    fun detach(owner: Long) {
        if (owner != attachment) return
        val detached = host ?: return
        detached.saveScroll()
        attachment++
        panelGeneration++
        detached.close()
        host = null
        currentFrame.value = null
        currentPanel.value = null
        currentMaps.value = null
        currentEngine.value = EngineChrome()
        send(BrowserInput.DetachHost)
    }

    fun send(input: BrowserInput) {
        mailbox.send(Message.Send(attachment, input))
    }

    fun back() {
        host?.back()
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

    fun whenPageDrawn(ready: () -> Unit) {
        host?.whenPageDrawn(ready)
    }

    fun pageAtMinimumScale(): Boolean = host?.pageAtMinimumScale() == true

    fun readMaps(room: MapRoom, tree: TreeId?) {
        mailbox.send(Message.ReadMaps(attachment, room, tree))
    }

    fun readPanel(panel: Panel) {
        val generation = ++panelGeneration
        mailbox.send(Message.ReadPanel(attachment, generation, panel))
    }

    fun clearPanel() {
        panelGeneration++
        currentPanel.value = null
    }

    fun clearError() {
        currentError.value = null
    }

    private fun publish(update: Update) {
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

private fun Any.replayLine(): String = toString().replace("\r", "\\r").replace("\n", "\\n")
