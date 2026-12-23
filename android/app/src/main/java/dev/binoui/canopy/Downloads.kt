package dev.binoui.canopy

import android.app.DownloadManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.webkit.URLUtil
import androidx.annotation.MainThread
import androidx.core.content.ContextCompat
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.canopy_android.Decision
import uniffi.canopy_android.PageId
import uniffi.canopy_android.SavedFile
import uniffi.canopy_android.decide

internal data class ActiveDownload(
    val downloadId: Long,
    val page: PageId,
    val fileName: String,
    val sourceUrl: String,
    val startedAtMs: Long,
)

internal enum class CancelResult {
    CANCELLED,
    ALREADY_FINISHED,
    FAILED,
}

internal class ActiveDownloadTracker {
    private enum class EntryState {
        ACTIVE,
        CANCELLING,
        CANCELLING_COMPLETED,
    }

    private data class TrackedEntry(
        val download: ActiveDownload,
        val state: EntryState,
    )

    private val lock = Any()
    private val entries = LinkedHashMap<Long, TrackedEntry>()
    private val current = MutableStateFlow<List<ActiveDownload>>(emptyList())

    val active: StateFlow<List<ActiveDownload>> = current.asStateFlow()

    fun find(downloadId: Long): ActiveDownload? =
        synchronized(lock) { entries[downloadId]?.download }

    fun track(download: ActiveDownload) {
        synchronized(lock) {
            entries[download.downloadId] = TrackedEntry(download, EntryState.ACTIVE)
            publishLocked()
        }
    }

    fun claimForCancel(downloadId: Long): ActiveDownload? =
        synchronized(lock) {
            val entry = entries[downloadId] ?: return null
            if (entry.state != EntryState.ACTIVE) return null
            entries[downloadId] = entry.copy(state = EntryState.CANCELLING)
            entry.download
        }

    fun finishCancel(downloadId: Long) {
        synchronized(lock) {
            val entry = entries[downloadId] ?: return
            if (entry.state != EntryState.CANCELLING && entry.state != EntryState.CANCELLING_COMPLETED) return
            entries.remove(downloadId)
            publishLocked()
        }
    }

    fun abortCancel(downloadId: Long): ActiveDownload? =
        synchronized(lock) {
            val entry = entries[downloadId] ?: return null
            when (entry.state) {
                EntryState.ACTIVE -> null
                EntryState.CANCELLING -> {
                    entries[downloadId] = entry.copy(state = EntryState.ACTIVE)
                    null
                }
                EntryState.CANCELLING_COMPLETED -> {
                    entries.remove(downloadId)
                    publishLocked()
                    entry.download
                }
            }
        }

    fun take(downloadId: Long): ActiveDownload? =
        synchronized(lock) {
            val entry = entries[downloadId] ?: return null
            when (entry.state) {
                EntryState.ACTIVE -> {
                    entries.remove(downloadId)
                    publishLocked()
                    entry.download
                }
                EntryState.CANCELLING -> {
                    entries[downloadId] = entry.copy(state = EntryState.CANCELLING_COMPLETED)
                    null
                }
                EntryState.CANCELLING_COMPLETED -> null
            }
        }

    fun cancel(
        downloadId: Long,
        onCompleted: (Long, ActiveDownload) -> Unit = { _, _ -> },
        removeFromSystem: (Long) -> Int,
    ): CancelResult {
        if (claimForCancel(downloadId) == null) return CancelResult.ALREADY_FINISHED
        val removedCount = try {
            removeFromSystem(downloadId)
        } catch (e: CancellationException) {
            abortCancel(downloadId)?.let { deferred -> onCompleted(downloadId, deferred) }
            throw e
        } catch (_: Exception) {
            val deferred = abortCancel(downloadId)
            if (deferred != null) {
                onCompleted(downloadId, deferred)
                return CancelResult.ALREADY_FINISHED
            }
            return CancelResult.FAILED
        }
        return if (removedCount > 0) {
            finishCancel(downloadId)
            CancelResult.CANCELLED
        } else {
            val deferred = abortCancel(downloadId)
            if (deferred != null) {
                onCompleted(downloadId, deferred)
                CancelResult.ALREADY_FINISHED
            } else {
                CancelResult.FAILED
            }
        }
    }

    private fun publishLocked() {
        current.value = entries.values
            .map { it.download }
            .sortedWith(ACTIVE_ORDER)
    }

    private companion object {
        val ACTIVE_ORDER: Comparator<ActiveDownload> =
            compareByDescending<ActiveDownload> { it.startedAtMs }
                .thenByDescending { it.downloadId }
    }
}

internal data class DownloadOrder(
    val page: PageId,
    val url: String,
    val userAgent: String,
    val contentDisposition: String?,
    val mimeType: String?,
    val contentLength: Long,
)

internal sealed interface DownloadPlan {
    data class Enqueue(
        val url: String,
        val fileName: String,
        val mimeType: String?,
        val publicDownloads: Boolean,
    ) : DownloadPlan

    data class Refuse(val message: String) : DownloadPlan
}

