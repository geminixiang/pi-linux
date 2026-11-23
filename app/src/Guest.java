package dev.geminixiang.pilinux.test;

import android.content.Context;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import java.io.File;
import java.io.IOException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;

// Each hosting process has one worker and owns its own instance. No JNI on UI/Binder threads.
final class Guest {
    static final ExecutorService WORKER = Executors.newSingleThreadExecutor();
    static final int HOST_ERROR = -10000;
    private static long instance, ram;
    private static boolean dual, guard, writable, raw;
    private static String[] dns;
    private static String profile;

    private static final class Native {
        static {
            System.loadLibrary("pilinux_jni");
            System.loadLibrary("pilinux_oracle");
        }
        static native int oracle(int kind, int out);
        static native int networkProbe(String[] dns, int out);
        static native int pool(long instance, boolean audit, long[] values);
        static native int fsck(String directory, long[] counts);
        static native int profile(String prefix, boolean summary);
        static native int open(String root, String store, long bytes, boolean dual, boolean guard,
                               boolean writable, boolean raw, String[] servers, long[] handle);
        static native int bootstrap(long instance, android.content.res.AssetManager assets, int out, int err);
        static native int stage(long instance, String input, String guest, int mode);
        static native int close(long instance);
        static native int run(long instance, String[] argv, int in, int out, int err, int[] status, long[] cpu, long[] phases);
        static native int inject(long instance, boolean wild);
        static native String error(long instance, int rc);
    }

    static Bundle failure(String error) {
        Bundle result = new Bundle();
        result.putInt("rc", HOST_ERROR);
        result.putString("error", error);
        return result;
    }

