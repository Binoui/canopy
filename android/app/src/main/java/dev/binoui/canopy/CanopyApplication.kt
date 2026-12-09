package dev.binoui.canopy

import android.app.ActivityManager
import android.app.Application
import android.os.Handler
import android.os.Looper
import android.os.StrictMode
import androidx.annotation.MainThread
import uniffi.canopy_android.BrowserInput

internal class CanopyApplication : Application() {
    lateinit var browser: BrowserController
        private set
    private val main = Handler(Looper.getMainLooper())
    private val restoreLiveViews = object : Runnable {
        override fun run() {
            val memory = ActivityManager.MemoryInfo()
            getSystemService(ActivityManager::class.java).getMemoryInfo(memory)
            if (memory.lowMemory) main.postDelayed(this, MemoryRecoveryDelayMs)
            else browser.send(BrowserInput.LiveLimit(2u))
        }
    }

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
            main.removeCallbacks(restoreLiveViews)
            main.postDelayed(restoreLiveViews, MemoryRecoveryDelayMs)
        }
    }

    private companion object {
        const val MemoryRecoveryDelayMs = 30_000L
    }
}
