# Build and install Canopy for Android

## Build the APK

Install JDK 21, the Android SDK Platform 36 and Build Tools 36.1.0, NDK
29.0.14206865, and Android SDK Platform-Tools. Set `JAVA_HOME` and
`ANDROID_HOME` to your JDK and SDK directories. Add `cargo-ndk` and `adb`
to your path, and install these Rust targets.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
```

From the repository root, build the release APK.

```sh
./android/gradlew -p android :app:assembleRelease
```

Find the APK at `android/app/build/outputs/apk/release/app-release.apk`.
It supports Android 8.0 and later on arm64 and x86_64 devices.

Gradle signs the APK with this machine's debug key by default. To use an
existing release key, set `canopyReleaseStoreFile` to the absolute keystore
path in `~/.gradle/gradle.properties`. Set `canopyReleaseStorePassword`,
`canopyReleaseKeyAlias`, and `canopyReleaseKeyPassword` in the same file.
Use the same signing key for every update to an existing installation.

## Install on your phone

Enable **USB debugging** in **Developer options**, connect your phone over
USB, and approve the computer on your phone. On Android 11 or later, you
can also turn on **Wireless debugging** and select **Pair device with pairing
code**. Connect the phone and computer to the same Wi-Fi network. Run
`adb pair PHONE_IP:PAIRING_PORT` and enter the code when prompted. If the
phone does not connect automatically, run `adb connect PHONE_IP:DEBUG_PORT`
with the address and port from the main **Wireless debugging** screen.

Run `adb devices -l` to check the connection, then install the APK.

```sh
adb install -r android/app/build/outputs/apk/release/app-release.apk
```

If several devices are connected, put `-s SERIAL` before `install`. Open
**Canopy** in the launcher after the install succeeds.

## Milestone 1 limits

Trees and your current page stay on the device. Sync and accounts are a later
milestone. Canopy uses Android's system WebView and its classic navigation
callbacks, so the installed WebView version affects page behavior.

Release verification for this milestone uses the Pixel 8 emulator on Android
16. The phone install steps and other hardware and WebView versions need a
device check.

See the [Android Debug Bridge guide](https://developer.android.com/tools/adb)
for help connecting a device.
