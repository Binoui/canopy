package dev.binoui.canopy

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.util.AtomicFile
import android.util.Log
import android.util.LruCache
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.canopy_android.PageId

internal class MapPictures(private val directory: File, private val scope: CoroutineScope) {
    internal enum class Kind(val directory: String, val extension: String, val capacity: Int) {
        PAGE("pictures", "webp", 128),
        ICON("icons", "png", 256),
    }

    private data class Asset(val kind: Kind, val key: String) {
        val validKey: Boolean get() = key.isNotEmpty() && key.all { it.isLetterOrDigit() || it in "._-:[]" }
    }

    private val disk = Dispatchers.IO.limitedParallelism(1)
    private val changed = MutableStateFlow(0L)
    private val memory = object : LruCache<Asset, Bitmap>(8 * 1024 * 1024) {
        override fun sizeOf(key: Asset, value: Bitmap): Int = value.byteCount
    }

    private val thumbnails = object : LruCache<String, Bitmap>(6 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap): Int = value.byteCount
    }

    fun cachedPage(page: PageId): Bitmap? = memory.get(Asset(Kind.PAGE, page.ulid))

    fun savePage(page: PageId, bitmap: Bitmap) = save(Asset(Kind.PAGE, page.ulid), bitmap)

    fun removePages(pages: List<PageId>) {
        if (pages.isEmpty()) return
        val assets = pages.map { Asset(Kind.PAGE, it.ulid) }.filter { it.validKey }
        if (assets.isEmpty()) return
        assets.forEach { memory.remove(it) }
        changed.value++
        scope.launch(disk) {
            assets.forEach { file(it).delete() }
        }
    }

    fun saveIcon(site: String, bitmap: Bitmap) {
        if (bitmap.hasIconDetail()) save(Asset(Kind.ICON, site), bitmap)
    }

    /** What [page] looked like when it was left. */
    @Composable
    fun page(page: PageId): Bitmap? = bitmap(Asset(Kind.PAGE, page.ulid))

    /** The image file at [path], made small enough for a row or a card. */
    @Composable
    fun thumbnail(path: String): Bitmap? {
        val bitmap by produceState(thumbnails.get(path), path) {
            value = thumbnails.get(path) ?: withContext(Dispatchers.IO) { decodeImage(path, 420) }?.also { thumbnails.put(path, it) }
        }
        return bitmap
    }

    @Composable
    fun icon(site: String): Bitmap? = bitmap(Asset(Kind.ICON, site))

    private fun save(asset: Asset, bitmap: Bitmap) {
        if (!asset.validKey) return
        memory.put(asset, bitmap)
        changed.value++
        scope.launch(disk) {
            val file = file(asset)
            file.parentFile?.mkdirs()
            val atomic = AtomicFile(file)
            try {
                val stream = atomic.startWrite()
                try {
                    val format = when {
                        asset.kind == Kind.ICON -> Bitmap.CompressFormat.PNG
                        Build.VERSION.SDK_INT >= 30 -> Bitmap.CompressFormat.WEBP_LOSSY
                        else -> {
                            @Suppress("DEPRECATION")
                            Bitmap.CompressFormat.WEBP
                        }
                    }
                    if (!bitmap.compress(format, 82, stream)) throw IOException("Bitmap encoding failed")
                    atomic.finishWrite(stream)
                } catch (error: IOException) {
                    atomic.failWrite(stream)
                    throw error
                }
                file.parentFile?.listFiles { entry -> entry.extension == asset.kind.extension }
                    ?.sortedByDescending(File::lastModified)
                    ?.drop(asset.kind.capacity)
                    ?.forEach { old ->
                        old.delete()
                        memory.remove(Asset(asset.kind, old.nameWithoutExtension))
                    }
            } catch (error: IOException) {
                Log.w("CanopyPictures", "Could not save an image", error)
            }
        }
    }

    @Composable
    private fun bitmap(asset: Asset): Bitmap? {
        val bitmap by produceState(memory.get(asset), asset) {
            value = memory.get(asset)
            changed.collect {
                value = memory.get(asset) ?: withContext(disk) {
                    if (!asset.validKey) return@withContext null
                    val file = file(asset)
                    BitmapFactory.decodeFile(file.path)
                        ?.takeIf { asset.kind != Kind.ICON || it.hasIconDetail() }
                        ?.also { memory.put(asset, it) }
                }
            }
        }
        return bitmap
    }

    private fun file(asset: Asset): File {
        return File(File(directory, asset.kind.directory), "${asset.key}.${asset.kind.extension}")
    }
}

private fun Bitmap.hasIconDetail() = width > 1 && height > 1

internal fun iconSite(url: String): String? = Uri.parse(url).host?.lowercase()?.removePrefix("www.")
