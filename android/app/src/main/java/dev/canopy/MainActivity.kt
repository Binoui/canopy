package dev.canopy

import android.os.Bundle
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge

class MainActivity : ComponentActivity() {
    private val browser get() = (application as CanopyApplication).browser
    private var attachment = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val pages = FrameLayout(this)
        attachment = browser.attach(pages)
        setContent { CanopyScreen(browser, pages) }
    }

    override fun onStop() {
        browser.saveScroll(attachment)
        super.onStop()
    }

    override fun onDestroy() {
        browser.detach(attachment)
        super.onDestroy()
    }
}
