# JNA loads its native bridge by name and reads UniFFI structures by reflection.
-keep class com.sun.jna.** { *; }
# JNA's optional desktop window helpers are never called on Android.
-dontwarn java.awt.Component
-dontwarn java.awt.GraphicsEnvironment
-dontwarn java.awt.HeadlessException
-dontwarn java.awt.Window

-keepclasseswithmembers class uniffi.canopy_android.** {
    native <methods>;
}
-keep class uniffi.canopy_android.** extends com.sun.jna.Structure { *; }
-keep class uniffi.canopy_android.** implements com.sun.jna.Callback { *; }
