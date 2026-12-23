package dev.binoui.canopy

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import java.util.UUID

internal interface SecretClipboardPlatform {
    fun setSensitiveText(label: String, text: String, ownerToken: String)
    fun currentOwnerToken(): String?
    fun clear()
    fun schedule(delayMs: Long, action: () -> Unit): () -> Unit
}

internal class AndroidSecretClipboardPlatform(
    context: Context,
    private val handler: Handler = Handler(Looper.getMainLooper()),
) : SecretClipboardPlatform {
    private val clipboard = context.getSystemService(ClipboardManager::class.java)

    override fun setSensitiveText(label: String, text: String, ownerToken: String) {
        val clip = ClipData.newPlainText(label, text)
        val extras = PersistableBundle().apply {
            val sensitiveKey = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                ClipDescription.EXTRA_IS_SENSITIVE
            } else {
                SecretClipboard.EXTRA_IS_SENSITIVE_COMPAT
            }
            putBoolean(sensitiveKey, true)
            putString(SecretClipboard.OWNER_TOKEN_EXTRA, ownerToken)
        }
        clip.description.extras = extras
        clipboard?.setPrimaryClip(clip)
    }

    override fun currentOwnerToken(): String? =
        clipboard?.primaryClipDescription?.extras?.getString(SecretClipboard.OWNER_TOKEN_EXTRA)

    override fun clear() {
        val manager = clipboard ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            manager.clearPrimaryClip()
        } else {
            manager.setPrimaryClip(ClipData.newPlainText("", ""))
        }
    }

    override fun schedule(delayMs: Long, action: () -> Unit): () -> Unit {
        val runnable = Runnable { action() }
        handler.postDelayed(runnable, delayMs)
        return { handler.removeCallbacks(runnable) }
    }
}

internal class SecretClipboard(
    private val platform: SecretClipboardPlatform,
    private val isForeground: () -> Boolean,
    private val nextToken: () -> String = { UUID.randomUUID().toString() },
    private val clearDelayMs: Long = DEFAULT_CLEAR_DELAY_MS,
) {
    private var activeToken: String? = null
    private var pendingClearToken: String? = null
    private var cancelScheduled: (() -> Unit)? = null

    fun copy(secret: String) {
        cancelScheduled?.invoke()
        cancelScheduled = null
        pendingClearToken = null

        val token = nextToken()
        activeToken = token
        platform.setSensitiveText(CLIP_LABEL, secret, token)
        cancelScheduled = platform.schedule(clearDelayMs) {
            cancelScheduled = null
            if (activeToken != token) return@schedule
            if (!isForeground()) {
                pendingClearToken = token
                return@schedule
            }
            clearIfOwned(token)
        }
    }

    fun close() {
        cancelScheduled?.invoke()
        cancelScheduled = null
        pendingClearToken = null
        activeToken?.let(::clearIfOwned)
    }

    fun onForeground() {
        val token = pendingClearToken ?: return
        pendingClearToken = null
        if (activeToken == token && isForeground()) {
            clearIfOwned(token)
        }
    }

    private fun clearIfOwned(token: String) {
        if (platform.currentOwnerToken() == token) {
            platform.clear()
        }
        if (activeToken == token) {
            activeToken = null
        }
    }

    companion object {
        const val CLIP_LABEL = "canopy-secret"
        const val EXTRA_IS_SENSITIVE_COMPAT = "android.content.extra.IS_SENSITIVE"
        const val OWNER_TOKEN_EXTRA = "dev.binoui.canopy.secret_clipboard.owner"
        const val DEFAULT_CLEAR_DELAY_MS = 30_000L
    }
}