internal fun sanitizeDownloadName(guessedName: String): String {
    val cleaned = buildString(guessedName.length) {
        for (ch in guessedName) {
            if (ch.code >= 0x20 && ch.code != 0x7F) {
                append(ch)
            }
        }
    }
    val segment = cleaned.replace('\\', '/').substringAfterLast('/')
    val stripped = segment.trim().trimStart('.').replace("/", "").replace("\\", "").trim()
    if (stripped.isEmpty()) return DEFAULT_DOWNLOAD_NAME
    if (stripped.length <= MAX_DOWNLOAD_NAME_LENGTH) return stripped
    val dot = stripped.lastIndexOf('.')
    if (dot > 0) {
        val ext = stripped.substring(dot)
        if (ext.length in 2..MAX_EXTENSION_LENGTH) {
            val stemLen = (MAX_DOWNLOAD_NAME_LENGTH - ext.length).coerceAtLeast(1)
            return stripped.substring(0, stemLen) + ext
        }
    }
    return stripped.substring(0, MAX_DOWNLOAD_NAME_LENGTH)
}

internal fun planDownload(
    order: DownloadOrder,
    sdkInt: Int,
    decide: (String, Boolean) -> Decision = ::decide,
    guessFileName: (String, String?, String?) -> String = URLUtil::guessFileName,
): DownloadPlan {
    val url = order.url.trim()
    if (url.isEmpty() || containsHeaderBreak(url) || containsHeaderBreak(order.userAgent)) {
        return DownloadPlan.Refuse(REFUSE_MESSAGE)
    }
    if (decide(url, true) != Decision.PROCEED) {
        return DownloadPlan.Refuse(REFUSE_MESSAGE)
    }
    val guessed = guessFileName(url, order.contentDisposition, order.mimeType)
    val fileName = sanitizeDownloadName(guessed)
    val mimeType = order.mimeType?.trim()?.takeIf { it.isNotEmpty() && !containsHeaderBreak(it) }
    return DownloadPlan.Enqueue(
        url = url,
        fileName = fileName,
        mimeType = mimeType,
        publicDownloads = sdkInt >= Build.VERSION_CODES.R,
    )
}

