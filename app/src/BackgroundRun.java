package dev.geminixiang.pilinux.test;

import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.os.PowerManager;
import android.os.Process;
import android.os.SystemClock;
import android.system.Os;
import android.system.OsConstants;
import android.util.Log;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import org.json.JSONException;
import org.json.JSONObject;

// No Activity, Binder client, pipe reader, wake lock, or alarm is required for this fixture.
final class BackgroundRun {
    private static final String TAG = "pi-linux-test";
    private static boolean running;

    static synchronized boolean start(Context context, Intent intent, Runnable stop) {
        String id = intent.getStringExtra("id");
        int loops = intent.getIntExtra("loops", 0);
        if (running || id == null || !id.matches("[a-zA-Z0-9_-]{1,96}") || loops < 1 || loops > 10_000_000) {
            return false;
        }
        running = true;
        Context app = context.getApplicationContext();
        Guest.WORKER.execute(() -> {
            try {
                run(app, id, loops);
            } catch (IOException | JSONException e) {
                Log.e(TAG, "writing background evidence for " + id, e);
            } finally {
                synchronized (BackgroundRun.class) { running = false; }
                stop.run();
            }
        });
        return true;
    }

    private record Sample(long utcMs, long elapsedNs, long uptimeMs, boolean interactive) {
        static Sample now(PowerManager power) {
            return new Sample(System.currentTimeMillis(), SystemClock.elapsedRealtimeNanos(),
                    SystemClock.uptimeMillis(), power.isInteractive());
        }

        JSONObject json() throws JSONException {
            return new JSONObject().put("utc_ms", utcMs).put("elapsed_ns", elapsedNs)
                    .put("uptime_ms", uptimeMs).put("interactive", interactive);
        }
    }

    private static void run(Context context, String id, int loops) throws IOException, JSONException {
        Path dir = Files.createDirectories(context.getFilesDir().toPath().resolve("background"));
        Path heart = dir.resolve(id + ".heartbeat.jsonl");
        PowerManager power = context.getSystemService(PowerManager.class);
        Sample start = Sample.now(power);
        beat(heart, "start", start, 0L);
        ScheduledExecutorService timer = Executors.newSingleThreadScheduledExecutor();
        try {
            timer.scheduleWithFixedDelay(() -> {
                try {
                    beat(heart, "heartbeat", Sample.now(power), workerCpuNs());
                } catch (IOException | JSONException e) {
                    Log.e(TAG, "writing heartbeat for " + id, e);
                }
            }, 30, 30, TimeUnit.SECONDS);
            Bundle args = new Bundle();
            args.putString("argv", "[\"/step3/guest\",\"0\",\"" + loops + "\"]");
            args.putBoolean("measure_cpu", true);
            Bundle reply = Guest.execute(context, args); // no fds: library uses /dev/null
            Sample end = Sample.now(power);
            JSONObject result = new JSONObject().put("id", id).put("process", android.app.Application.getProcessName())
                    .put("pid", Process.myPid()).put("loops_million", loops)
                    .put("rc", reply.getInt("rc")).put("error", reply.getString("error", ""))
                    .put("status", value(reply, "status")).put("guest_cpu_ns", value(reply, "cpu_ns"))
                    .put("start", start.json()).put("end", end.json());
            Path tmp = dir.resolve(id + ".partial");
            Files.writeString(tmp, result + "\n");
            Files.move(tmp, dir.resolve(id + ".json"), StandardCopyOption.ATOMIC_MOVE,
                    StandardCopyOption.REPLACE_EXISTING);
        } finally {
            timer.shutdownNow();
        }
    }

    private static Object value(Bundle b, String key) {
        if (!b.containsKey(key)) return JSONObject.NULL;
        return key.equals("status") ? b.getInt(key) : b.getLong(key);
    }

    // Each trial starts a fresh instance and runs one guest task. Its worker
    // thread is named pl-<guest pid>: pl-2 since PID 1 became the virtual
    // reaper, so take the lowest pl-<number> instead of a fixed name.
    // This progress sample uses Linux accounting ticks; the result uses the worker's exact clock.
    private static Long workerCpuNs() {
        long hz = Os.sysconf(OsConstants._SC_CLK_TCK);
        if (hz <= 0) return null;
        java.util.regex.Pattern worker = java.util.regex.Pattern.compile(" \\(pl-(\\d+)\\)$");
        long lowest = Long.MAX_VALUE;
        Long cpu = null;
        try (var tasks = Files.newDirectoryStream(Path.of("/proc/self/task"))) {
            for (Path task : tasks) {
                try {
                    String stat = Files.readString(task.resolve("stat"));
                    int end = stat.lastIndexOf(')');
                    if (end < 0) continue;
                    var name = worker.matcher(stat.substring(0, end + 1));
                    if (!name.find() || Long.parseLong(name.group(1)) >= lowest) continue;
                    // After comm: field 3 is index 0, so utime/stime are indices 11/12.
                    String[] values = stat.substring(end + 2).trim().split(" +");
                    long ticks = Long.parseLong(values[11]) + Long.parseLong(values[12]);
                    lowest = Long.parseLong(name.group(1));
                    cpu = ticks * 1_000_000_000L / hz;
                } catch (IOException | NumberFormatException e) {
                    // A thread may have exited between directory enumeration and read.
                }
            }
        } catch (IOException e) {
            Log.w(TAG, "reading guest CPU progress", e);
        }
        return cpu;
    }

    private static void beat(Path path, String event, Sample sample, Long cpuNs) throws IOException, JSONException {
        JSONObject line = sample.json().put("event", event).put("pid", Process.myPid())
                .put("guest_cpu_ns", cpuNs == null ? JSONObject.NULL : cpuNs);
        Files.writeString(path, line + "\n", StandardOpenOption.CREATE, StandardOpenOption.APPEND);
    }
}
