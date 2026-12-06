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
import uniffi.canopy_android.MapRoom
import uniffi.canopy_android.MobileBrowser
import uniffi.canopy_android.TreeId
import uniffi.canopy_android.TreeCard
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

@MainThread
internal class BrowserController(application: Application) {
    private sealed interface Message {
        val attachment: Long

        data class Send(override val attachment: Long, val input: BrowserInput) : Message
        data class ReadTrees(override val attachment: Long) : Message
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
    private val currentTrees = MutableStateFlow<List<TreeCard>?>(null)
    private val currentMaps = MutableStateFlow<BrowserMaps?>(null)
    private val currentError = MutableStateFlow<String?>(null)
    private var attachment = 0L
    private var host: WebViewHost? = null

    val pictures = MapPictures(application.filesDir, scope)
    val maps = currentMaps.asStateFlow()
    val frame = currentFrame.asStateFlow()
    val trees = currentTrees.asStateFlow()
    val error = currentError.asStateFlow()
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
                        is Message.ReadTrees -> {
                            if (owner == attachment) {
                                val trees = withContext(worker) { store.trees() }
                                if (owner == attachment) currentTrees.value = trees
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

    fun attach(container: FrameLayout, fullscreen: FullscreenVideo): Long {
        detach(attachment)
        val owner = ++attachment
        host = WebViewHost(container, pictures, fullscreen) { input ->
            if (owner == attachment) send(input)
        }
        send(BrowserInput.Resume)
        return owner
    }

    fun saveScroll(owner: Long) {
        if (owner == attachment) host?.saveScroll()
    }

    fun setForeground(owner: Long, foreground: Boolean) {
        if (owner == attachment) host?.setForeground(foreground)
    }

    fun updatePageAppearance(owner: Long) {
        if (owner == attachment) host?.updateAppearance()
    }

    fun detach(owner: Long) {
        if (owner != attachment) return
        val detached = host ?: return
        detached.saveScroll()
        attachment++
        detached.close()
        host = null
        currentFrame.value = null
        currentTrees.value = null
        currentMaps.value = null
        send(BrowserInput.DetachHost)
    }

    fun send(input: BrowserInput) {
        mailbox.send(Message.Send(attachment, input))
    }

    fun back() {
        host?.back()
    }

    fun capturePage(): Bitmap? = host?.capture()

    fun whenPageDrawn(ready: () -> Unit) {
        host?.whenPageDrawn(ready)
    }

    fun pageAtMinimumScale(): Boolean = host?.pageAtMinimumScale() == true

    fun readMaps(room: MapRoom, tree: TreeId?) {
        mailbox.send(Message.ReadMaps(attachment, room, tree))
    }

    fun readTrees() {
        mailbox.send(Message.ReadTrees(attachment))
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
