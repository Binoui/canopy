package dev.canopy

import android.os.Bundle
import android.view.MotionEvent
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge

class MainActivity : ComponentActivity() {
    private val browser get() = (application as CanopyApplication).browser
    private var attachment = 0L
    private var zoomPinch: PinchZoom? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val pages = FrameLayout(this)
        attachment = browser.attach(pages)
        setContent { CanopyScreen(browser, pages) { zoomPinch = it } }
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (zoomPinch?.handle(event) {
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

    override fun onStop() {
        browser.saveScroll(attachment)
        browser.setForeground(attachment, false)
        super.onStop()
    }

    override fun onDestroy() {
        browser.detach(attachment)
        super.onDestroy()
    }
}
