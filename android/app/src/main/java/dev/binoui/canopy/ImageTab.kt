package dev.binoui.canopy

import android.content.ContentResolver
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.canopy_android.AddressScope
import uniffi.canopy_android.ImageDownload
import uniffi.canopy_android.ImageSettings
import uniffi.canopy_android.ImageTab
import uniffi.canopy_android.PageBadge
import uniffi.canopy_android.WorkspaceAction

internal class ImageNetwork(context: Context, private val changed: (Boolean) -> Unit) :
    ConnectivityManager.NetworkCallback() {
    private val manager = context.getSystemService(ConnectivityManager::class.java)
    private var wifi = false
    private var registered = false

    fun start() {
        manager?.let {
            it.registerDefaultNetworkCallback(this)
            registered = true
        }
    }

    override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
        update(capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI))
    }

    override fun onLost(network: Network) = update(false)

    private fun update(value: Boolean) {
        if (value != wifi) {
            wifi = value
            changed(value)
        }
    }

    fun close() {
        if (registered) manager?.unregisterNetworkCallback(this)
    }
}

@Composable
internal fun rememberImagePicker(browser: BrowserController, error: (String) -> Unit): (AddressScope) -> Unit {
    val resolver = LocalContext.current.contentResolver
    val scope = rememberCoroutineScope()
    var target by remember(browser) { mutableStateOf<AddressScope?>(null) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        val destination = target
        target = null
        if (uri != null && destination != null) {
            scope.launch {
                try {
                    val action = withContext(Dispatchers.IO) { resolver.readImage(uri, destination) }
                    browser.workspace(action)
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: Exception) {
                    error(failure.message ?: "Could not read the selected image.")
                }
            }
        }
    }
    return { destination ->
        target = destination
        picker.launch("image/*")
    }
}

private fun ContentResolver.readImage(uri: Uri, destination: AddressScope): WorkspaceAction {
    require(uri.scheme == ContentResolver.SCHEME_CONTENT) { "Choose an image from a content provider." }
    val name = query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
        if (it.moveToFirst()) it.getString(0) else null
    }
    val bytes = openInputStream(uri)?.use { input ->
        val output = ByteArrayOutputStream()
        val buffer = ByteArray(64 * 1024)
        while (true) {
            val read = input.read(buffer)
            if (read < 0) break
            if (output.size() + read > 32 * 1024 * 1024) throw IOException("Choose an image of 32 MiB or less.")
            output.write(buffer, 0, read)
        }
        output.toByteArray()
    } ?: throw IOException("Could not read the selected image.")
    return WorkspaceAction.CreateImage(destination, name ?: "Image", bytes)
}

private fun decodeImage(path: String): Bitmap? {
    if (Build.VERSION.SDK_INT >= 28) {
        return try {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(File(path))) { decoder, info, _ ->
                val longest = maxOf(info.size.width, info.size.height)
                decoder.setTargetSampleSize((longest + 2559) / 2560)
            }
        } catch (_: IOException) {
            null
        }
    }
    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(path, options)
    options.inJustDecodeBounds = false
    options.inSampleSize = 1
    while (maxOf(options.outWidth, options.outHeight) / options.inSampleSize > 2560) options.inSampleSize *= 2
    return BitmapFactory.decodeFile(path, options)
}

@Composable
internal fun ImageViewer(browser: BrowserController, page: PageBadge, revision: ULong) {
    var image by remember { mutableStateOf<ImageTab?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val transfers by browser.imageTransfers.collectAsState()
    LaunchedEffect(revision, transfers) {
        browser.readWorkspace { imageTab(page.id) }
            .onSuccess { latest ->
                if (image == null && latest.original == null) {
                    browser.workspace(WorkspaceAction.RequestImage(page.id))
                }
                image = latest
                error = null
            }
            .onFailure { error = it.message ?: "Image unavailable" }
    }
    val tab = image
    val path = tab?.original ?: tab?.preview
    val decoded by produceState<Result<Bitmap?>?>(null, path) {
        value = if (path == null) null else withContext(Dispatchers.IO) { runCatching { decodeImage(path) } }
    }
    Column(Modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.fillMaxWidth().weight(1f).clipToBounds(), contentAlignment = Alignment.Center) {
            val bitmap = decoded?.getOrNull()
            when {
                bitmap != null -> {
                    var zoom by remember { mutableFloatStateOf(1f) }
                    var offset by remember { mutableStateOf(Offset.Zero) }
                    val transform = rememberTransformableState { _, scale, pan, _ ->
                        zoom = (zoom * scale).coerceIn(1f, 6f)
                        offset = if (zoom == 1f) Offset.Zero else offset + pan
                    }
                    Image(
                        bitmap.asImageBitmap(), page.displayName,
                        Modifier.fillMaxSize().transformable(transform).graphicsLayer {
                            scaleX = zoom
                            scaleY = zoom
                            translationX = offset.x.coerceIn(-size.width * (zoom - 1) / 2, size.width * (zoom - 1) / 2)
                            translationY = offset.y.coerceIn(-size.height * (zoom - 1) / 2, size.height * (zoom - 1) / 2)
                        },
                    )
                }
                decoded != null -> Text("Could not display the image.")
                (tab == null && error == null) || path != null -> CircularProgressIndicator()
                else -> Text("No preview available")
            }
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(error ?: tab?.status.orEmpty(), Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
            if (tab != null && tab.original == null) {
                TextButton(onClick = { browser.workspace(WorkspaceAction.RequestImage(page.id)) }) {
                    Text("Download original")
                }
            }
        }
        if (tab != null) PageMenuToggleRow("Keep offline", tab.keep) {
            browser.workspace(WorkspaceAction.KeepImage(page.id, !tab.keep))
        }
    }
}

@Composable
internal fun ImagePreferences(browser: BrowserController, revision: ULong) {
    var settings by remember { mutableStateOf<ImageSettings?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(revision) {
        browser.readWorkspace { imageSettings() }.onSuccess { settings = it; error = null }
            .onFailure { error = it.message ?: "Could not load image settings." }
    }
    Text("Images", style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
    val current = settings ?: return
    PageMenuToggleRow(
        "Upload original images", current.uploadOriginals, "When off, only previews upload with your trees.",
    ) { browser.workspace(WorkspaceAction.SetImageSettings(current.copy(uploadOriginals = !current.uploadOriginals))) }
    Text("Download originals", style = MaterialTheme.typography.bodyMedium)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
        for ((value, label) in listOf(
            ImageDownload.ON_DEMAND to "On demand",
            ImageDownload.WIFI to "Wi-Fi",
            ImageDownload.ALWAYS to "Always",
        )) {
            TextButton(
                onClick = { browser.workspace(WorkspaceAction.SetImageSettings(current.copy(download = value))) },
                enabled = value != current.download,
            ) {
                if (value == current.download) Mark(Glyph.Check, 16.dp, MaterialTheme.colorScheme.primary)
                Text(label)
            }
        }
    }
    TextButton(onClick = { browser.workspace(WorkspaceAction.ClearImageCache) }) { Text("Clear image cache") }
}
