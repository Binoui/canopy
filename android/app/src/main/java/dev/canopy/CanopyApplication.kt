package dev.canopy

import android.app.Application
import android.os.StrictMode
import androidx.annotation.MainThread
import uniffi.canopy_android.BrowserInput

internal class CanopyApplication : Application() {
    lateinit var browser: BrowserController
        private set

    override fun onCreate() {
        super.onCreate()
        if (BuildConfig.DEBUG) {
            StrictMode.setThreadPolicy(
                StrictMode.ThreadPolicy.Builder()
                    .detectDiskReads()
                    .detectDiskWrites()
                    .detectNetwork()
                    .penaltyLog()
                    .build(),
            )
        }
        browser = BrowserController(this)
    }

    @Suppress("DEPRECATION")
    @MainThread
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= TRIM_MEMORY_RUNNING_LOW && level != TRIM_MEMORY_UI_HIDDEN) {
            browser.send(BrowserInput.LiveLimit(1u))
        }
    }
}
