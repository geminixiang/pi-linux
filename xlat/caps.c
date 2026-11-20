#include "include/xlat.h"
#include <pthread.h>
#ifdef __APPLE__
#include <sys/sysctl.h>
#else
#include <sys/auxv.h>
#endif

static pthread_once_t caps_once = PTHREAD_ONCE_INIT;
static uint64_t caps;

static void detect_caps(void) {
#ifdef __APPLE__
    static const struct { const char *name; uint64_t bit; } features[] = {
        {"hw.optional.arm.FEAT_AES", XL_HWCAP_AES},
        {"hw.optional.arm.FEAT_PMULL", XL_HWCAP_PMULL},
        {"hw.optional.arm.FEAT_SHA1", XL_HWCAP_SHA1},
        {"hw.optional.arm.FEAT_SHA256", XL_HWCAP_SHA2},
        {"hw.optional.arm.FEAT_SHA512", XL_HWCAP_SHA512},
        {"hw.optional.arm.FEAT_CRC32", XL_HWCAP_CRC32},
        {"hw.optional.arm.FEAT_LSE", XL_HWCAP_ATOMICS},
    };
    caps = XL_HWCAP_BASE;
    for (size_t i = 0; i < sizeof features / sizeof *features; i++) {
        int present = 0;
        size_t len = sizeof present;
        if (!sysctlbyname(features[i].name, &present, &len, NULL, 0) && len == sizeof present && present)
            caps |= features[i].bit;
    }
#else
    caps = getauxval(AT_HWCAP);
#endif
}

uint64_t xl_host_hwcap(void) {
    pthread_once(&caps_once, detect_caps);
    return caps;
}

uint64_t xl_guest_hwcap(void) {
    // Only the Mac has run the Step 6 native-vs-translated T1 gate. On
    // Android hardware detection allows the oracle to run without opting
    // untested extensions into the Linux auxiliary vector yet.
#ifdef __APPLE__
    return xl_host_hwcap() & (XL_HWCAP_BASE | XL_HWCAP_AES | XL_HWCAP_PMULL |
        XL_HWCAP_SHA1 | XL_HWCAP_SHA2 | XL_HWCAP_SHA512 | XL_HWCAP_CRC32 | XL_HWCAP_ATOMICS);
#else
    return XL_HWCAP_BASE;
#endif
}

uint64_t xl_class_hwcap(int cls) {
    switch (cls) {
    case XL_AES: return XL_HWCAP_AES;
    case XL_PMULL: return XL_HWCAP_PMULL;
    case XL_SHA1: return XL_HWCAP_SHA1;
    case XL_SHA2: return XL_HWCAP_SHA2;
    case XL_SHA512: return XL_HWCAP_SHA512;
    case XL_CRC32: return XL_HWCAP_CRC32;
    case XL_LSE: return XL_HWCAP_ATOMICS;
    default: return 0;
    }
}
