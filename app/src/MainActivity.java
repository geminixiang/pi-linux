package dev.geminixiang.pilinux.test;

import android.app.Activity;
import android.content.ComponentName;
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
import android.widget.TextView;
import java.io.IOException;

public final class MainActivity extends Activity {
    private TextView view;
    private Job active;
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

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        view = new TextView(this);
        view.setText("pi-linux test");
        setContentView(view);
        if (saved == null) start(getIntent());
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        start(intent);
    }

    private void start(Intent intent) {
        long start = SystemClock.elapsedRealtimeNanos();
        String id = intent.getStringExtra("id");
        if (id == null || !id.matches("[A-Za-z0-9_-]{1,96}")) return;
        Bundle request = intent.getExtras();
        String op = request.getString("op", "run");
        boolean service = request.getString("host", "in").equals("service");
        Job job = new Job(this, id, service, start);
        if (active != null) {
            if (!active.id.equals(id)) job.finish(Guest.failure("one request at a time"));
            return;
        }
        active = job;
        view.setText("pi-linux test: " + id);
        try {
            String cache = request.getString("cache", "switch");
            String host = request.getString("host", "in");
            if (!(host.equals("in") || host.equals("service")) ||
                !(cache.equals("switch") || cache.equals("dual")) || request.getLong("ram_bytes") < 0 ||
                !java.util.Set.of("run", "open", "close", "panic", "wild", "install").contains(op)) {
                throw new IOException("invalid host, cache, operation or memory size");
            }
            job.request = request;
            if (op.equals("run")) job.pipes();
            if (op.equals("install")) {
                Guest.WORKER.execute(() -> {
                    try {
                        job.install = Rootfs.install(getApplicationContext());
                        runOnUiThread(() -> dispatch(job));
                    } catch (Exception e) {
                        runOnUiThread(() -> complete(Guest.failure(e.toString())));
                    }
                });
            } else dispatch(job);
        } catch (Exception e) {
            complete(Guest.failure(e.toString()));
        }
    }

    private void dispatch(Job job) {
        if (active != job) return;
        boolean foreground = job.request.getBoolean("foreground");
        try {
            if (job.service) {
                Intent intent = new Intent(this, LinuxService.class);
                if (foreground) startForegroundService(intent);
                if (remote != null) sendRemote(job);
                else if (!bound && !(bound = bindService(intent, connection, BIND_AUTO_CREATE))) {
                    throw new IOException("bindService returned false");
                }
            } else {
                Intent intent = new Intent(this, LocalForeground.class);
                if (foreground) startForegroundService(intent);
                Bundle request = job.request;
                job.request = null; // worker takes ownership of the pipe ends
                Guest.WORKER.execute(() -> {
                    Bundle result = Guest.execute(getApplicationContext(), request);
                    runOnUiThread(() -> {
                        if (foreground) stopService(intent);
                        complete(result);
                    });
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
            job.closeRequest(); // Messenger parcels copies; release the UI's pipe ends
        }
    }

    private void dead(String reason) {
        remote = null;
        if (bound) {
            unbindService(connection);
            bound = false;
        }
        if (active != null && active.service) complete(Guest.failure(reason));
    }

    private void complete(Bundle result) {
        if (active == null) return;
        Job job = active;
        active = null;
        result.putInt("ui_pid", Process.myPid());
        view.setText("pi-linux test: " + job.id + " rc=" + result.getInt("rc"));
        job.finish(result);
    }

    @Override protected void onDestroy() {
        if (bound) unbindService(connection);
        super.onDestroy();
    }
}
