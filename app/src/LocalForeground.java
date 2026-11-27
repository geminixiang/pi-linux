package dev.geminixiang.pilinux.test;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.IBinder;

public class LocalForeground extends Service {
    private static final String CHANNEL = "pi-linux-test";

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        NotificationManager manager = getSystemService(NotificationManager.class);
        NotificationChannel channel = new NotificationChannel(CHANNEL, "Linux test command",
                NotificationManager.IMPORTANCE_LOW);
        channel.setSound(null, null);
        channel.enableVibration(false);
        manager.createNotificationChannel(channel);
        Notification notice = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_menu_info_details)
                .setContentTitle("pi-linux test command running")
                .setOnlyAlertOnce(true)
                .setOngoing(true)
                .build();
        startForeground(1, notice, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        if (intent != null && intent.getBooleanExtra("host_owned_background", false)) {
            Runnable done = running();
            if (!BackgroundRun.start(this, intent, () -> { done.run(); stopSelf(startId); })) { done.run(); stopSelf(startId); }
        } else if (intent != null && intent.hasExtra("id")) {
            Runnable done = running();
            if (!Runner.get(this).start(intent, null, rc -> { done.run(); stopSelf(startId); })) { done.run(); stopSelf(startId); }
        }
        return START_NOT_STICKY;
    }

    /** A command starts in this service; the returned callback runs once when it ends. */
    protected Runnable running() { return () -> {}; }

    @Override public IBinder onBind(Intent intent) { return null; }
}
