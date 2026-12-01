# Embed Alpine in an Android app

This Kotlin app uses the pi-linux v0.1.3 release. It does not build pi-linux or use pi-env.

## Build and install

1. Install [Android Studio](https://developer.android.com/studio) and JDK 21. In SDK Manager, install Android SDK Platform 36, SDK Build-Tools 36, Platform-Tools, and Android Emulator. Download and unzip [Gradle 9.8.2](https://services.gradle.org/distributions/gradle-9.8.2-bin.zip).
2. In Device Manager, start a virtual device with an ARM64 system image. This example was run on API 37; the app declares `minSdk 26`, but older versions are untested. An x86_64 image cannot load the release libraries.
3. Get the example from the pi-linux repository. Run the commands below from the repository root. Replace the `/path/to` values with your local paths.

   ```sh
   export JAVA_HOME=/path/to/jdk-21
   export ANDROID_HOME=/path/to/android-sdk
   export PATH="/path/to/gradle-9.8.2/bin:$ANDROID_HOME/platform-tools:$PATH"
   cd examples/android-minimal
   gradle :app:assembleDebug
   adb devices
   SERIAL=emulator-5556  # replace with your emulator serial
   adb -s "$SERIAL" install app/build/outputs/apk/debug/app-debug.apk
   ```

   The first build downloads Android build dependencies and the two v0.1.3 release assets. You do not need a GitHub login, Rust, or the NDK.

## Run and restart

Use the same emulator serial throughout:

```sh
adb -s "$SERIAL" shell am start -n dev.pilinux.example/.MainActivity
# Wait for the app to show "Alpine 3.24.4" and "Wrote /root/example.txt".
adb -s "$SERIAL" shell am force-stop dev.pilinux.example
adb -s "$SERIAL" shell am start -n dev.pilinux.example/.MainActivity
# The app now shows "Read /root/example.txt: hello from Alpine".
adb -s "$SERIAL" uninstall dev.pilinux.example
```

Uninstall removes the guest store. Force-stop leaves it in the app's private storage.

## Use the release in your app

- [app/build.gradle](app/build.gradle) downloads the release archive and JSON. v0.1.3's JSON lists a SHA-256 for each file, not for the archive. The build checks the archive against GitHub's published digest pinned in the build file, then checks each packaged file against the JSON.
- [Native.kt](app/src/main/kotlin/dev/geminixiang/pimobile/linux/Native.kt) declares the methods in the release's JNI library. Keep its class name `dev.geminixiang.pimobile.linux.Native` because v0.1.3 looks up that name. Your app ID and activity package can be different. This example uses `dev.pilinux.example`. If you enable R8, keep that class and its native methods from being renamed.
- [MainActivity.kt](app/src/main/kotlin/dev/pilinux/example/MainActivity.kt) opens the store off the UI thread with `piEnvAsset = null`. It sends guest output to a file descriptor, waits for the command, and closes the instance before showing the result.

See [the embedding reference](../../docs/embedding.md) for JNI method details and the C ABI.
