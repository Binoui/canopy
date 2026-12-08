package dev.canopy

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.res.Configuration
import android.os.Bundle
import android.view.MotionEvent
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.content.ContextCompat
import androidx.core.content.res.ResourcesCompat
import uniffi.canopy_android.BrowserInput

class MainActivity : ComponentActivity() {
    private val browser get() = (application as CanopyApplication).browser
    private val fullscreen = FullscreenVideo(this)
    private val timezoneReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == Intent.ACTION_TIMEZONE_CHANGED) {
                browser.send(BrowserInput.LocalZone(localZone()))
            }
        }
    }
    private var attachment = 0L
    private var zoomPinch: PinchZoom? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val pages = FrameLayout(this)
        attachment = browser.attach(pages, fullscreen)
        ContextCompat.registerReceiver(
            this,
            timezoneReceiver,
            IntentFilter(Intent.ACTION_TIMEZONE_CHANGED),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        setContent { CanopyScreen(browser, pages) { zoomPinch = it } }
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (!fullscreen.active && zoomPinch?.handle(event) {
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
        enableEdgeToEdge()
        fullscreen.updateInsets()
        browser.updatePageAppearance(attachment)
    }

    override fun onStop() {
        browser.saveScroll(attachment)
        browser.setForeground(attachment, false)
        super.onStop()
    }

    override fun onDestroy() {
        unregisterReceiver(timezoneReceiver)
        browser.detach(attachment)
        super.onDestroy()
    }
}