internal class Downloads(
    private val context: Context,
    private val profile: WebViewProfile,
    private val folder: String?,
    private val tracker: ActiveDownloadTracker,
    private val onSaved: (PageId, SavedFile) -> Unit,
    private val onNotice: (String) -> Unit,
) {
    private val jobs = SupervisorJob()
    private val scope = CoroutineScope(jobs + Dispatchers.IO)
    private var registered = false
    val active: StateFlow<List<ActiveDownload>> = tracker.active

    private val completionReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action != DownloadManager.ACTION_DOWNLOAD_COMPLETE) return
            val downloadId = intent.getLongExtra(DownloadManager.EXTRA_DOWNLOAD_ID, -1L)
            if (downloadId < 0L) return
            checkCompletion(downloadId)
        }
    }

    fun attach() {
        ContextCompat.registerReceiver(
            context,
            completionReceiver,
            IntentFilter(DownloadManager.ACTION_DOWNLOAD_COMPLETE),
            ContextCompat.RECEIVER_EXPORTED,
        )
        registered = true
        // Android may have finished these while a different profile owned the receiver.
        tracker.active.value.forEach { checkCompletion(it.downloadId) }
    }

    suspend fun close() {
        if (registered) context.unregisterReceiver(completionReceiver)
        registered = false
        jobs.complete()
        jobs.join()
    }

    @MainThread
    fun start(order: DownloadOrder) {
        if (!registered) return
        val plan = planDownload(order, Build.VERSION.SDK_INT)
        if (plan is DownloadPlan.Refuse) {
            onNotice(plan.message)
            return
        }
        plan as DownloadPlan.Enqueue
        val cookie = try {
            profile.cookies.getCookie(plan.url)
                ?.takeIf { it.isNotBlank() && !containsHeaderBreak(it) }
        } catch (_: Throwable) {
            null
        }
        val userAgent = order.userAgent.takeIf { it.isNotBlank() && !containsHeaderBreak(it) }
        scope.launch {
            val manager = context.getSystemService(DownloadManager::class.java)
            if (manager == null) {
                withContext(Dispatchers.Main) { onNotice(FAILED_START_MESSAGE) }
                return@launch
            }
            try {
                val request = DownloadManager.Request(Uri.parse(plan.url)).apply {
                    setTitle(plan.fileName)
                    setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                    if (userAgent != null) addRequestHeader("User-Agent", userAgent)
                    if (cookie != null) addRequestHeader("Cookie", cookie)
                    if (plan.mimeType != null) setMimeType(plan.mimeType)
                    if (folder != null) {
                        val root = checkNotNull(context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS))
                        val directory = File(root, folder)
                        check(directory.isDirectory || directory.mkdirs())
                        setDestinationUri(Uri.fromFile(File(directory, plan.fileName)))
                    } else if (plan.publicDownloads) {
                        setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, plan.fileName)
                    } else {
                        setDestinationInExternalFilesDir(context, Environment.DIRECTORY_DOWNLOADS, plan.fileName)
                    }
                }
                val id = manager.enqueue(request)
                tracker.track(
                    ActiveDownload(
                        downloadId = id,
                        page = order.page,
                        fileName = plan.fileName,
                        sourceUrl = plan.url,
                        startedAtMs = System.currentTimeMillis(),
                    ),
                )
                withContext(Dispatchers.Main) { onNotice("Downloading ${plan.fileName}") }
                checkCompletion(id)
            } catch (_: IllegalArgumentException) {
                withContext(Dispatchers.Main) { onNotice(FAILED_START_MESSAGE) }
            } catch (_: SecurityException) {
                withContext(Dispatchers.Main) { onNotice(FAILED_START_MESSAGE) }
            } catch (_: IllegalStateException) {
                withContext(Dispatchers.Main) { onNotice(FAILED_START_MESSAGE) }
            }
        }
    }

    @MainThread
    fun cancel(downloadId: Long) {
        val pending = tracker.find(downloadId) ?: return
        scope.launch {
            val manager = context.getSystemService(DownloadManager::class.java)
            val result = tracker.cancel(
                downloadId = downloadId,
                onCompleted = { id, pending -> checkCompletion(id, pending) },
            ) { id ->
                try {
                    manager?.remove(id) ?: 0
                } catch (_: SecurityException) {
                    0
                } catch (_: IllegalArgumentException) {
                    0
                }
            }
            val notice = when (result) {
                CancelResult.CANCELLED -> "Cancelled ${pending.fileName}"
                CancelResult.FAILED -> "Could not cancel ${pending.fileName}."
                CancelResult.ALREADY_FINISHED -> null
            }
            if (notice != null) {
                withContext(Dispatchers.Main) {
                    onNotice(notice)
                }
            }
        }
    }

    private fun checkCompletion(downloadId: Long, claimed: ActiveDownload? = null) {
        val pending = claimed ?: tracker.find(downloadId) ?: return
        scope.launch {
            val manager = context.getSystemService(DownloadManager::class.java) ?: return@launch
            val query = DownloadManager.Query().setFilterById(downloadId)
            var succeeded = false
            var savedPath = pending.fileName
            var savedBytes = 0L
            try {
                manager.query(query)?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        val statusIdx = cursor.getColumnIndex(DownloadManager.COLUMN_STATUS)
                        val status = if (statusIdx >= 0) cursor.getInt(statusIdx) else -1
                        if (status == DownloadManager.STATUS_RUNNING || status == DownloadManager.STATUS_PENDING ||
                            status == DownloadManager.STATUS_PAUSED
                        ) return@launch
                        if (status == DownloadManager.STATUS_SUCCESSFUL) {
                            succeeded = true
                            val uriIdx = cursor.getColumnIndex(DownloadManager.COLUMN_LOCAL_URI)
                            val localUri = if (uriIdx >= 0) cursor.getString(uriIdx) else null
                            val contentUri = try {
                                manager.getUriForDownloadedFile(downloadId)?.toString()
                            } catch (_: SecurityException) {
                                null
                            }
                            savedPath = resolveSavedPath(localUri, contentUri, pending.fileName)
                            val totalIdx = cursor.getColumnIndex(DownloadManager.COLUMN_TOTAL_SIZE_BYTES)
                            val soFarIdx = cursor.getColumnIndex(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR)
                            val total = if (totalIdx >= 0) cursor.getLong(totalIdx) else -1L
                            val soFar = if (soFarIdx >= 0) cursor.getLong(soFarIdx) else 0L
                            savedBytes = (if (total >= 0L) total else soFar).coerceAtLeast(0L)
                        }
                    }
                }
            } catch (_: SecurityException) {
                succeeded = false
            }
            withContext(Dispatchers.Main) {
                if (claimed == null && tracker.take(downloadId) == null) return@withContext
                if (succeeded) {
                    onSaved(
                        pending.page,
                        SavedFile(
                            path = savedPath,
                            size = savedBytes.toULong(),
                            source = pending.sourceUrl,
                        ),
                    )
                    onNotice("Saved ${pending.fileName}")
                } else {
                    onNotice("Download failed: ${pending.fileName}")
                }
            }
        }
    }
}

internal fun resolveSavedPath(
    localUri: String?,
    contentUri: String?,
    fallbackName: String,
): String {
    val raw = localUri?.trim().orEmpty()
    if (raw.isNotEmpty()) {
        if (raw.startsWith("file://", ignoreCase = true)) {
            val parsed = Uri.parse(raw).path?.trim()
            if (!parsed.isNullOrEmpty()) return parsed
        }
        return raw
    }
    val content = contentUri?.trim().orEmpty()
    if (content.isNotEmpty()) return content
    return fallbackName
}

private fun containsHeaderBreak(value: String): Boolean =
    value.indexOf('\r') >= 0 || value.indexOf('\n') >= 0

private const val DEFAULT_DOWNLOAD_NAME = "download"
private const val MAX_DOWNLOAD_NAME_LENGTH = 120
private const val MAX_EXTENSION_LENGTH = 16
private const val REFUSE_MESSAGE = "Cannot download this link."
private const val FAILED_START_MESSAGE = "Could not start download."
