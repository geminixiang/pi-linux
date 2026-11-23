package dev.geminixiang.pilinux.test;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Message;
import android.os.Messenger;
import android.os.Process;
import android.os.SystemClock;
import java.io.IOException;
import java.util.function.IntConsumer;

// The activity and the headless launcher use the same main-thread command path.
final class Runner {
    private static Runner singleton;

    static Runner get(Context context) {
        if (singleton == null) singleton = new Runner(context.getApplicationContext());
        return singleton;
    }

    private final Context context;
    private final Handler main = new Handler(Looper.getMainLooper());
    private Job active;
    private IntConsumer completed;
    private Messenger remote;
    private boolean bound;
    private final Messenger replies = new Messenger(new Handler(Looper.getMainLooper(), msg -> {
        if (msg.what != LinuxService.RESULT || active == null || !active.service) return false;
        complete(msg.getData());
        return true;
    }));
    private final ServiceConnection connection = new ServiceConnection() {
        @Override public void onServiceConnected(ComponentName name, IBinder binder) {
            remote = new Messenger(binder);
            if (active != null && active.service && active.request != null) sendRemote(active);
        }
        @Override public void onServiceDisconnected(ComponentName name) { dead("service disconnected"); }
        @Override public void onBindingDied(ComponentName name) { dead("service binding died"); }
        @Override public void onNullBinding(ComponentName name) { dead("service refused binding"); }
    };

    private Runner(Context context) { this.context = context; }

    boolean start(Intent intent, Runnable written, IntConsumer done) {
        long start = SystemClock.elapsedRealtimeNanos();
        String id = intent.getStringExtra("id");
        if (id == null || !id.matches("[A-Za-z0-9_-]{1,96}")) return false;
        Bundle request = intent.getExtras();
        String op = request.getString("op", "run");
        String host = request.getString("host", "in");
        Job job = new Job(context, id, host.equals("service"), start, written);
        if (active != null) {
            if (active.id.equals(id)) return false;
            job.finish(Guest.failure("one request at a time"));
            return true;
        }
        active = job;
        completed = done;
        try {
            String cache = request.getString("cache", "switch");
            if (!(host.equals("in") || host.equals("service")) ||
                !(cache.equals("switch") || cache.equals("dual")) || request.getLong("ram_bytes") < 0 ||
                !java.util.Set.of("run", "open", "close", "panic", "wild", "install",
                        "bootstrap", "stage", "shared", "t1", "counter", "network-probe", "pool", "fsck-service").contains(op)) {
                throw new IOException("invalid host, cache, operation or memory size");
            }
            job.request = request;
            if (java.util.Set.of("run", "bootstrap", "shared", "t1", "counter", "network-probe").contains(op)) job.pipes();
            if (op.equals("install")) {
                Guest.WORKER.execute(() -> {
                    try {
                        job.install = Rootfs.install(context);
                        main.post(() -> dispatch(job));
                    } catch (Exception e) {
                        main.post(() -> complete(Guest.failure(e.toString())));
                    }
                });
            } else dispatch(job);
        } catch (Exception e) {
            complete(Guest.failure(e.toString()));
        }
        return true;
    }

    private void dispatch(Job job) {
        if (active != job) return;
        try {
            if (job.service) {
                Intent intent = new Intent(context, LinuxService.class);
                if (remote != null) sendRemote(job);
                else if (!bound && !(bound = context.bindService(intent, connection, Context.BIND_AUTO_CREATE))) {
                    throw new IOException("bindService returned false");
                }
            } else {
                Bundle request = job.request;
                job.request = null; // worker takes ownership of the pipe ends
                Guest.WORKER.execute(() -> {
                    Bundle result = Guest.execute(context, request);
                    main.post(() -> complete(result));
                });
            }
        } catch (Exception e) {
            complete(Guest.failure(e.toString()));
        }
    }

    private void sendRemote(Job job) {
        Message msg = Message.obtain(null, LinuxService.REQUEST);
        msg.replyTo = replies;
        msg.setData(job.request);
        try {
            remote.send(msg);
        } catch (Exception e) {
            dead(e.toString());
        } finally {
            job.closeRequest(); // Messenger parcels copies; release the client's pipe ends
        }
    }

    private void dead(String reason) {
        remote = null;
        if (bound) {
            context.unbindService(connection);
            bound = false;
        }
        if (active != null && active.service) complete(Guest.failure(reason));
    }

    private void complete(Bundle result) {
        if (active == null) return;
        Job job = active;
        IntConsumer done = completed;
        active = null;
        completed = null;
        result.putInt("ui_pid", Process.myPid());
        job.finish(result);
        if (done != null) done.accept(result.getInt("rc"));
    }
}
