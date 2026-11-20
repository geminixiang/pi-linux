package dev.geminixiang.pilinux.test;

import android.content.Context;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.os.SystemClock;
import android.util.Base64;
import android.util.Log;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import org.json.JSONObject;

final class Job {
    private static final ExecutorService IO = Executors.newCachedThreadPool();
    private static final int PREFIX_LIMIT = 64 * 1024;
    final String id;
    final boolean service;
    Bundle request;
    Rootfs.Result install;
    private final Context context;
    private final long start;
    private final Runnable written;
    private Future<Drain> stdout, stderr;

    Job(Context context, String id, boolean service, long start, Runnable written) {
        this.context = context.getApplicationContext();
        this.id = id;
        this.service = service;
        this.start = start;
        this.written = written;
    }

    void pipes() throws IOException {
        ParcelFileDescriptor[] input = ParcelFileDescriptor.createPipe();
        request.putParcelable("in", input[0]);
        input[1].close(); // commands in this test app get EOF on input
        ParcelFileDescriptor[] out = ParcelFileDescriptor.createPipe();
        request.putParcelable("out", out[1]);
        boolean full = request.getBoolean("spool");
        File directory = new File(context.getFilesDir(), "results");
        if (full) Files.createDirectories(directory.toPath());
        stdout = IO.submit(() -> drain(out[0], full ? new File(directory, id + ".stdout") : null));
        ParcelFileDescriptor[] err = ParcelFileDescriptor.createPipe();
        request.putParcelable("err", err[1]);
        stderr = IO.submit(() -> drain(err[0], full ? new File(directory, id + ".stderr") : null));
    }

    void closeRequest() {
        if (request == null) return;
        for (String key : new String[] {"in", "out", "err"}) {
            ParcelFileDescriptor descriptor = request.getParcelable(key, ParcelFileDescriptor.class);
            if (descriptor != null) {
                try { descriptor.close(); }
                catch (IOException e) { Log.w("pi-linux-test", "close " + key, e); }
            }
        }
        request = null;
    }

    void finish(Bundle result) {
        long statusTime = SystemClock.elapsedRealtimeNanos();
        closeRequest();
        IO.execute(() -> {
            try {
                JSONObject json = new JSONObject();
                json.put("id", id);
                json.put("host", service ? "service" : "in");
                json.put("ui_pid", result.getInt("ui_pid", Process.myPid()));
                json.put("pid", result.containsKey("pid") ? result.getInt("pid") : JSONObject.NULL);
                json.put("rc", result.getInt("rc"));
                json.put("error", result.getString("error", ""));
                json.put("status", result.containsKey("status") ? result.getInt("status") : JSONObject.NULL);
                json.put("elapsed_ns", statusTime - start);
                for (String key : new String[] {"open_ns", "run_ns", "spawn_ns", "wait_ns", "cpu_ns", "pool_bytes", "pool_peak_bytes",
                        "journal_tail", "garbage", "torn", "missing"}) {
                    if (result.containsKey(key)) json.put(key, result.getLong(key));
                }
                if (install != null) {
                    json.put("install_source", install.source());
                    json.put("extract_ns", install.elapsedNs());
                }
                if (stdout != null && stderr != null) {
                    Drain out = stdout.get(), err = stderr.get();
                    putDrain(json, "stdout", out);
                    putDrain(json, "stderr", err);
                    json.put("transfer_ns", out.eof - start);
                }
                File directory = new File(context.getFilesDir(), "results");
                Files.createDirectories(directory.toPath());
                File temporary = File.createTempFile(id + "---", ".tmp", directory);
                Files.writeString(temporary.toPath(), json.toString() + "\n");
                Files.move(temporary.toPath(), new File(directory, id + ".json").toPath(),
                        StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
            } catch (Exception e) {
                Log.e("pi-linux-test", "writing result " + id, e);
            } finally {
                if (written != null) written.run();
            }
        });
    }

    private static void putDrain(JSONObject json, String stream, Drain drain) throws Exception {
        json.put(stream + "_b64", Base64.encodeToString(drain.prefix, Base64.NO_WRAP));
        json.put(stream + "_bytes", drain.bytes);
    }

    private record Drain(byte[] prefix, long bytes, long eof) {}

    private static Drain drain(ParcelFileDescriptor fd, File file) throws IOException {
        try (var in = new ParcelFileDescriptor.AutoCloseInputStream(fd);
             var spool = file == null ? java.io.OutputStream.nullOutputStream() : Files.newOutputStream(file.toPath())) {
            var prefix = new ByteArrayOutputStream();
            byte[] buffer = new byte[64 * 1024];
            long total = 0;
            for (int n; (n = in.read(buffer)) != -1;) {
                spool.write(buffer, 0, n);
                prefix.write(buffer, 0, Math.min(n, PREFIX_LIMIT - prefix.size()));
                total += n;
            }
            return new Drain(prefix.toByteArray(), total, SystemClock.elapsedRealtimeNanos());
        }
    }
}
