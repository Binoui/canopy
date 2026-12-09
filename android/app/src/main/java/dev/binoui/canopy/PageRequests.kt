package dev.binoui.canopy

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.webkit.PermissionRequest
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.MainThread
import androidx.core.content.ContextCompat
import java.util.Locale
import java.util.UUID
import uniffi.canopy_android.ViewKey

internal class Once<T>(private val complete: (T) -> Unit) {
    private var done = false

    fun finish(value: T): Boolean {
        if (done) return false
        done = true
        complete(value)
        return true
    }
}

internal data class FileOrder(
    val acceptMimeTypes: List<String>,
    val multiple: Boolean,
)

internal fun normalizeAcceptTypes(
    rawAccept: Array<String>,
    extToMime: (String) -> String?,
): List<String> {
    val result = LinkedHashSet<String>()
    for (raw in rawAccept) {
        for (part in raw.split(',')) {
            val token = part.trim().lowercase(Locale.ROOT)
            if (token.isEmpty()) continue
            if (token == "*/*") return emptyList()
            val resolved = if (token.startsWith(".")) {
                val ext = token.removePrefix(".")
                if (ext.isEmpty()) continue
                extToMime(ext)?.trim()?.lowercase(Locale.ROOT) ?: continue
            } else {
                token
            }
            if (resolved == "*/*") return emptyList()
            if (isValidMimeType(resolved)) {
                result.add(resolved)
            }
        }
    }
    return result.toList()
}

private fun isValidMimeType(value: String): Boolean {
    val slash = value.indexOf('/')
    if (slash <= 0 || slash != value.lastIndexOf('/') || slash == value.lastIndex) return false
    if (value.any { it.isWhitespace() || it.code < 0x20 || it.code == 0x7F }) return false
    return true
}

internal fun filterSelectedUris(uris: List<String>, appPackage: String): List<String> {
    val result = LinkedHashSet<String>()
    for (raw in uris) {
        val trimmed = raw.trim()
        if (!trimmed.startsWith(CONTENT_SCHEME, ignoreCase = true)) continue
        val rest = trimmed.substring(CONTENT_SCHEME.length)
        val end = rest.indexOfAny(charArrayOf('/', '?', '#')).let { if (it < 0) rest.length else it }
        val authority = rest.substring(0, end)
        if (authority.isBlank() || authority.contains('@') || authority.any { it.isWhitespace() }) continue
        if (appPackage.isNotBlank() &&
            (authority.equals(appPackage, ignoreCase = true) ||
                authority.startsWith("$appPackage.", ignoreCase = true))
        ) {
            continue
        }
        result.add(trimmed)
    }
    return result.toList()
}

internal data class MediaPlan(
    val recognized: List<String>,
    val camera: Boolean,
    val microphone: Boolean,
    val other: Boolean,
    val androidPermissions: List<String>,
)

internal fun planMediaResources(resources: Set<String>): MediaPlan {
    val recognized = buildList {
        for (known in KNOWN_MEDIA_RESOURCES) {
            if (known in resources) add(known)
        }
    }
    val camera = PermissionRequest.RESOURCE_VIDEO_CAPTURE in recognized
    val microphone = PermissionRequest.RESOURCE_AUDIO_CAPTURE in recognized
    val other = PermissionRequest.RESOURCE_MIDI_SYSEX in recognized ||
        PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID in recognized
    val androidPermissions = buildList {
        if (camera) add(Manifest.permission.CAMERA)
        if (microphone) add(Manifest.permission.RECORD_AUDIO)
    }
    return MediaPlan(
        recognized = recognized,
        camera = camera,
        microphone = microphone,
        other = other,
        androidPermissions = androidPermissions,
    )
}

