package dev.geminixiang.pilinux.test;

import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Message;
import android.os.Messenger;
import android.os.PowerManager;
import android.os.RemoteException;
import android.util.Log;

public final class LinuxService extends LocalForeground {
    static final int REQUEST = 1;
    static final int RESULT = 2;
    private final Messenger incoming = new Messenger(new Handler(Looper.getMainLooper(), this::receive));
    // docs/design.md §7 (decision D2): :linux holds its own partial wake lock while
    // a command runs; the screen-off S24 runs slept without it. Held while at
    // least one command runs; the timeout only bounds a lost release.
    private PowerManager.WakeLock awake;
    private int commands;

    @Override protected Runnable running() {
        synchronized (this) {
            if (awake == null) {
                awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "pi-linux:linux");
                awake.setReferenceCounted(false);
            }
            if (commands++ == 0) awake.acquire(4 * 60 * 60 * 1000L);
        }
        boolean[] ended = {false};
        return () -> {
            synchronized (this) {
                if (ended[0]) return;
                ended[0] = true;
                if (--commands == 0 && awake.isHeld()) awake.release();
            }
        };
    }

    @Override public IBinder onBind(Intent intent) { return incoming.getBinder(); }

    private boolean receive(Message message) {
        if (message.what != REQUEST || message.replyTo == null) return false;
        Bundle request = message.getData();
        Messenger destination = message.replyTo;
        Runnable done = running();
        Guest.WORKER.execute(() -> {
            Message result = Message.obtain(null, RESULT);
            result.setData(Guest.execute(getApplicationContext(), request));
            try {
                destination.send(result);
            } catch (RemoteException e) {
                Log.w("pi-linux-test", "UI disappeared before receiving exit status", e);
            } finally {
                done.run();
                if (request.getBoolean("foreground")) stopSelf();
            }
        });
        return true;
    }
}
