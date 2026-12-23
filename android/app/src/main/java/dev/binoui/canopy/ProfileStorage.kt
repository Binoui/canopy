package dev.binoui.canopy

import android.webkit.CookieManager
import android.webkit.WebStorage
import android.webkit.WebView
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.File
import uniffi.canopy_android.LocalProfile

internal const val DEFAULT_PROFILE_ID = "default"

internal const val DEFAULT_SECRET_PREFIX = "dev.binoui.canopy.secrets.v1."

internal class ProfileStorage(profile: LocalProfile) {
    val directory = File(profile.dataDir)
    val namespace = profile.id.takeUnless { it == DEFAULT_PROFILE_ID }
    val syncKey = if (namespace == null) "canopy_sync_vault_v1" else "canopy_sync_vault_v1.$namespace"
    val secretPrefix = if (namespace == null) DEFAULT_SECRET_PREFIX else "dev.binoui.canopy.profiles.$namespace.secrets.v1."

    fun secrets(root: File): File =
        if (namespace == null) File(root, "secrets") else File(root, "profiles/$namespace/secrets")
}

internal class WebViewProfile(storage: ProfileStorage) {
    private val profile = storage.namespace?.let { name ->
        check(WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) { UPDATE_WEBVIEW }
        checkNotNull(ProfileStore.getInstance().getOrCreateProfile(name)) { UPDATE_WEBVIEW }
    }

    val cookies: CookieManager
        get() = if (profile == null) CookieManager.getInstance() else profile.cookieManager

    val siteStorage: WebStorage
        get() = if (profile == null) WebStorage.getInstance() else profile.webStorage

    fun bind(view: WebView) {
        if (profile != null) WebViewCompat.setProfile(view, profile.name)
    }
}
