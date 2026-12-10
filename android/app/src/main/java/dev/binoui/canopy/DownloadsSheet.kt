package dev.binoui.canopy

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.webkit.MimeTypeMap
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import java.io.File
import java.text.DateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.canopy_android.DownloadEntry

internal fun formatDownloadSize(bytes: ULong): String {
    if (bytes < 1024uL) return "$bytes B"
    val kib = bytes.toDouble() / 1024.0
    if (kib < 1024.0) return formatUnit(kib, "KB")
    val mib = kib / 1024.0
    if (mib < 1024.0) return formatUnit(mib, "MB")
    val gib = mib / 1024.0
    return formatUnit(gib, "GB")
}

private fun formatUnit(value: Double, unit: String): String =
    if (value >= 100.0) {
        String.format(Locale.US, "%.0f %s", value, unit)
    } else {
        String.format(Locale.US, "%.1f %s", value, unit)
    }

internal fun inferDownloadMimeType(
    fileName: String,
    systemLookup: (String) -> String? = { ext ->
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
    },
): String {
    val dot = fileName.lastIndexOf('.')
    if (dot < 0 || dot == fileName.lastIndex) return "*/*"
    val ext = fileName.substring(dot + 1).trim().lowercase(Locale.ROOT)
    if (ext.isEmpty()) return "*/*"
    KNOWN_MIME_TYPES[ext]?.let { return it }
    return systemLookup(ext)?.takeIf { it.isNotBlank() } ?: "*/*"
}

internal fun formatDownloadTimestamp(savedAtMs: Long): String {
    if (savedAtMs <= 0L) return ""
    return DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT)
        .format(Date(savedAtMs))
}

internal fun isDownloadPathAvailable(
    path: String,
    canReadContentUri: (String) -> Boolean,
    isRegularFile: (String) -> Boolean,
): Boolean {
    val trimmed = path.trim()
    if (trimmed.isEmpty()) return false
    if (trimmed.startsWith("content://", ignoreCase = true)) {
        return canReadContentUri(trimmed)
    }
    return isRegularFile(trimmed)
}

internal fun isDownloadAvailable(context: Context, path: String): Boolean =
    isDownloadPathAvailable(
        path = path,
        canReadContentUri = { uriString ->
            try {
                context.contentResolver.openAssetFileDescriptor(Uri.parse(uriString), "r")
                    ?.use { true }
                    ?: false
            } catch (_: Exception) {
                false
            }
        },
        isRegularFile = { filePath -> File(filePath).isFile },
    )

internal fun downloadFileUri(context: Context, path: String): Uri? {
    val trimmed = path.trim()
    if (trimmed.isEmpty()) return null
    if (trimmed.startsWith("content://", ignoreCase = true)) {
        return if (isDownloadAvailable(context, trimmed)) Uri.parse(trimmed) else null
    }
    val file = File(trimmed)
    if (!file.isFile) return null
    return try {
        FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
    } catch (_: IllegalArgumentException) {
        null
    }
}

internal suspend fun openDownloadFile(context: Context, entry: DownloadEntry): String? {
    if (!entry.fileExists) return "File is no longer on this device."
    val uri = withContext(Dispatchers.IO) { downloadFileUri(context, entry.path) }
        ?: return "Cannot access this file."
    val mimeType = inferDownloadMimeType(entry.filename)
    val intent = Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, mimeType)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    return try {
        context.startActivity(intent)
        null
    } catch (_: ActivityNotFoundException) {
        "No app found to open ${entry.filename}."
    } catch (_: SecurityException) {
        "Cannot open ${entry.filename}."
    }
}

