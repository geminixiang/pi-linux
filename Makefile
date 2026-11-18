NDK ?= $(HOME)/Library/Android/sdk/ndk/30.0.16248370
TOOLCHAIN := $(firstword $(wildcard $(NDK)/toolchains/llvm/prebuilt/*))/bin
CLANG := $(TOOLCHAIN)/clang
WARN := -Wall -Wextra -Werror
PROBE_FLAGS := --target=aarch64-linux-android26 -O2 -std=c11 $(WARN)
GUEST_FLAGS := --target=aarch64-linux-gnu -O2 -ffreestanding -nostdlib -static \
               -fuse-ld=lld -fno-pic -mgeneral-regs-only $(WARN)
BENCHES := arith sieve copy chase hash qsort

.PHONY: all bench clean
all: build/probe bench
bench: $(BENCHES:%=build/%)

PROBE_SRC := probe/main.c probe/address.c probe/translate.c probe/entry.S

build/probe: $(PROBE_SRC) probe/cpu.h | build
	$(CLANG) $(PROBE_FLAGS) -D_GNU_SOURCE $(PROBE_SRC) -o $@

# Apple Silicon: exercise the same translator locally, never time this binary.
build/probe-mac: $(PROBE_SRC) probe/cpu.h | build
	$(CC) -arch arm64 -O2 -std=c11 $(WARN) -D_DARWIN_C_SOURCE $(PROBE_SRC) -o $@

build/%: bench/%.c bench/common.h bench/start.S bench/checksum.c | build
	$(CLANG) $(GUEST_FLAGS) bench/start.S bench/checksum.c $< -o $@

EDGE_CASES := ok BAD_WRITE BAD_EXEC BAD_SPLIT BAD_INSN TLB_COLLISION
EDGES := $(EDGE_CASES:%=build/edge-%)

build/edge-%: tests/guest.S tests/guest.ld | build
	$(CLANG) $(GUEST_FLAGS) -D$* -Wl,-T,tests/guest.ld,-z,max-page-size=4096 $< -o $@

.PHONY: check check-local
check: check-local build/decode-check
	./build/decode-check

build/decode-check: tests/decode.c xlat/decode.c xlat/decode.h xlat/fp-leaves.inc xlat/include/xlat.h | build
	$(CC) -O2 -std=c11 $(WARN) -Ixlat/include tests/decode.c xlat/decode.c -o $@

check-local: build/probe-mac $(EDGES)
	bash tests/check.sh ./build/probe-mac

build:
	mkdir -p $@

clean:
	rm -rf build
