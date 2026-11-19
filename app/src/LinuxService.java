package dev.geminixiang.pilinux.test;

import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Message;
import android.os.Messenger;
import android.os.RemoteException;
import android.util.Log;

public final class LinuxService extends LocalForeground {
    static final int REQUEST = 1;
    static final int RESULT = 2;
    private final Messenger incoming = new Messenger(new Handler(Looper.getMainLooper(), this::receive));

    @Override public IBinder onBind(Intent intent) { return incoming.getBinder(); }

    private boolean receive(Message message) {
        if (message.what != REQUEST || message.replyTo == null) return false;
        Bundle request = message.getData();
        Messenger destination = message.replyTo;
        Guest.WORKER.execute(() -> {
            Message result = Message.obtain(null, RESULT);
            result.setData(Guest.execute(getApplicationContext(), request));
            try {
                destination.send(result);
            } catch (RemoteException e) {
                Log.w("pi-linux-test", "UI disappeared before receiving exit status", e);
            } finally {
                if (request.getBoolean("foreground")) stopSelf();
            }
        });
        return true;
    }
}
