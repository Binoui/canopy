package dev.canopy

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

internal class MapPictures(filesDir: File, private val scope: CoroutineScope) {
    internal enum class Kind(val directory: String, val extension: String, val capacity: Int) {
        PAGE("pictures", "webp", 128),
        ICON("icons", "png", 256),
    }

    private data class Asset(val kind: Kind, val key: String)

    private val directory = filesDir
    private val disk = Dispatchers.IO.limitedParallelism(1)
    private val changed = MutableStateFlow(0L)
    private val memory = object : LruCache<Asset, Bitmap>(8 * 1024 * 1024) {
        override fun sizeOf(key: Asset, value: Bitmap): Int = value.byteCount
    }

    fun cachedPage(page: PageId): Bitmap? = memory.get(Asset(Kind.PAGE, page.ulid))

    fun savePage(page: PageId, bitmap: Bitmap) = save(Asset(Kind.PAGE, page.ulid), bitmap)

    fun saveIcon(site: String, bitmap: Bitmap) {
        if (bitmap.hasIconDetail()) save(Asset(Kind.ICON, site), bitmap)
    }

    @Composable
    fun page(page: PageId): Bitmap? = bitmap(Asset(Kind.PAGE, page.ulid))

    @Composable
    fun icon(site: String): Bitmap? = bitmap(Asset(Kind.ICON, site))

    private fun save(asset: Asset, bitmap: Bitmap) {
        val file = file(asset) ?: return
        memory.put(asset, bitmap)
        changed.value++
        scope.launch(disk) {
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
                    val file = file(asset) ?: return@withContext null
                    BitmapFactory.decodeFile(file.path)
                        ?.takeIf { asset.kind != Kind.ICON || it.hasIconDetail() }
                        ?.also { memory.put(asset, it) }
                }
            }
        }
        return bitmap
    }

    private fun file(asset: Asset): File? {
        if (asset.key.isEmpty() || asset.key.any { !it.isLetterOrDigit() && it !in "._-:[]" }) return null
        return File(File(directory, asset.kind.directory), "${asset.key}.${asset.kind.extension}")
    }
}

private fun Bitmap.hasIconDetail() = width > 1 && height > 1

internal fun iconSite(url: String): String? = Uri.parse(url).host?.lowercase()?.removePrefix("www.")
