package dev.geminixiang.pilinux.embedtest;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.Message;
import android.os.Messenger;
import android.os.ParcelFileDescriptor;
import android.os.SystemClock;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import org.json.JSONObject;

/**
 * The main-process side, as pi-mobile's LinuxPlugin will be: bind :linux, open a
 * session over pipes, speak pi-env's protocol (hello, exec), close. Run with
 *   am instrument -w -e warm N dev.geminixiang.pilinux.embedtest/.Measure
 * Times: cold = bindService to hello result in a fresh :linux; warm = open request
 * to hello result with :linux bound and no instance.
 */
public final class Measure extends Instrumentation {
    private Bundle arguments;
    private final Bundle results = new Bundle();
    private final LinkedBlockingQueue<Message> replies = new LinkedBlockingQueue<>();
    private Messenger service, inbox;

    @Override public void onCreate(Bundle arguments) {
        this.arguments = arguments;
        start();
    }

    @Override public void onStart() {
        try {
            run();
            results.putString("result", "ok");
        } catch (Throwable e) {
            results.putString("result", "failed: " + e);
        }
        finish(Activity.RESULT_OK, results);
    }

    private void run() throws Exception {
        HandlerThread thread = new HandlerThread("replies");
        thread.start();
        inbox = new Messenger(new Handler(thread.getLooper(), m -> {
            replies.add(Message.obtain(m));
            return true;
        }));
        Context context = getTargetContext();
        LinkedBlockingQueue<IBinder> bound = new LinkedBlockingQueue<>();
        ServiceConnection connection = new ServiceConnection() {
            @Override public void onServiceConnected(ComponentName name, IBinder binder) { bound.add(binder); }
            @Override public void onServiceDisconnected(ComponentName name) {}
        };
        long start = SystemClock.elapsedRealtimeNanos();
        if (!context.bindService(new Intent(context, LinuxHost.class), connection,
                Context.BIND_AUTO_CREATE | Context.BIND_IMPORTANT)) {
            throw new IOException("bindService refused");
        }
        IBinder binder = bound.poll(30, TimeUnit.SECONDS);
        if (binder == null) throw new IOException("no binding");
        service = new Messenger(binder);
        long bind = SystemClock.elapsedRealtimeNanos() - start;
        try {
            Session first = open(start);
            results.putDouble("cold_bind_ms", ms(bind));
            results.putDouble("cold_total_ms", ms(first.helloAt - start));
            first.report("cold_");
            String apk = first.exec("apk --version");
            results.putString("exec_apk", apk);
            results.putString("hello", first.hello);
            first.endByEof("cold_");

            int warm = Integer.parseInt(arguments.getString("warm", "10"));
            List<Double> totals = new ArrayList<>();
            List<String> phases = new ArrayList<>();
            for (int i = 0; i < warm; i++) {
                long t = SystemClock.elapsedRealtimeNanos();
                Session s = open(t);
                totals.add(ms(s.helloAt - t));
                // service open / native open / spawn / hello after the open reply
                phases.add(ms(s.opened.getLong("open_ns")) + "/" + ms(s.opened.getLong("native_open_ns")) + "/"
                        + ms(s.opened.getLong("spawn_ns")) + "/" + ms(s.helloAt - s.openedAt));
                if (i == 0) s.report("warm0_");
                s.endByEof("warm" + i + "_");
            }
            results.putString("warm_ms", totals.toString());
            results.putString("warm_phases", phases.toString());
            totals.sort(null);
            if (!totals.isEmpty()) results.putDouble("warm_median_ms", totals.get(totals.size() / 2));

            // Control path: close while the waiter thread is blocked and pi-env is idle.
            Session s = open(SystemClock.elapsedRealtimeNanos());
            long t = SystemClock.elapsedRealtimeNanos();
            service.send(Message.obtain(null, LinuxHost.CLOSE));
            Bundle closed = expect(LinuxHost.CLOSED);
            results.putDouble("control_close_to_closed_ms", ms(SystemClock.elapsedRealtimeNanos() - t));
            results.putInt("control_close_status", closed.getInt("status", -1));
            s.stdoutEnded();
            results.putString("control_close_stdout", s.ended ? "eof" : "open");
            s.close();
            // Reopen after a forced close.
            Session again = open(SystemClock.elapsedRealtimeNanos());
            results.putString("reopen_exec", again.exec("cat /etc/alpine-release"));
            again.endByEof("reopen_");
        } finally {
            context.unbindService(connection);
            thread.quitSafely();
        }
    }

    private Bundle expect(int what) throws Exception {
        Message m = replies.poll(120, TimeUnit.SECONDS);
        if (m == null) throw new IOException("no reply " + what);
        Bundle data = m.getData();
        if (m.what != what) throw new IOException("reply " + m.what + " instead of " + what + ": " + data);
        String error = data.getString("error");
        if (error != null) throw new IOException(error);
        return data;
    }

