#include "cpu.h"
#include <errno.h>

#if defined(__ANDROID__)
#include <pthread.h>
#include <signal.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <ucontext.h>
#include <unistd.h>

// Numeric TID plus a lock-free publication avoids dynamic TLS resolution in
// the handler. Each slot's payload is read only by its owning thread.
typedef struct {
    uintptr_t lo, hi;
    volatile uintptr_t frame;
    volatile sig_atomic_t signal;
} Guard;
static struct { _Atomic int tid; Guard *guard; } slots[1024];
_Static_assert(ATOMIC_INT_LOCK_FREE == 2, "signal-safe slot table needs lock-free atomics");
static const int signals[] = {SIGSEGV, SIGBUS, SIGILL, SIGTRAP};
static struct sigaction previous[sizeof(signals) / sizeof(*signals)];
static pthread_once_t once = PTHREAD_ONCE_INIT;
static int install_error;
extern const char __start_xlatrun[], __stop_xlatrun[];
extern void xl_guard_resume(void);

static void forward(int sig, siginfo_t *info, void *context) {
    unsigned i = 0;
    while (signals[i] != sig) i++;
    const struct sigaction *old = &previous[i];
    if (old->sa_handler == SIG_IGN && info->si_code <= 0) return;
    if (old->sa_handler != SIG_DFL && old->sa_handler != SIG_IGN) {
        if (old->sa_flags & SA_SIGINFO) old->sa_sigaction(sig, info, context);
        else old->sa_handler(sig);
        return;
    }
    // A default fatal delivery must still get its ordinary process semantics.
    struct sigaction dfl = {.sa_handler = SIG_DFL};
    sigemptyset(&dfl.sa_mask);
    sigaction(sig, &dfl, NULL);
    raise(sig);
}

static void fault(int sig, siginfo_t *info, void *raw) {
    ucontext_t *context = raw;
    uintptr_t pc = context->uc_mcontext.pc;
    int tid = (int)syscall(SYS_gettid);
    if (info->si_code > 0) {
        for (unsigned i = 0; i < sizeof(slots) / sizeof(*slots); i++) {
            if (atomic_load_explicit(&slots[i].tid, memory_order_relaxed) != tid) continue;
            Guard *g = slots[i].guard;
            if (g && g->frame && ((pc >= g->lo && pc < g->hi) ||
                (pc >= (uintptr_t)__start_xlatrun && pc < (uintptr_t)__stop_xlatrun))) {
                g->signal = sig;
                context->uc_mcontext.sp = g->frame;
                context->uc_mcontext.pc = (uintptr_t)xl_guard_resume;
                return;
            }
            break;
        }
    }
    forward(sig, info, raw);
}

static void install(void) {
    struct sigaction sa = {.sa_sigaction = fault, .sa_flags = SA_ONSTACK | SA_SIGINFO};
    sigemptyset(&sa.sa_mask);
    for (unsigned i = 0; i < sizeof(signals)/sizeof(*signals); i++) sigaddset(&sa.sa_mask, signals[i]);
    for (unsigned i = 0; i < sizeof(signals)/sizeof(*signals); i++) {
        if (!sigaction(signals[i], NULL, &previous[i]) && !sigaction(signals[i], &sa, NULL)) continue;
        install_error = errno;
        while (i) { i--; sigaction(signals[i], &previous[i], NULL); }
        break;
    }
}

int xl_guard_init(void) {
    // One process-level chain, retained for the lifetime of the loaded library.
    int e = pthread_once(&once, install);
    return e ? e : install_error;
}

int xl_guard_enter(Cpu *cpu, const void *code, const void *arena, size_t len, int *detail, bool synchronize) {
    stack_t current;
    if (sigaltstack(NULL, &current)) { *detail = errno; return XL_HOST_ERROR; }
    stack_t stack = {.ss_size = 64 * 1024};
    if (current.ss_flags & SS_DISABLE) {
        stack.ss_sp = mmap(NULL, stack.ss_size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (stack.ss_sp == MAP_FAILED) { *detail = errno; return XL_HOST_ERROR; }
        if (sigaltstack(&stack, NULL)) {
            *detail = errno;
            munmap(stack.ss_sp, stack.ss_size);
            return XL_HOST_ERROR;
        }
    }
    unsigned i = 0;
    int tid = (int)syscall(SYS_gettid);
    int result = XL_HOST_ERROR;
    for (; i < sizeof(slots) / sizeof(*slots); i++) {
        int empty = 0;
        if (atomic_compare_exchange_strong_explicit(&slots[i].tid, &empty, tid,
                memory_order_acquire, memory_order_relaxed)) break;
    }
    if (i == sizeof(slots) / sizeof(*slots)) *detail = ENOSPC;
    else {
        Guard g = {.lo = (uintptr_t)arena, .hi = (uintptr_t)arena + len};
        slots[i].guard = &g;
        atomic_signal_fence(memory_order_seq_cst);
        result = xl_enter(cpu, code, &g.frame, synchronize);
        atomic_signal_fence(memory_order_seq_cst);
        slots[i].guard = NULL;
        atomic_store_explicit(&slots[i].tid, 0, memory_order_release);
        if (result == XL_GUARD_FAULT) *detail = g.signal;
    }
    if (stack.ss_sp && !sigaltstack(&current, NULL)) munmap(stack.ss_sp, stack.ss_size);
    return result;
}
#else
int xl_guard_init(void) { return ENOTSUP; }
int xl_guard_enter(Cpu *cpu, const void *code, const void *arena, size_t len, int *detail, bool synchronize) {
    (void)cpu; (void)code; (void)arena; (void)len; (void)synchronize;
    *detail = ENOTSUP;
    return XL_HOST_ERROR;
}
#endif
