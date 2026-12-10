package dev.binoui.canopy

import android.app.UiModeManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.res.Configuration
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.view.MotionEvent
import android.widget.FrameLayout
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.content.ContextCompat
import androidx.core.content.res.ResourcesCompat
import androidx.fragment.app.FragmentActivity
import uniffi.canopy_android.BrowserInput
import uniffi.canopy_android.ThemeMode

class MainActivity : FragmentActivity() {
    private val browser get() = (application as CanopyApplication).browser
    private val fullscreen = FullscreenVideo(this)
    private val activityPort = ActivityPortImpl(this)
    private val timezoneReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == Intent.ACTION_TIMEZONE_CHANGED) {
                browser.send(BrowserInput.LocalZone(localZone()))
            }
        }
    }
    private var attachment = 0L
    private var zoomPinch: PinchZoom? = null
    private var themeMode = ThemeMode.SYSTEM
    private var resolvedDark = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        resolvedDark = isSystemNight(resources.configuration)
        applySystemBars(resolvedDark)
        val pages = PullToRefreshFrameLayout(this)
        val popups = FrameLayout(this)
        attachment = browser.attach(pages, popups, fullscreen, activityPort)
        browser.setPageAppearance(attachment, resolvedDark)
        extractIncomingUrl(intent, restored = savedInstanceState != null)?.let { url ->
            setIntent(Intent(Intent.ACTION_MAIN))
            browser.send(BrowserInput.Incoming(url))
        }
        ContextCompat.registerReceiver(
            this,
            timezoneReceiver,
            IntentFilter(Intent.ACTION_TIMEZONE_CHANGED),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        setContent {
            CanopyScreen(
                browser = browser,
                pages = pages,
                popups = popups,
                applyTheme = ::applyTheme,
                pinch = { zoomPinch = it },
            )
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        extractIncomingUrl(intent, restored = false)?.let { url ->
            setIntent(Intent(Intent.ACTION_MAIN))
            browser.send(BrowserInput.Incoming(url))
        }
    }

    private fun applyTheme(mode: ThemeMode, dark: Boolean) {
        themeMode = mode
        resolvedDark = dark
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            getSystemService(UiModeManager::class.java)?.setApplicationNightMode(Appearance.nightMode(mode))
        }
        applySystemBars(dark)
        browser.setPageAppearance(attachment, dark)
    }

    private fun applySystemBars(dark: Boolean) {
        val style = SystemBarStyle.auto(Color.TRANSPARENT, Color.TRANSPARENT) { dark }
        enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
    }

    private fun isSystemNight(configuration: Configuration): Boolean =
        (configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (!fullscreen.active && browser.engine.value.popup == null && zoomPinch?.handle(event) {
                val cancel = MotionEvent.obtain(event)
                cancel.action = MotionEvent.ACTION_CANCEL
                try {
                    super.dispatchTouchEvent(cancel)
                } finally {
                    cancel.recycle()
                }
            } == true
        ) return true
        return super.dispatchTouchEvent(event)
    }

    override fun onStart() {
        super.onStart()
        browser.setForeground(attachment, true)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        ResourcesCompat.ThemeCompat.rebase(theme)
        resolvedDark = Appearance.dark(themeMode, isSystemNight(newConfig))
        applySystemBars(resolvedDark)
        fullscreen.updateInsets()
        browser.setPageAppearance(attachment, resolvedDark)
    }

    override fun onStop() {
        browser.saveScroll(attachment)
        browser.setForeground(attachment, false)
        super.onStop()
    }

    override fun onDestroy() {
        unregisterReceiver(timezoneReceiver)
        activityPort.close()
        browser.detach(attachment)
        super.onDestroy()
    }
}
