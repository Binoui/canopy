package dev.binoui.canopy

import android.app.Application
import androidx.annotation.MainThread
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.webkit.WebViewFeature
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.LocalProfile
import uniffi.canopy_android.ProfileList
import uniffi.canopy_android.createProfile
import uniffi.canopy_android.loadProfiles
import uniffi.canopy_android.renameProfile
import uniffi.canopy_android.selectProfile
import uniffi.canopy_android.setProfilePrompt

internal const val UPDATE_WEBVIEW = "Update Android System WebView to use additional profiles."

internal fun LocalProfile.canOpen(multiProfile: Boolean): Boolean = id == DEFAULT_PROFILE_ID || multiProfile

internal fun ProfileList.startupTarget(multiProfile: Boolean): LocalProfile? =
    profiles.singleOrNull { it.id == activeId && it.canOpen(multiProfile) && !askOnStartup }

internal sealed interface ProfileScreen {
    val browser: BrowserController?
    data object Opening : ProfileScreen { override val browser = null }
    data class Choosing(override val browser: BrowserController?) : ProfileScreen
    data class Browsing(override val browser: BrowserController) : ProfileScreen
}

internal class ProfileLinks(private val deliver: (String) -> Boolean) {
    private val pending = ArrayDeque<String>()

    fun receive(url: String) {
        pending.addLast(url)
        flush()
    }

    fun flush() {
        while (pending.isNotEmpty() && deliver(pending.first())) pending.removeFirst()
    }
}

@MainThread
internal class ClosingProfiles(private val scope: CoroutineScope) {
    private val pending = mutableMapOf<String, Deferred<Unit>>()

    fun close(id: String, shutdown: suspend () -> Unit) {
        // Detach views, prompts and the download receiver before another profile can attach.
        pending[id] = scope.async(start = CoroutineStart.UNDISPATCHED) { shutdown() }
    }

    suspend fun checkReady(id: String) {
        val closing = pending[id] ?: return
        check(closing.isCompleted) { "This profile is still saving. Try again in a moment." }
        closing.await()
        pending.remove(id)
    }
}

@MainThread
internal class ProfileHost(private val application: Application) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val closing = ClosingProfiles(scope)
    private val downloads = mutableMapOf<String, ActiveDownloadTracker>()
    private val root by lazy { application.filesDir.absolutePath }

    var screen: ProfileScreen by mutableStateOf(ProfileScreen.Opening)
        private set
    var registry: ProfileList? by mutableStateOf(null)
        private set
    var busy by mutableStateOf(false)
        private set
    var error: String? by mutableStateOf(null)
        private set
    val multiProfile = WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)

    val links = ProfileLinks { url ->
        val browser = (screen as? ProfileScreen.Browsing)?.browser
        if (browser?.isAttached != true) return@ProfileLinks false
        browser.send(BrowserInput.Incoming(url))
        true
    }

    fun start() = command {
        val loaded = withContext(Dispatchers.IO) { loadProfiles(root) }
        registry = loaded
        val target = loaded.startupTarget(multiProfile)
        if (target == null) screen = ProfileScreen.Choosing(null) else activate(target)
    }

    fun showPicker() {
        val current = screen as? ProfileScreen.Browsing ?: return
        screen = ProfileScreen.Choosing(current.browser)
    }

    fun dismissPicker() {
        if (busy) return
        val current = screen.browser ?: return
        error = null
        screen = ProfileScreen.Browsing(current)
        links.flush()
    }

    fun choose(profile: LocalProfile) {
        if (!profile.canOpen(multiProfile)) return
        if (profile.id == registry?.activeId && screen.browser != null) {
            dismissPicker()
        } else {
            command { activate(profile) }
        }
    }

    fun create(name: String) {
        if (!multiProfile) return
        command {
            val updated = withContext(Dispatchers.IO) { createProfile(root, name) }
            registry = updated
            activate(updated.profiles.last())
        }
    }

    fun rename(id: String, name: String) = command {
        registry = withContext(Dispatchers.IO) { renameProfile(root, id, name) }
    }

    fun askAtStartup(ask: Boolean) = command {
        registry = withContext(Dispatchers.IO) { setProfilePrompt(root, ask) }
    }

    private suspend fun activate(profile: LocalProfile) {
        closing.checkReady(profile.id)
        val previous = screen.browser
        screen = ProfileScreen.Opening
        if (previous != null) closing.close(checkNotNull(registry).activeId) { previous.close() }
        val tracker = downloads.getOrPut(profile.id) { ActiveDownloadTracker() }
        val next = BrowserController(application, ProfileStorage(profile), tracker)
        try {
            next.open()
            if (registry?.activeId != profile.id) {
                registry = withContext(Dispatchers.IO) { selectProfile(root, profile.id) }
            }
            screen = ProfileScreen.Browsing(next)
        } catch (failure: Exception) {
            closing.close(profile.id) { next.close() }
            throw failure
        }
    }

    private fun command(action: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try {
                action()
            } catch (failure: Exception) {
                error = failure.message ?: "Could not open this profile."
                screen = ProfileScreen.Choosing(screen.browser)
            } finally {
                busy = false
            }
        }
    }
}
