package dev.binoui.canopy

import android.graphics.Color
import android.view.View
import android.webkit.WebChromeClient.CustomViewCallback
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import uniffi.canopy_android.ViewKey

internal class FullscreenVideo(private val activity: ComponentActivity) {
    private data class Video(val owner: ViewKey, val overlay: FrameLayout, val callback: CustomViewCallback)

    private var video: Video? = null
    val active: Boolean get() = video != null

    private val back = object : OnBackPressedCallback(true) {
        override fun handleOnBackPressed() {
            video?.let { hide(it.owner) }
        }
    }

    fun show(owner: ViewKey, view: View, callback: CustomViewCallback) {
        if (active) {
            callback.onCustomViewHidden()
            return
        }
        val content = activity.findViewById<FrameLayout>(android.R.id.content)
        val overlay = FrameLayout(activity).apply {
            setBackgroundColor(Color.BLACK)
            isClickable = true
            addView(view, FrameLayout.LayoutParams(-1, -1))
        }
        video = Video(owner, overlay, callback)
        content.addView(overlay, FrameLayout.LayoutParams(-1, -1))
        activity.onBackPressedDispatcher.addCallback(back)
        updateInsets()
    }

    fun updateInsets() {
        val overlay = video?.overlay ?: return
        WindowCompat.getInsetsController(activity.window, overlay).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
    }

    fun hide(owner: ViewKey) {
        val current = video?.takeIf { it.owner == owner } ?: return
        video = null
        back.remove()
        val content = activity.findViewById<FrameLayout>(android.R.id.content)
        content.removeView(current.overlay)
        current.overlay.removeAllViews()
        WindowCompat.getInsetsController(activity.window, content).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_DEFAULT
            show(WindowInsetsCompat.Type.systemBars())
        }
        current.callback.onCustomViewHidden()
    }
}