    static Bundle execute(Context context, Bundle request) {
        Bundle reply = new Bundle();
        int rc = 0;
        String error = null;
        String op = request.getString("op", "run");
        try (ParcelFileDescriptor in = request.getParcelable("in", ParcelFileDescriptor.class);
             ParcelFileDescriptor out = request.getParcelable("out", ParcelFileDescriptor.class);
             ParcelFileDescriptor err = request.getParcelable("err", ParcelFileDescriptor.class)) {
            if (op.equals("shared") || op.equals("t1") || op.equals("counter")) {
                rc = Native.oracle(op.equals("counter") ? 2 : op.equals("t1") ? 1 : 0, fd(out));
            } else if (op.equals("network-probe")) {
                rc = Native.networkProbe(AppNetwork.dns(context), fd(out));
            } else if (op.equals("fsck-service")) {
                File store = new File(context.getFilesDir(), "writable-service");
                long[] result = new long[4];
                rc = Native.fsck(store.getPath(), result);
                if (rc == 0) {
                    reply.putLong("journal_tail", result[0]);
                    reply.putLong("garbage", result[1]);
                    reply.putLong("torn", result[2]);
                    reply.putLong("missing", result[3]);
                }
            } else if (op.equals("close")) {
                if (instance != 0) rc = close();
            } else {
                long bytes = request.getLong("ram_bytes");
                boolean useDual = request.getString("cache", "switch").equals("dual");
                boolean useGuard = request.getBoolean("guard");
                boolean useStore = request.getBoolean("writable");
                boolean useRaw = useStore && (op.equals("bootstrap") || request.getBoolean("raw"));
                String[] servers = useStore && !useRaw && request.getBoolean("network") ? AppNetwork.dns(context) : null;
                String trace = request.getString("profile");
                if (trace != null && !trace.matches("[A-Za-z0-9_-]{1,96}")) throw new IOException("bad profile name");
                if (instance != 0 && (bytes != ram || dual != useDual || guard != useGuard ||
                        writable != useStore || raw != useRaw || !java.util.Arrays.equals(dns, servers) ||
                        !java.util.Objects.equals(profile, trace))) {
                    rc = close();
                }
                if (rc == 0 && instance == 0) {
                    File root = new File(context.getFilesDir(), "rootfs");
                    String name = useStore ? (request.getString("host").equals("service") ?
                            "writable-service" : "writable-in") : "store";
                    File store = new File(context.getFilesDir(), name);
                    // pl_open owns store setup; the app never pokes its journal/object layout.
                    long[] handle = new long[1];
                    rc = Native.profile(trace == null ? null : new File(context.getFilesDir(), "results/" + trace).getPath(),
                            request.getBoolean("profile_summary"));
                    if (rc == 0) {
                        long start = android.os.SystemClock.elapsedRealtimeNanos();
                        try {
                            rc = Native.open(root.getPath(), store.getPath(), bytes, useDual, useGuard,
                                    useStore, useRaw, servers, handle);
                        } finally {
                            Native.profile(null, false);
                        }
                        reply.putLong("open_ns", android.os.SystemClock.elapsedRealtimeNanos() - start);
                    }
                    if (rc == 0) {
                        if (handle[0] == 0) throw new IOException("pl_open returned no instance");
                        instance = handle[0]; // opaque bits, including Android's heap pointer tag
                        ram = bytes;
                        dual = useDual;
                        guard = useGuard;
                        writable = useStore;
                        raw = useRaw;
                        dns = servers;
                        profile = trace;
                    }
                }
                if (rc == 0 && op.equals("bootstrap")) {
                    if (!useStore) throw new IOException("bootstrap needs a writable store");
                    rc = Native.bootstrap(instance, context.getAssets(), fd(out), fd(err));
                } else if (rc == 0 && op.equals("stage")) {
                    String source = request.getString("source", "");
                    String dest = request.getString("dest", "");
                    if (!useStore || !source.matches("[A-Za-z0-9_.-]{1,96}") ||
                            source.equals(".") || source.equals("..") || !dest.startsWith("/")) {
                        throw new IOException("bad stage paths");
                    }
                    File input = new File(context.getFilesDir(), "inputs/" + source);
                    rc = Native.stage(instance, input.getPath(), dest, request.getInt("mode", 0644));
                } else if (rc == 0 && op.equals("pool")) {
                    long[] info = new long[2];
                    rc = Native.pool(instance, request.getBoolean("audit"), info);
                    if (rc == 0) {
                        reply.putLong("pool_bytes", info[0]);
                        reply.putLong("pool_peak_bytes", info[1]);
                    }
                } else if (rc == 0 && op.equals("run")) {
                    JSONArray args = new JSONArray(request.getString("argv"));
                    if (args.length() == 0 || args.length() > 128) throw new IOException("bad argv length");
                    String[] argv = new String[args.length()];
                    for (int i = 0; i < argv.length; i++) argv[i] = args.getString(i);
                    int[] status = new int[1];
                    long[] cpu = request.getBoolean("measure_cpu") ? new long[1] : null;
                    long[] phases = new long[2];
                    long start = android.os.SystemClock.elapsedRealtimeNanos();
                    rc = Native.run(instance, argv, fd(in), fd(out), fd(err), status, cpu, phases);
                    reply.putLong("run_ns", android.os.SystemClock.elapsedRealtimeNanos() - start);
                    if (rc == 0) {
                        reply.putInt("status", status[0]);
                        reply.putLong("spawn_ns", phases[0]);
                        reply.putLong("wait_ns", phases[1]);
                        if (cpu != null) reply.putLong("cpu_ns", cpu[0]);
                    }
                } else if (rc == 0 && (op.equals("panic") || op.equals("wild"))) {
                    rc = Native.inject(instance, op.equals("wild"));
                }
            }
            if (rc != 0) error = Native.error(instance, rc);
        } catch (Exception | LinkageError e) {
            rc = HOST_ERROR;
            error = e.toString();
        }
        reply.putInt("pid", Process.myPid());
        reply.putInt("rc", rc);
        reply.putString("error", error);
        return reply;
    }

    private static int fd(ParcelFileDescriptor fd) { return fd == null ? -1 : fd.getFd(); }

    private static int close() {
        long handle = instance;
        instance = 0;
        return Native.close(handle);
    }
}
