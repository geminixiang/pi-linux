package dev.geminixiang.pilinux.test;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

public final class HeadlessReceiver extends BroadcastReceiver {
    @Override public void onReceive(Context context, Intent intent) {
        if (intent.getBooleanExtra("record_main_pid", false)) {
            setResultData(Integer.toString(android.os.Process.myPid()));
            return;
        }
        Runner runner = Runner.get(context);
        if (intent.getBooleanExtra("foreground", false)) {
            // The shell has already started the remote FGS. A broadcast cannot
            // stay pending for a ten-minute job or keep the client foreground.
            runner.start(intent, null, null);
        } else {
            PendingResult pending = goAsync();
            if (!runner.start(intent, pending::finish, null)) pending.finish();
        }
    }
}