    private Session open(long start) throws Exception {
        ParcelFileDescriptor[] stdin = ParcelFileDescriptor.createPipe(), stdout = ParcelFileDescriptor.createPipe();
        byte[] raw = new byte[16];
        new SecureRandom().nextBytes(raw);
        StringBuilder token = new StringBuilder();
        for (byte b : raw) token.append(String.format(Locale.ROOT, "%02x", b & 255));
        Message m = Message.obtain(null, LinuxHost.OPEN);
        Bundle data = new Bundle();
        data.putString("token", token.toString());
        data.putParcelable("stdin", stdin[0]);
        data.putParcelable("stdout", stdout[1]);
        m.setData(data);
        m.replyTo = inbox;
        service.send(m);
        stdin[0].close();
        stdout[1].close();
        Session s = new Session(stdin[1], stdout[0]);
        s.opened = expect(LinuxHost.OPENED);
        s.openedAt = SystemClock.elapsedRealtimeNanos();
        s.sync(token.toString());
        s.hello = s.request(new JSONObject().put("op", "hello").put("protocol", 1)).toString();
        s.helloAt = SystemClock.elapsedRealtimeNanos();
        s.start = start;
        return s;
    }

    private final class Session {
        final ParcelFileDescriptor writeEnd, readEnd;
        final DataOutputStream out;
        final DataInputStream in;
        Bundle opened;
        long start, openedAt, helloAt;
        String hello;
        boolean ended;
        int nextId = 1;

        Session(ParcelFileDescriptor writeEnd, ParcelFileDescriptor readEnd) {
            this.writeEnd = writeEnd;
            this.readEnd = readEnd;
            out = new DataOutputStream(new FileOutputStream(writeEnd.getFileDescriptor()));
            in = new DataInputStream(new FileInputStream(readEnd.getFileDescriptor()));
        }

        void sync(String token) throws IOException {
            byte[] want = ("PI-ENV " + token + "\n").getBytes(StandardCharsets.US_ASCII);
            int matched = 0;
            while (matched < want.length) {
                int b = in.read();
                if (b < 0) throw new IOException("pi-env ended before its sync line");
                matched = b == want[matched] ? matched + 1 : b == want[0] ? 1 : 0;
            }
        }

        JSONObject request(JSONObject json) throws Exception { return request(json, null); }

        JSONObject request(JSONObject json, StringBuilder output) throws Exception {
            int id = nextId++;
            byte[] body = json.toString().getBytes(StandardCharsets.UTF_8);
            out.writeInt(9 + body.length);
            out.writeByte(1);
            out.writeInt(id);
            out.writeInt(body.length);
            out.write(body);
            out.flush();
            for (;;) {
                int length = in.readInt(), type = in.readUnsignedByte(), frameId = in.readInt(), jsonLength = in.readInt();
                byte[] text = new byte[jsonLength], payload = new byte[length - 9 - jsonLength];
                in.readFully(text);
                in.readFully(payload);
                if (frameId != id) continue; // pings
                JSONObject reply = new JSONObject(new String(text, StandardCharsets.UTF_8));
                if (type == 4 && output != null) output.append(new String(payload, StandardCharsets.UTF_8));
                else if (type == 2) return reply;
                else if (type == 3) throw new IOException("pi-env error: " + reply);
            }
        }

        String exec(String command) throws Exception {
            StringBuilder output = new StringBuilder();
            JSONObject result = request(new JSONObject().put("op", "exec").put("command", command).put("cwd", "/")
                    .put("env", new JSONObject()).put("inheritEnv", true), output);
            return "exit " + result.optInt("exitCode", -1) + ": " + output.toString().trim();
        }

        void report(String prefix) {
            results.putInt(prefix + "linux_pid", opened.getInt("pid"));
            results.putLong(prefix + "installed", opened.getLong("installed"));
            results.putDouble(prefix + "install_ms", ms(opened.getLong("install_ns")));
            results.putDouble(prefix + "native_open_ms", ms(opened.getLong("native_open_ns")));
            results.putDouble(prefix + "service_open_ms", ms(opened.getLong("open_ns")));
            results.putDouble(prefix + "spawn_ms", ms(opened.getLong("spawn_ns")));
            results.putDouble(prefix + "open_reply_ms", ms(openedAt - start));
            results.putDouble(prefix + "hello_after_open_ms", ms(helloAt - openedAt));
            results.putInt(prefix + "dns_servers", opened.getInt("dns"));
        }

        // Session end as pi-mobile does it: stdin EOF; pi-env exits, :linux closes.
        void endByEof(String prefix) throws Exception {
            long t = SystemClock.elapsedRealtimeNanos();
            writeEnd.close();
            Bundle closed = expect(LinuxHost.CLOSED);
            results.putDouble(prefix + "eof_to_closed_ms", ms(SystemClock.elapsedRealtimeNanos() - t));
            results.putInt(prefix + "exit_status", closed.getInt("status", -1));
            readEnd.close();
        }

        void stdoutEnded() throws IOException {
            byte[] rest = new byte[65536];
            while (true) {
                int n = in.read(rest);
                if (n < 0) { ended = true; return; }
            }
        }

        void close() throws IOException {
            writeEnd.close();
            readEnd.close();
        }
    }

    private static double ms(long ns) { return Math.round(ns / 1e4) / 100.0; }
}
