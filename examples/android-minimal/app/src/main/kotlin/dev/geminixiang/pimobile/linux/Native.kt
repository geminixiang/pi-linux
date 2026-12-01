// v0.1.3 resolves JNI methods by this class name. The app ID is separate.
package dev.geminixiang.pimobile.linux

import android.content.res.AssetManager

internal object Native {
    init { System.loadLibrary("pilinux_embed") }

    // Returns the instance handle, install flags, install ns and open ns.
    @JvmStatic external fun open(
        store: String, assets: AssetManager, assetDir: String, piEnvAsset: String?,
        ramBytes: Long, dns: Array<String>, logFd: Int,
    ): LongArray

    @JvmStatic external fun spawn(
        instance: Long, argv: Array<String>, env: Array<String>?, cwd: String?,
        stdin: Int, stdout: Int, stderr: Int,
    ): Long

    @JvmStatic external fun waitFor(process: Long, timeoutMs: Long): Int
    @JvmStatic external fun release(process: Long): Int
    @JvmStatic external fun close(instance: Long): Int
}
