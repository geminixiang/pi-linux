package dev.geminixiang.pilinux.embedtest;

import android.app.Service;
import android.content.Intent;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.Message;
import android.os.Messenger;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.os.RemoteException;
import android.os.SystemClock;
import android.util.Log;
import dev.geminixiang.pimobile.linux.Native;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.Inet6Address;
import java.net.InetAddress;
import java.nio.charset.StandardCharsets;

/**
 * The :linux side, shaped as pi-mobile's LinuxService: a bound service whose one
 * control thread runs open, spawn and close, a waiter thread per session blocked in
 * waitFor, and a drain thread per session for pi-env's stderr. Zero grace: the
 * instance closes when its session's pi-env exits.
 */
public final class LinuxHost extends Service {
    static final int OPEN = 1, OPENED = 2, CLOSE = 3, CLOSED = 4;
    static final String TAG = "pi-linux-embed";
    private HandlerThread thread;
    private Handler control;
    private Messenger messenger;
    private long instance;
    private int session;

    @Override public void onCreate() {
        thread = new HandlerThread("linux-control");
        thread.start();
        control = new Handler(thread.getLooper(), this::receive);
        messenger = new Messenger(control);
    }

    @Override public IBinder onBind(Intent intent) { return messenger.getBinder(); }

    @Override public void onDestroy() {
        control.post(this::closeInstance);
        thread.quitSafely();
    }

    private boolean receive(Message message) {
        Bundle data = message.getData();
        if (message.what == OPEN) open(data, message.replyTo);
        else if (message.what == CLOSE) closeInstance();
        else return false;
        return true;
    }

    private void open(Bundle request, Messenger client) {
        Bundle reply = new Bundle();
        reply.putInt("pid", Process.myPid());
        long start = SystemClock.elapsedRealtimeNanos();
        try (ParcelFileDescriptor in = request.getParcelable("stdin", ParcelFileDescriptor.class);
             ParcelFileDescriptor out = request.getParcelable("stdout", ParcelFileDescriptor.class)) {
            if (instance != 0) throw new IOException("a session is already open");
            String[] dns = dns();
            File store = new File(getFilesDir(), "linux/store");
            if (!store.getParentFile().isDirectory() && !store.getParentFile().mkdirs()) throw new IOException("mkdir linux");
            long[] opened = Native.open(store.getPath(), getAssets(),
                    "pi-linux", "public/pi-env/linux-arm64.bin.gzip", 0, dns, -1);
            instance = opened[0];
            reply.putLong("installed", opened[1]);
            reply.putLong("install_ns", opened[2]);
            reply.putLong("native_open_ns", opened[3]);
            reply.putLong("open_ns", SystemClock.elapsedRealtimeNanos() - start);
            reply.putInt("dns", dns.length);
            ParcelFileDescriptor[] err = ParcelFileDescriptor.createPipe();
            long spawnStart = SystemClock.elapsedRealtimeNanos();
            long proc;
            try {
                proc = Native.spawn(instance, new String[] {"/usr/local/bin/pi-env", "serve", "--token",
                        request.getString("token")}, null, "/", in.getFd(), out.getFd(), err[1].getFd());
            } finally {
                err[1].close();
            }
            reply.putLong("spawn_ns", SystemClock.elapsedRealtimeNanos() - spawnStart);
            int id = ++session;
            reply.putInt("session", id);
            drain(err[0], id);
            long owner = instance;
            new Thread(() -> waitExit(proc, owner, id, client), "linux-wait-" + id).start();
        } catch (IOException | RuntimeException e) {
            reply.putString("error", e.toString());
            closeInstance();
        }
        send(client, OPENED, reply);
    }

    // Blocks only this thread; close from the control thread ends the wait.
    private void waitExit(long proc, long owner, int id, Messenger client) {
        Bundle reply = new Bundle();
        reply.putInt("session", id);
        try {
            reply.putInt("status", Native.waitFor(proc, -1));
        } catch (IOException e) {
            reply.putString("error", e.toString());
        }
        long exited = SystemClock.elapsedRealtimeNanos();
        Native.release(proc);
        control.post(() -> {
            if (instance == owner) closeInstance();
            reply.putLong("close_after_exit_ns", SystemClock.elapsedRealtimeNanos() - exited);
            send(client, CLOSED, reply);
        });
    }

    private void closeInstance() {
        if (instance == 0) return;
        long start = SystemClock.elapsedRealtimeNanos();
        int rc = Native.close(instance);
        instance = 0;
        Log.i(TAG, "close rc=" + rc + " in " + (SystemClock.elapsedRealtimeNanos() - start) / 1000 + " us"
                + (rc == 0 ? "" : ": " + Native.lastError()));
    }

    // stderr is diagnostics only: logged, never mixed into the framed stdout.
    private static void drain(ParcelFileDescriptor fd, int id) {
        new Thread(() -> {
            try (InputStream in = new FileInputStream(fd.getFileDescriptor()); fd) {
                byte[] buf = new byte[4096];
                for (int n; (n = in.read(buf)) > 0;) {
                    Log.i(TAG, "pi-env[" + id + "] " + new String(buf, 0, n, StandardCharsets.UTF_8).stripTrailing());
                }
            } catch (IOException e) {
                Log.w(TAG, "stderr drain", e);
            }
        }, "linux-stderr-" + id).start();
    }

    private String[] dns() {
        ConnectivityManager manager = getSystemService(ConnectivityManager.class);
        LinkProperties link = manager.getLinkProperties(manager.getActiveNetwork());
        if (link == null) return new String[0];
        return link.getDnsServers().stream().map(LinuxHost::numeric).toArray(String[]::new);
    }

    private static String numeric(InetAddress address) {
        String host = address.getHostAddress().split("%", 2)[0];
        return address instanceof Inet6Address v6 && v6.getScopeId() > 0 ? host + "%" + v6.getScopeId() : host;
    }

    private static void send(Messenger client, int what, Bundle data) {
        Message message = Message.obtain(null, what);
        message.setData(data);
        try {
            client.send(message);
        } catch (RemoteException e) {
            Log.w(TAG, "client gone", e);
        }
    }
}
