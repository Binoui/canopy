package dev.binoui.canopy

import android.content.ClipboardManager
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
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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

/** What to call the tab of a picked file. The system's photo picker gives a number in place of the real name. */
internal fun imageName(file: String?): String =
    file?.takeUnless { it.substringBeforeLast('.').all(Char::isDigit) } ?: "Image"

private fun ContentResolver.readImage(uri: Uri, destination: AddressScope, title: String? = null): WorkspaceAction.CreateImage {
    require(uri.scheme == ContentResolver.SCHEME_CONTENT) { "Choose an image from a content provider." }
    val name = title ?: imageName(
        query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        },
    )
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
    return WorkspaceAction.CreateImage(destination, name, bytes)
}

/** The image on the clipboard as a tab to make in [destination], or null when there is none. */
internal suspend fun copiedImage(context: Context, destination: AddressScope): Result<WorkspaceAction.CreateImage?> {
    val clip = context.getSystemService(ClipboardManager::class.java)?.primaryClip ?: return Result.success(null)
    val resolver = context.contentResolver
    return withContext(Dispatchers.IO) {
        runCatching {
            (0 until clip.itemCount).firstNotNullOfOrNull { index ->
                clip.getItemAt(index).uri?.takeIf {
                    it.scheme == ContentResolver.SCHEME_CONTENT && resolver.getType(it)?.startsWith("image/") == true
                }
            }?.let { resolver.readImage(it, destination, "Pasted image") }
        }
    }
}

/** The text on the clipboard, on one line. */
internal fun copiedText(context: Context): String {
    val clip = context.getSystemService(ClipboardManager::class.java)?.primaryClip ?: return ""
    return clip.getItemAt(0).text?.lines().orEmpty().joinToString(" ", transform = String::trim).trim()
}

/** The image file at [path], drawn no larger than [longest] pixels. */
internal fun decodeImage(path: String, longest: Int): Bitmap? {
    if (Build.VERSION.SDK_INT >= 28) {
        return try {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(File(path))) { decoder, info, _ ->
                decoder.setTargetSampleSize((maxOf(info.size.width, info.size.height) + longest - 1) / longest)
            }
        } catch (_: IOException) {
            null
        }
    }
    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(path, options)
    options.inJustDecodeBounds = false
    options.inSampleSize = 1
    while (maxOf(options.outWidth, options.outHeight) / options.inSampleSize > longest) options.inSampleSize *= 2
    return BitmapFactory.decodeFile(path, options)
}

/** An image tab. */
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
        // The preview stays until the original is ready to take its place.
        if (path != null) value = withContext(Dispatchers.IO) { runCatching { decodeImage(path, 2560) } }
    }
    val colors = palette
    Column(Modifier.fillMaxSize().background(colors.bg)) {
        Box(Modifier.fillMaxWidth().weight(1f).clipToBounds(), contentAlignment = Alignment.Center) {
            val bitmap = decoded?.getOrNull()
            when {
                bitmap != null -> Zoomable(bitmap, page.displayName)
                decoded != null -> Text("Could not display the image.", color = colors.muted)
                (tab == null && error == null) || path != null -> CircularProgressIndicator()
                else -> Text("No preview available", color = colors.muted)
            }
        }
        Kit {
            if (tab != null) Row(
                Modifier.height(48.dp).clip(RoundedCornerShape(14.dp)).toggleable(tab.keep, role = Role.Checkbox) {
                    browser.workspace(WorkspaceAction.KeepImage(page.id, it))
                }.padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Mark(if (tab.keep) Glyph.Check else Glyph.Download, 20.dp, colors.ink)
                Text(if (tab.keep) "Kept offline" else "Keep offline", color = colors.ink, fontSize = 14.5.sp, maxLines = 1)
            }
            KitStatus(error ?: tab?.status.orEmpty(), Modifier.weight(1f), danger = error != null)
            if (tab != null && tab.original == null) {
                TextButton(onClick = { browser.workspace(WorkspaceAction.RequestImage(page.id)) }) { Text("Download original") }
            }
        }
    }
}

/** A picture that two fingers or a double tap bring closer. */
@Composable
private fun Zoomable(bitmap: Bitmap, label: String) {
    var zoom by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    var room by remember { mutableStateOf(IntSize.Zero) }
    val scope = rememberCoroutineScope()

    fun place(nextZoom: Float, next: Offset) {
        val fit = minOf(room.width / bitmap.width.toFloat(), room.height / bitmap.height.toFloat())
        fun limit(picture: Int, room: Int) = ((picture * fit * nextZoom - room) / 2).coerceAtLeast(0f)
        val across = limit(bitmap.width, room.width)
        val down = limit(bitmap.height, room.height)
        zoom = nextZoom
        offset = Offset(next.x.coerceIn(-across, across), next.y.coerceIn(-down, down))
    }
    Image(
        remember(bitmap) { bitmap.asImageBitmap() }, label,
        Modifier.fillMaxSize().onSizeChanged {
            room = it
            place(zoom, offset)
        }.pointerInput(bitmap) {
            detectTransformGestures { centroid, pan, scale, _ ->
                val next = (zoom * scale).coerceIn(1f, 6f)
                val from = centroid - Offset(size.width / 2f, size.height / 2f)
                place(next, from + pan - (from - offset) * (next / zoom))
            }
        }.pointerInput(bitmap) {
            detectTapGestures(onDoubleTap = { at ->
                val start = zoom
                val from = offset
                val target = if (start > 1f) 1f else 2.5f
                val to = if (target == 1f) Offset.Zero else (Offset(size.width / 2f, size.height / 2f) - at) * (target - 1f)
                scope.launch {
                    animate(0f, 1f, animationSpec = tween(220, easing = Settle)) { value, _ ->
                        place(start + (target - start) * value, from + (to - from) * value)
                    }
                }
            })
        }.graphicsLayer {
            scaleX = zoom
            scaleY = zoom
            translationX = offset.x
            translationY = offset.y
        },
        contentScale = ContentScale.Fit,
    )
}

@Composable
internal fun ImagePreferences(browser: BrowserController, revision: ULong) {
    var settings by remember { mutableStateOf<ImageSettings?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(revision) {
        browser.readWorkspace { imageSettings() }.onSuccess { settings = it; error = null }
            .onFailure { error = it.message ?: "Could not load image settings." }
    }
    Text(
        "Images", Modifier.padding(top = 4.dp, start = 4.dp, end = 4.dp), style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    error?.let { Text(it, Modifier.padding(horizontal = 4.dp), color = MaterialTheme.colorScheme.error) }
    val current = settings ?: return
    PageMenuToggleRow(
        "Upload original images", current.uploadOriginals, "When off, only previews upload with your trees.",
    ) { browser.workspace(WorkspaceAction.SetImageSettings(current.copy(uploadOriginals = !current.uploadOriginals))) }
    Text("Download original images", Modifier.padding(horizontal = 14.dp), style = MaterialTheme.typography.titleSmall)
    ChoiceRow(
        listOf(ImageDownload.ON_DEMAND to "On demand", ImageDownload.WIFI to "Wi-Fi", ImageDownload.ALWAYS to "Always"), current.download,
    ) { browser.workspace(WorkspaceAction.SetImageSettings(current.copy(download = it))) }
    PageMenuRow("Clear image cache", enabled = true, onClick = { browser.workspace(WorkspaceAction.ClearImageCache) })
}