internal suspend fun shareDownloadFile(context: Context, entry: DownloadEntry): String? {
    if (!entry.fileExists) return "File is no longer on this device."
    val uri = withContext(Dispatchers.IO) { downloadFileUri(context, entry.path) }
        ?: return "Cannot access this file."
    val mimeType = inferDownloadMimeType(entry.filename)
    val share = Intent(Intent.ACTION_SEND)
        .setType(mimeType)
        .putExtra(Intent.EXTRA_STREAM, uri)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    share.clipData = ClipData.newRawUri(null, uri)
    return try {
        context.startActivity(Intent.createChooser(share, entry.filename))
        null
    } catch (_: ActivityNotFoundException) {
        "No app found to share ${entry.filename}."
    } catch (_: SecurityException) {
        "Cannot share ${entry.filename}."
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun DownloadsSheet(
    activeDownloads: List<ActiveDownload>,
    downloads: List<DownloadEntry>?,
    dismiss: () -> Unit,
    onCancelActive: (Long) -> Unit,
    onOpen: (DownloadEntry) -> Unit,
    onShare: (DownloadEntry) -> Unit,
    onRemove: (Long) -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = dismiss, sheetState = sheetState) {
        Column(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                "Downloads",
                style = MaterialTheme.typography.titleLarge,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.padding(horizontal = 4.dp),
            )
            when {
                downloads == null && activeDownloads.isEmpty() -> {
                    Box(
                        Modifier.fillMaxWidth().heightIn(min = 140.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        CircularProgressIndicator()
                    }
                }
                downloads.orEmpty().isEmpty() && activeDownloads.isEmpty() -> {
                    Text(
                        "No downloads yet.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 4.dp, vertical = 16.dp),
                    )
                }
                else -> {
                    LazyColumn(
                        Modifier.fillMaxWidth().heightIn(max = 480.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        if (activeDownloads.isNotEmpty()) {
                            item(key = "active-header") {
                                Text(
                                    "In progress",
                                    style = MaterialTheme.typography.titleSmall,
                                    color = colors.onSurfaceVariant,
                                    modifier = Modifier.padding(horizontal = 4.dp),
                                )
                            }
                            items(activeDownloads, key = { "active-${it.downloadId}" }) { item ->
                                ActiveDownloadCard(
                                    item = item,
                                    onCancel = { onCancelActive(item.downloadId) },
                                )
                            }
                        }
                        val saved = downloads.orEmpty()
                        if (saved.isNotEmpty()) {
                            if (activeDownloads.isNotEmpty()) {
                                item(key = "saved-header") {
                                    Text(
                                        "Saved",
                                        style = MaterialTheme.typography.titleSmall,
                                        color = colors.onSurfaceVariant,
                                        modifier = Modifier.padding(top = 4.dp, start = 4.dp, end = 4.dp),
                                    )
                                }
                            }
                            items(saved, key = { "saved-${it.id}" }) { entry ->
                                SavedDownloadCard(
                                    entry = entry,
                                    onOpen = { onOpen(entry) },
                                    onShare = { onShare(entry) },
                                    onRemove = { onRemove(entry.id) },
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ActiveDownloadCard(
    item: ActiveDownload,
    onCancel: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        shape = RoundedCornerShape(14.dp),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                item.fileName,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Medium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                "Downloading…",
                style = MaterialTheme.typography.bodySmall,
                color = colors.primary,
            )
            Text(
                item.sourceUrl,
                style = MaterialTheme.typography.bodySmall,
                color = colors.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                TextButton(onClick = onCancel) {
                    Text("Cancel")
                }
            }
        }
    }
}

@Composable
private fun SavedDownloadCard(
    entry: DownloadEntry,
    onOpen: () -> Unit,
    onShare: () -> Unit,
    onRemove: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val timestamp = formatDownloadTimestamp(entry.savedAt)
    val meta = buildString {
        append(formatDownloadSize(entry.size))
        if (timestamp.isNotEmpty()) {
            append(" · ")
            append(timestamp)
        }
    }
    Surface(
        modifier = Modifier.fillMaxWidth(),
        color = colors.surfaceContainerLow,
        shape = RoundedCornerShape(14.dp),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                entry.filename.ifBlank { entry.path },
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Medium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                meta,
                style = MaterialTheme.typography.bodySmall,
                color = colors.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            entry.sourceUrl?.takeIf { it.isNotBlank() }?.let { url ->
                Text(
                    url,
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (!entry.fileExists) {
                Text(
                    "File missing",
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.error,
                )
            }
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                OutlinedButton(
                    onClick = onOpen,
                    enabled = entry.fileExists,
                ) {
                    Text("Open")
                }
                OutlinedButton(
                    onClick = onShare,
                    enabled = entry.fileExists,
                ) {
                    Text("Share")
                }
                TextButton(onClick = onRemove) {
                    Text("Remove")
                }
            }
        }
    }
}

private val KNOWN_MIME_TYPES = mapOf(
    "pdf" to "application/pdf",
    "txt" to "text/plain",
    "csv" to "text/csv",
    "json" to "application/json",
    "html" to "text/html",
    "htm" to "text/html",
    "png" to "image/png",
    "jpg" to "image/jpeg",
    "jpeg" to "image/jpeg",
    "webp" to "image/webp",
    "gif" to "image/gif",
    "svg" to "image/svg+xml",
    "mp3" to "audio/mpeg",
    "mp4" to "video/mp4",
    "zip" to "application/zip",
    "apk" to "application/vnd.android.package-archive",
)
