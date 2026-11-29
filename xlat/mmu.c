#include "cpu.h"

/* Build this file with -mgeneral-regs-only. No unresolved libc calls on the
 * helper path: guest vector state is still resident in host registers. */
#ifdef __ANDROID__
#define RUN __attribute__((section("xlatrun")))
#else
#define RUN
#endif

static RUN bool in_pool(const Cpu *cpu, uintptr_t frame) {
    return frame && !(frame & 4095) && frame >= cpu->pool &&
           cpu->pool_bytes >= GUEST_PAGE_SIZE && frame - cpu->pool <= cpu->pool_bytes - GUEST_PAGE_SIZE;
}

static RUN uint64_t *pte(const Cpu *cpu, uint64_t va) {
    if (!in_pool(cpu, (uintptr_t)cpu->root) || va >= VA_LIMIT) return NULL;
    const uint64_t *l1 = (const void *)__atomic_load_n(cpu->root + ((va >> 30) & 511), __ATOMIC_ACQUIRE);
    if (!in_pool(cpu, (uintptr_t)l1)) return NULL;
    uint64_t *l2 = (void *)__atomic_load_n(l1 + ((va >> 21) & 511), __ATOMIC_ACQUIRE);
    if (!in_pool(cpu, (uintptr_t)l2)) return NULL;
    return l2 + ((va >> 12) & 511);
}

static RUN uint8_t *fault(Cpu *cpu, uint64_t va, unsigned perm) {
    cpu->guest.fault_addr = va;
    cpu->guest.fault_access = perm;
    return NULL;
}

static RUN uint8_t *resolve(Cpu *cpu, uint64_t va, unsigned perm) {
    uint64_t *slot = pte(cpu, va);
    uint64_t entry = slot ? __atomic_load_n(slot, __ATOMIC_ACQUIRE) : 0;
    uintptr_t frame = entry & GUEST_PAGE_MASK;
    if (!(entry & perm) || !in_pool(cpu, frame)) return fault(cpu, va, perm);
    uint64_t page = va & GUEST_PAGE_MASK;
    unsigned i = xl_tlb_index(va);
    // The inline check finds an access in the slot of its first byte and
    // compares the page of its last byte, so a slot must never hold the page
    // after the one whose slot it is: an access that crosses into that page
    // would hit and use its addend for the bytes before it. Such pages
    // (where a page and its lower neighbour share a slot, 2 in 2^(2 * TLB_BITS))
    // are not cached; their accesses always come here.
    if (xl_tlb_index(page - GUEST_PAGE_SIZE) == i) return (uint8_t *)(frame + (va & 4095));
    TlbHalf read = {entry & XL_READ ? page : XL_TLB_INVALID, frame - page};
    TlbHalf write = {entry & XL_WRITE ? page : XL_TLB_INVALID, frame - page};
    cpu->tlb[i] = (TlbEntry){read, write};
    return (uint8_t *)(frame + (va & 4095));
}

uint8_t *xl_code_page(Cpu *cpu, uint64_t va, enum XlExit *reason) {
    *reason = XL_FAULT;
    if (va & 3) return fault(cpu, va, XL_EXEC | XL_ALIGN);
    uint64_t *slot = pte(cpu, va);
    uint64_t entry = slot ? __atomic_load_n(slot, __ATOMIC_ACQUIRE) : 0;
    for (;;) {
        uintptr_t frame = entry & GUEST_PAGE_MASK;
        if (!(entry & XL_EXEC) || !in_pool(cpu, frame)) return fault(cpu, va, XL_EXEC);
        if (entry & XL_WRITE) {
            *reason = XL_CODE_WRITABLE;
            return fault(cpu, va, XL_EXEC);
        }
        // A write fault can add W after our read. Re-evaluate permissions
        // rather than publishing CODE for a page we no longer own as RX.
        if ((entry & 8) || __atomic_compare_exchange_n(slot, &entry, entry | 8, false,
                __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) return (uint8_t *)(frame + (va & 4095));
    }
}

// For one unpublished instruction: W is allowed and CODE is not claimed.
uint8_t *xl_step_page(Cpu *cpu, uint64_t va) {
    if (va & 3) return fault(cpu, va, XL_EXEC | XL_ALIGN);
    uint64_t *slot = pte(cpu, va);
    uint64_t entry = slot ? __atomic_load_n(slot, __ATOMIC_ACQUIRE) : 0;
    uintptr_t frame = entry & GUEST_PAGE_MASK;
    if (!(entry & XL_EXEC) || !in_pool(cpu, frame)) return fault(cpu, va, XL_EXEC);
    return (uint8_t *)(frame + (va & 4095));
}

static RUN void copy(uint8_t *dst, const uint8_t *src, unsigned len) {
    /* Keep this byte loop out of clang's memcpy idiom recognition. */
    for (unsigned i = 0; i < len; i++) ((volatile uint8_t *)dst)[i] = src[i];
}

/* Zero signals a fault. STXR returns status + 1; ordinary accesses return a
 * translated pointer. The split-store commit cannot fail. */
static RUN uint64_t access(Cpu *, uint64_t, uint32_t, uint64_t);
RUN uint64_t xl_mmu_access(Cpu *cpu, uint64_t va, uint32_t op, uint64_t desired) {
    if (!cpu->counting) return access(cpu, va, op, desired);
    unsigned bytes = op & 255, kind = !op ? MMU_SPLIT_COMMIT : op & MM_ALIGNED ? MMU_ATOMIC :
        bytes > GUEST_PAGE_SIZE - (va & 4095) ? MMU_SPLIT : MMU_REFILL;
    cpu->mmu_counts[kind]++;
    if (op & MM_STXR) cpu->mmu_counts[MMU_STXR]++;
    uint64_t result = access(cpu, va, op, desired);
    if (!result) cpu->mmu_counts[MMU_FAULT]++;
    return result;
}

static RUN uint64_t access(Cpu *cpu, uint64_t va, uint32_t op, uint64_t desired) {
    if (!op) {
        copy(cpu->split_lo, cpu->bounce, cpu->split_first);
        copy(cpu->split_hi, cpu->bounce + cpu->split_first, cpu->split_bytes - cpu->split_first);
        return 1;
    }
    unsigned bytes = op & 255, perm = (op >> 8) & 7;
    if ((op & MM_ALIGNED) && (va & (bytes - 1))) {
        fault(cpu, va, perm | XL_ALIGN);
        return 0;
    }
    uint8_t *lo = resolve(cpu, va, perm);
    if (!lo) return 0;
    if (op & MM_STXR) {
        bool matches = cpu->mon_size == bytes && cpu->mon_addr == va;
        cpu->mon_size = 0;
        return matches ? 1 + xl_cas(lo, cpu->mon_value, desired, bytes) : 2;
    }
    unsigned first = GUEST_PAGE_SIZE - (va & 4095);
    if (bytes <= first) return (uintptr_t)lo;
    uint8_t *hi = resolve(cpu, va + first, perm);
    if (!hi) return 0;
    if (perm == XL_READ) {
        copy(cpu->bounce, lo, first);
        copy(cpu->bounce + first, hi, bytes - first);
    } else {
        cpu->split_lo = lo;
        cpu->split_hi = hi;
        cpu->split_bytes = bytes;
        cpu->split_first = first;
    }
    return (uintptr_t)cpu->bounce;
}