internal fun grantedMediaResources(
    recognized: List<String>,
    grantedPermissions: Set<String>,
): Array<String> = recognized.filter { resource ->
    when (resource) {
        PermissionRequest.RESOURCE_VIDEO_CAPTURE -> Manifest.permission.CAMERA in grantedPermissions
        PermissionRequest.RESOURCE_AUDIO_CAPTURE -> Manifest.permission.RECORD_AUDIO in grantedPermissions
        PermissionRequest.RESOURCE_MIDI_SYSEX,
        PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID,
        -> true
        else -> false
    }
}.toTypedArray()

internal sealed interface SitePrompt {
    val id: Long
    val origin: String

    data class Media(
        override val id: Long,
        override val origin: String,
        val camera: Boolean,
        val microphone: Boolean,
        val other: Boolean,
        val midi: Boolean = false,
        val protectedMedia: Boolean = false,
    ) : SitePrompt

    data class Location(
        override val id: Long,
        override val origin: String,
    ) : SitePrompt
}

internal interface ActivityPort {
    fun granted(permission: String): Boolean
    fun requestPermissions(requestKey: String, permissions: List<String>, answer: (Set<String>) -> Unit)
    fun pickFiles(requestKey: String, order: FileOrder, answer: (Array<Uri>?) -> Unit)
    fun cancelRequest(requestKey: String)
}

@MainThread
internal class ActivityPortImpl(private val activity: ComponentActivity) : ActivityPort {
    private val launchers = mutableMapOf<String, ActivityResultLauncher<*>>()

    override fun granted(permission: String): Boolean =
        ContextCompat.checkSelfPermission(activity, permission) == PackageManager.PERMISSION_GRANTED

    override fun requestPermissions(
        requestKey: String,
        permissions: List<String>,
        answer: (Set<String>) -> Unit,
    ) {
        cancelRequest(requestKey)
        val launcher = activity.activityResultRegistry.register(
            requestKey,
            ActivityResultContracts.RequestMultiplePermissions(),
        ) { results ->
            launchers.remove(requestKey)?.unregister()
            answer(results.filterValues { it }.keys)
        }
        launchers[requestKey] = launcher
        try {
            launcher.launch(permissions.toTypedArray())
        } catch (_: ActivityNotFoundException) {
            cancelRequest(requestKey)
            answer(emptySet())
        }
    }

    override fun pickFiles(
        requestKey: String,
        order: FileOrder,
        answer: (Array<Uri>?) -> Unit,
    ) {
        cancelRequest(requestKey)
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = order.acceptMimeTypes.singleOrNull() ?: "*/*"
            if (order.acceptMimeTypes.size > 1) {
                putExtra(Intent.EXTRA_MIME_TYPES, order.acceptMimeTypes.toTypedArray())
            }
            putExtra(Intent.EXTRA_ALLOW_MULTIPLE, order.multiple)
        }
        val launcher = activity.activityResultRegistry.register(
            requestKey,
            ActivityResultContracts.StartActivityForResult(),
        ) { result ->
            launchers.remove(requestKey)?.unregister()
            val data = result.data
            if (result.resultCode != Activity.RESULT_OK || data == null) {
                answer(null)
                return@register
            }
            val collected = buildList {
                data.data?.toString()?.let(::add)
                val clip = data.clipData
                if (clip != null) {
                    for (i in 0 until clip.itemCount) {
                        clip.getItemAt(i).uri?.toString()?.let(::add)
                    }
                }
            }
            val filtered = filterSelectedUris(collected, activity.packageName)
            val limited = if (order.multiple) filtered else filtered.take(1)
            answer(limited.takeIf { it.isNotEmpty() }?.map(Uri::parse)?.toTypedArray())
        }
        launchers[requestKey] = launcher
        try {
            launcher.launch(intent)
        } catch (_: ActivityNotFoundException) {
            cancelRequest(requestKey)
            answer(null)
        }
    }

    override fun cancelRequest(requestKey: String) {
        launchers.remove(requestKey)?.unregister()
    }

    fun close() {
        val active = launchers.values.toList()
        launchers.clear()
        active.forEach(ActivityResultLauncher<*>::unregister)
    }
}

