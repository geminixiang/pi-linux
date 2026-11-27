package dev.geminixiang.pimobile.linux;

import android.content.res.AssetManager;
import java.io.IOException;

/** The JNI surface of libpilinux_embed.so, as pi-mobile's Native.kt declares it (docs/embedding.md). */
public final class Native {
    static { System.loadLibrary("pilinux_embed"); }
    private Native() {}

    /** Returns {instance, installed (1 rootfs, 2 pi-env), installNs, openNs}. */
    public static native long[] open(String store, AssetManager assets, String assetDir, String piEnvAsset,
                                     long ramBytes, String[] dns, int logFd) throws IOException;
    public static native long spawn(long instance, String[] argv, String[] env, String cwd,
                                    int stdin, int stdout, int stderr) throws IOException;
    /** Raw Linux wait status, or -1 after timeoutMs (-1: until exit). */
    public static native int waitFor(long process, long timeoutMs) throws IOException;
    public static native int kill(long process, int signal);
    public static native int release(long process);
    public static native int close(long instance);
    public static native String lastError();
}
