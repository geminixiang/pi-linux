// Direct socket checks in the Android sandbox, separate from guest syscall emulation.
#include <errno.h>
#include <jni.h>
#include <linux/rtnetlink.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <stdio.h>
#include <sys/socket.h>
#include <unistd.h>

static int result(int log, const char *op, int rc) {
    int error = rc < 0 ? errno : 0;
    dprintf(log, "%s rc=%d errno=%d\n", op, rc, error);
    return rc;
}

static void probe_dns(int log, const char *host) {
    // One A query for the exact domain used by the Step 6 workload.
    static const unsigned char query[] = {
        0x50, 0x4c, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0,
        6, 'd','l','-','c','d','n', 11, 'a','l','p','i','n','e','l','i','n','u','x',
        3, 'o','r','g', 0, 0, 1, 0, 1,
    };
    const struct addrinfo hints = {.ai_socktype = SOCK_DGRAM, .ai_flags = AI_NUMERICHOST | AI_NUMERICSERV};
    struct addrinfo *addr = NULL;
    int rc = getaddrinfo(host, "53", &hints, &addr);
    dprintf(log, "DNS %s numeric-address rc=%d\n", host, rc);
    if (rc) return;
    int fd = result(log, "UDP DNS socket", socket(addr->ai_family, addr->ai_socktype | SOCK_CLOEXEC, 0));
    if (fd >= 0) {
        if (!result(log, "UDP DNS connect", connect(fd, addr->ai_addr, addr->ai_addrlen)) &&
            result(log, "UDP DNS send", (int)send(fd, query, sizeof query, 0)) == sizeof query) {
            struct pollfd p = {.fd = fd, .events = POLLIN};
            if (result(log, "UDP DNS poll", poll(&p, 1, 3000)) > 0) {
                unsigned char reply[4096];
                int n = result(log, "UDP DNS recv", (int)recv(fd, reply, sizeof reply, 0));
                if (n >= 12 && reply[0] == query[0] && reply[1] == query[1]) {
                    dprintf(log, "UDP DNS answer qr=%u tc=%u rcode=%u answers=%u\n",
                            reply[2] >> 7, (reply[2] >> 1) & 1, reply[3] & 15, reply[6] * 256u + reply[7]);
                }
            }
        }
        close(fd);
    }
    freeaddrinfo(addr);
}

static void probe_options(int log, int family) {
    dprintf(log, "TCP family=%d\n", family);
    int fd = result(log, "TCP nonblocking socket", socket(family, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0));
    if (fd < 0) return;
    int one = 1, error = -1;
    socklen_t len = sizeof error;
    result(log, "getsockopt SO_ERROR", getsockopt(fd, SOL_SOCKET, SO_ERROR, &error, &len));
    struct sockaddr_storage addr;
    len = sizeof addr;
    result(log, "getsockname", getsockname(fd, (struct sockaddr *)&addr, &len));
    result(log, "setsockopt SO_KEEPALIVE", setsockopt(fd, SOL_SOCKET, SO_KEEPALIVE, &one, sizeof one));
    const struct { int opt; const char *name; } opts[] = {
        {TCP_NODELAY, "TCP_NODELAY"}, {TCP_CORK, "TCP_CORK"}, {TCP_KEEPIDLE, "TCP_KEEPIDLE"},
        {TCP_KEEPINTVL, "TCP_KEEPINTVL"}, {TCP_KEEPCNT, "TCP_KEEPCNT"},
    };
    for (unsigned i = 0; i < sizeof opts / sizeof *opts; i++) {
        result(log, opts[i].name, setsockopt(fd, IPPROTO_TCP, opts[i].opt, &one, sizeof one));
    }
    close(fd);
}

static void probe_netlink(int log) {
    int fd = result(log, "NETLINK_ROUTE socket", socket(AF_NETLINK, SOCK_RAW | SOCK_CLOEXEC, NETLINK_ROUTE));
    if (fd < 0) return;
    const struct sockaddr_nl local = {.nl_family = AF_NETLINK};
    const struct { struct nlmsghdr n; struct ifinfomsg i; } request = {
        .n = {.nlmsg_len = sizeof request, .nlmsg_type = RTM_GETLINK, .nlmsg_flags = NLM_F_REQUEST | NLM_F_DUMP},
        .i = {.ifi_family = AF_UNSPEC},
    };
    if (!result(log, "NETLINK_ROUTE bind", bind(fd, (const struct sockaddr *)&local, sizeof local)) &&
        result(log, "RTM_GETLINK sendto", (int)sendto(fd, &request, sizeof request, 0,
                (const struct sockaddr *)&local, sizeof local)) >= 0) {
        struct pollfd p = {.fd = fd, .events = POLLIN};
        if (result(log, "RTM_GETLINK poll", poll(&p, 1, 3000)) > 0) {
            union { struct nlmsghdr hdr; char bytes[8192]; } response;
            int n = result(log, "RTM_GETLINK recv", (int)recv(fd, response.bytes, sizeof response.bytes, 0));
            if (n >= (int)sizeof response.hdr) {
                dprintf(log, "RTM_GETLINK response type=%d\n", response.hdr.nlmsg_type);
                if (response.hdr.nlmsg_type == NLMSG_ERROR && n >= (int)NLMSG_LENGTH(sizeof(struct nlmsgerr))) {
                    dprintf(log, "RTM_GETLINK response error=%d\n", ((struct nlmsgerr *)NLMSG_DATA(&response.hdr))->error);
                }
            }
        }
    }
    close(fd);
}

JNIEXPORT jint JNICALL Java_dev_geminixiang_pilinux_test_Guest_00024Native_networkProbe(
        JNIEnv *env, jclass cls, jobjectArray servers, jint log) {
    (void)cls;
    for (jsize i = 0, n = (*env)->GetArrayLength(env, servers); i < n; i++) {
        jstring server = (*env)->GetObjectArrayElement(env, servers, i);
        const char *value = (*env)->GetStringUTFChars(env, server, NULL);
        if (!value) return -EINVAL;
        probe_dns(log, value);
        (*env)->ReleaseStringUTFChars(env, server, value);
        (*env)->DeleteLocalRef(env, server);
    }
    probe_options(log, AF_INET);
    probe_options(log, AF_INET6);
    probe_netlink(log);
    return 0;
}