@MainThread
internal class PageRequests(
    private val port: ActivityPort,
    private val isVisible: (ViewKey) -> Boolean,
    private val publish: (SitePrompt?) -> Unit,
) {
    private class PendingFileRequest(
        val key: String,
        val once: Once<Array<Uri>?>,
    )

    private sealed class PendingPrompt(
        val id: Long,
        val view: ViewKey,
        val prompt: SitePrompt,
    ) {
        var runtimeKey: String? = null
        var awaitingRuntime: Boolean = false

        abstract fun deny()

        class Media(
            id: Long,
            view: ViewKey,
            prompt: SitePrompt.Media,
            val plan: MediaPlan,
            val once: Once<Array<String>?>,
        ) : PendingPrompt(id, view, prompt) {
            override fun deny() {
                once.finish(null)
            }
        }

        class Location(
            id: Long,
            view: ViewKey,
            prompt: SitePrompt.Location,
            val once: Once<Boolean>,
        ) : PendingPrompt(id, view, prompt) {
            override fun deny() {
                once.finish(false)
            }
        }
    }

    private val nonce = UUID.randomUUID().toString()
    private var nextId = 0L
    private val fileRequests = mutableMapOf<ViewKey, PendingFileRequest>()
    private val prompts = ArrayDeque<PendingPrompt>()

    fun openFileChooser(
        view: ViewKey,
        order: FileOrder,
        callback: (Array<Uri>?) -> Unit,
    ): Boolean {
        if (!isVisible(view)) {
            callback(null)
            return true
        }
        fileRequests.remove(view)?.let { old ->
            port.cancelRequest(old.key)
            old.once.finish(null)
        }
        val key = nextKey()
        val pending = PendingFileRequest(key, Once(callback))
        fileRequests[view] = pending
        port.pickFiles(key, order) { uris ->
            if (fileRequests[view] === pending) {
                fileRequests.remove(view)
            }
            pending.once.finish(uris)
        }
        return true
    }

    fun requestMedia(
        view: ViewKey,
        origin: String,
        resources: Set<String>,
        grant: (Array<String>) -> Unit,
        deny: () -> Unit,
    ) {
        val plan = planMediaResources(resources)
        if (!isVisible(view) || plan.recognized.isEmpty()) {
            deny()
            return
        }
        val id = ++nextId
        val prompt = SitePrompt.Media(
            id = id,
            origin = origin,
            camera = plan.camera,
            microphone = plan.microphone,
            other = plan.other,
            midi = PermissionRequest.RESOURCE_MIDI_SYSEX in plan.recognized,
            protectedMedia = PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID in plan.recognized,
        )
        val once = Once<Array<String>?> { granted ->
            if (granted != null && granted.isNotEmpty()) grant(granted) else deny()
        }
        prompts.addLast(PendingPrompt.Media(id, view, prompt, plan, once))
        publishFront()
    }

    fun cancelMedia(origin: String) {
        val index = prompts.indexOfFirst { it is PendingPrompt.Media && it.prompt.origin == origin }
        if (index < 0) return
        val removed = prompts.removeAt(index)
        removed.runtimeKey?.let(port::cancelRequest)
        publishFront()
    }

    fun requestLocation(
        view: ViewKey,
        origin: String,
        answer: (Boolean) -> Unit,
    ) {
        if (!isVisible(view)) {
            answer(false)
            return
        }
        val id = ++nextId
        val prompt = SitePrompt.Location(id = id, origin = origin)
        prompts.addLast(PendingPrompt.Location(id, view, prompt, Once(answer)))
        publishFront()
    }

    fun cancelLocation(origin: String? = null) {
        val index = prompts.indexOfFirst { pending ->
            pending is PendingPrompt.Location && (origin == null || pending.prompt.origin == origin)
        }
        if (index < 0) return
        val removed = prompts.removeAt(index)
        removed.runtimeKey?.let(port::cancelRequest)
        publishFront()
    }

    fun answer(promptId: Long, allow: Boolean) {
        val front = prompts.firstOrNull() ?: return
        if (front.id != promptId || front.awaitingRuntime) return
        if (!allow) {
            prompts.removeFirst()
            front.deny()
            publishFront()
            return
        }
        when (front) {
            is PendingPrompt.Media -> {
                val alreadyGranted = front.plan.androidPermissions.filter(port::granted).toSet()
                val needed = front.plan.androidPermissions.filterNot { it in alreadyGranted }
                if (needed.isEmpty()) {
                    prompts.removeFirst()
                    front.once.finish(front.plan.recognized.toTypedArray())
                    publishFront()
                } else {
                    val key = nextKey()
                    front.runtimeKey = key
                    front.awaitingRuntime = true
                    publishFront()
                    port.requestPermissions(key, needed) { grantedNow ->
                        if (!prompts.remove(front)) return@requestPermissions
                        val allGranted = alreadyGranted + grantedNow
                        val resources = grantedMediaResources(front.plan.recognized, allGranted)
                        front.once.finish(resources.takeIf { it.isNotEmpty() })
                        publishFront()
                    }
                }
            }
            is PendingPrompt.Location -> {
                val already = port.granted(Manifest.permission.ACCESS_FINE_LOCATION) ||
                    port.granted(Manifest.permission.ACCESS_COARSE_LOCATION)
                if (already) {
                    prompts.removeFirst()
                    front.once.finish(true)
                    publishFront()
                } else {
                    val key = nextKey()
                    front.runtimeKey = key
                    front.awaitingRuntime = true
                    publishFront()
                    port.requestPermissions(key, LOCATION_PERMISSIONS) { grantedNow ->
                        if (!prompts.remove(front)) return@requestPermissions
                        val allowed = Manifest.permission.ACCESS_FINE_LOCATION in grantedNow ||
                            Manifest.permission.ACCESS_COARSE_LOCATION in grantedNow
                        front.once.finish(allowed)
                        publishFront()
                    }
                }
            }
        }
    }

    fun retire(view: ViewKey) {
        fileRequests.remove(view)?.let { pending ->
            port.cancelRequest(pending.key)
            pending.once.finish(null)
        }
        val removed = mutableListOf<PendingPrompt>()
        val iterator = prompts.iterator()
        while (iterator.hasNext()) {
            val next = iterator.next()
            if (next.view == view) {
                iterator.remove()
                removed.add(next)
            }
        }
        for (pending in removed) {
            pending.runtimeKey?.let(port::cancelRequest)
            pending.deny()
        }
        publishFront()
    }

    fun close() {
        val activeFiles = fileRequests.values.toList()
        fileRequests.clear()
        for (pending in activeFiles) {
            port.cancelRequest(pending.key)
            pending.once.finish(null)
        }
        val activePrompts = prompts.toList()
        prompts.clear()
        for (pending in activePrompts) {
            pending.runtimeKey?.let(port::cancelRequest)
            pending.deny()
        }
        publish(null)
    }

    private fun nextKey(): String = "canopy:$nonce:${++nextId}"

    private fun publishFront() {
        val front = prompts.firstOrNull()
        publish(front?.takeUnless { it.awaitingRuntime }?.prompt)
    }
}

private const val CONTENT_SCHEME = "content://"

private val KNOWN_MEDIA_RESOURCES = listOf(
    PermissionRequest.RESOURCE_VIDEO_CAPTURE,
    PermissionRequest.RESOURCE_AUDIO_CAPTURE,
    PermissionRequest.RESOURCE_MIDI_SYSEX,
    PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID,
)

private val LOCATION_PERMISSIONS = listOf(
    Manifest.permission.ACCESS_FINE_LOCATION,
    Manifest.permission.ACCESS_COARSE_LOCATION,
)
