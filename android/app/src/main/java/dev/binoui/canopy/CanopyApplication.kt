package dev.binoui.canopy

import android.app.Application
import android.os.StrictMode
import androidx.annotation.MainThread

internal class CanopyApplication : Application() {
    lateinit var profiles: ProfileHost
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
        profiles = ProfileHost(this)
        profiles.start()
    }

    @Suppress("DEPRECATION")
    @MainThread
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= TRIM_MEMORY_RUNNING_LOW && level != TRIM_MEMORY_UI_HIDDEN) {
            profiles.screen.browser?.trimMemory()
        }
    }
}
