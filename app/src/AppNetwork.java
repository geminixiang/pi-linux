package dev.geminixiang.pilinux.test;

import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import java.io.IOException;
import java.net.Inet6Address;
import java.net.InetAddress;

final class AppNetwork {
    static String[] dns(Context context) throws IOException {
        ConnectivityManager manager = context.getSystemService(ConnectivityManager.class);
        LinkProperties link = manager.getLinkProperties(manager.getActiveNetwork());
        if (link == null || link.getDnsServers().isEmpty()) throw new IOException("no active-link DNS servers");
        return link.getDnsServers().stream().map(AppNetwork::numeric).toArray(String[]::new);
    }

    private static String numeric(InetAddress address) {
        String host = address.getHostAddress();
        if (address instanceof Inet6Address v6 && v6.getScopeId() > 0) {
            return host.split("%", 2)[0] + "%" + v6.getScopeId();
        }
        return host;
    }
}
