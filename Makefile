NDK ?= $(HOME)/Library/Android/sdk/ndk/30.0.16248370
TOOLCHAIN := $(firstword $(wildcard $(NDK)/toolchains/llvm/prebuilt/*))/bin
CLANG := $(TOOLCHAIN)/clang
# Beyond -Wall -Wextra, one flag per mistake that costs here: a shadowed variable is a wrong
# register in an emitter; an undefined macro in #if is silently 0 (XL_TEST_HOOKS, __APPLE__);
# guest tasks run on 512 KiB stacks, so no VLAs; printf-style helpers get their formats
# checked; the code arena's executable view and guest frames are reached through qualified
# pointers; a decoder is switch upon switch, where a forgotten break accepts or emits the
# wrong encoding, so a fall-through is written out (__attribute__((fallthrough))).
# -Wconversion (with -Wsign-conversion) was tried on 2026-11-29: 191 warnings over the
# builds of xlat, probe and tests, none of them a bug, so it stays off.
WARN := -Wall -Wextra -Werror -Wshadow -Wundef -Wvla -Wformat=2 -Wstrict-prototypes \
        -Wpointer-arith -Wwrite-strings -Wcast-qual -Wnull-dereference -Wimplicit-fallthrough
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

# The Rust lint set is pinned in kernel/Cargo.toml ([lints]) and kernel/clippy.toml.
# Both hosts are linted: code behind cfg(target_os = "android") is seen by no Mac build.
CLIPPY = CARGO_TARGET_DIR="$(CURDIR)/build/cargo" cargo clippy --locked --manifest-path kernel/Cargo.toml --all-targets
# scripts/check-repo.py holds the checks for mistakes made here more than once.
.PHONY: lint
lint: build/linux-vdso.so.1
	python3 scripts/check-repo.py
	XLAT_LIB_DIR="$(CURDIR)/build/mac" $(CLIPPY) -- -D warnings
	XLAT_LIB_DIR="$(CURDIR)/build/android" $(CLIPPY) --target aarch64-linux-android -- -D warnings

# The guest fixtures that `check` builds and runs, one per line. Each is a freestanding static
# ELF from tests/NAME.c or tests/NAME.S (the pattern rules below), the same file natively and
# under pi-linux; its runs are lines of the check recipe, written $(call root,NAME,ARGS) or
# $(call store,NAME,ARGS...) where they are plain. Adding a fixture is two lines: its name
# here and its run. scripts/check-repo.py fails when the two disagree.
GUEST_FIXTURES := \
	vdso-counter \
	vdso-clock \
	hwcap-absent \
	write-stderr \
	step2b-process \
	step4-groups \
	step4-fork-code \
	step4-memfd \
	step5-threads \
	step5-notify \
	step5-thread-exec \
	step5-thread-code \
	step5-futex-keys \
	code-pages \
	fault-race \
	step6-network \
	nofile \
	sigsuspend \
	epoll-edge \
	sock-timeout \
	unix-socket \
	unix-rights \
	futex-shared-file \
	fifo \
	cpu-times \
	waitid \
	tcp-cork \
	udp-options \
	sendmsg \
	sock-info \
	sched-yield \
	prctl-privs \
	sigtimedwait \
	ioctl-unknown \
	msync \
	fchmodat2 \
	statfs-space \
	proc-mounts \
	statx \
	proc-times \
	read-full \
	step8-copyout \
	step8-shared-map \
	embed-read \
	embed-fake-tar
# Built by the same rules on demand, never by `check`: timings and the boundary probe.
GUEST_TOOLS := unix-bench fifo-bench futex-bench cpu-bench boundary-args step5-stress

# Guest fixtures. The C ones are built without the compiler's builtins (each makes its own
# system calls); exceptions are target-specific variables below.
GUEST_NOBUILTIN := -fno-builtin
GUEST_EXTRA :=
build/%: tests/%.c | build
	$(CLANG) $(GUEST_FLAGS) $(GUEST_NOBUILTIN) $(GUEST_EXTRA) $< -o $@
build/%: tests/%.S | build
	$(CLANG) $(GUEST_FLAGS) $< -o $@
# Atomics as instructions, not calls into a helper the fixture does not have.
build/fault-race build/step5-stress: GUEST_EXTRA := -mno-outline-atomics
build/step5-notify build/step5-stress: GUEST_NOBUILTIN :=
# This assembly fixture explicitly verifies preservation of d0 across signals.
build/step2b-process: tests/step2b-process.S | build
	$(CLANG) $(filter-out -mgeneral-regs-only,$(GUEST_FLAGS)) $< -o $@

# How `check` runs a plain guest fixture, one recipe line each:
# root NAME,ARGS: with this tree as a read-only root file system.
root = ./build/pilinux-mac run --root . /build/$(1) $(2)
# store NAME,ARGS1,ARGS2,ARGS3: copied as /NAME into a fresh writable store, then run once per
# argument set given (once without arguments when none is).
store = @s=$$(mktemp -d); trap 'rm -rf "$$s"' EXIT; ./build/store-embed --copy "$$s" /$(1) build/$(1) && \
	./build/pilinux-mac run --store "$$s" /$(1) $(2) $(foreach a,3 4,$(if $($(a)),&& ./build/pilinux-mac run --store "$$s" /$(1) $($(a))))

.PHONY: check check-local
check: lint
check: $(GUEST_FIXTURES:%=build/%) build/counter-android
check: check-local build/decode-check build/t1-mac build/t1-android build/xlat-shared-mac build/xlat-inval-mac build/xlat-inval-tsan
check: build/pilinux-mac build/pilinux-android build/libpilinux.so build/libpilinux_embed.so
check: build/embed-check build/store-embed build/embed-host build/embed-open
	XLAT_LIB_DIR="$(CURDIR)/build/mac" CARGO_TARGET_DIR="$(CURDIR)/build/cargo" cargo test --locked --manifest-path kernel/Cargo.toml --lib
	./build/decode-check
	NDK="$(NDK)" python3 scripts/simd-sweep.py --rest 2000000
	./build/t1-mac
	./build/xlat-shared-mac
	./build/xlat-inval-mac
	./build/xlat-inval-tsan
	$(call root,vdso-counter)
	$(call root,vdso-clock)
	$(call root,hwcap-absent)
	@status=0; ./build/pilinux-mac run --root . /build/hwcap-absent s || status=$$?; \
		test $$status = 132 || { echo "SHA3 outside AT_HWCAP: want guest SIGILL, got exit $$status"; exit 1; }
	@status=0; ./build/pilinux-mac run --root . /build/write-stderr >build/write.stdout 2>build/write.stderr || status=$$?; \
		test $$status = 1 && test ! -s build/write.stdout && \
		printf 'ls: /unreadable: Permission denied\n' | diff -u - build/write.stderr
	$(call root,step2b-process)
	$(call root,step4-groups)
	$(call root,step4-fork-code)
	$(call root,step5-threads)
	$(call root,step5-notify)
	$(call root,step5-thread-exec)
	$(call root,step5-thread-code)
	$(call root,code-pages)
	@profile=$$(mktemp); trap 'rm -f "$$profile"' EXIT; \
		PL_XLAT_PROFILE="$$profile" ./build/pilinux-mac run --root . /build/code-pages sibling && \
		awk '$$1 == "block" && length($$4) < 8 { n++; if (seen[$$2 FS $$3 FS $$4]++) again++ } \
			END { print "code pages: " n " image blocks, " again + 0 " published again"; exit !n || again }' "$$profile"
	$(call root,step5-futex-keys)
	@profile=$$(mktemp); trap 'rm -f "$$profile"' EXIT; \
		PL_CHECK_POOL=1 PL_WALL_PROFILE="$$profile" ./build/pilinux-mac run --root . /build/fault-race 4 && \
		awk '$$1 == "fault_fast:done" && $$2 > 1000 {ok=1} END {exit !ok}' "$$profile" && \
		PL_TEST_FAULT_HOLD_US=500 PL_WALL_PROFILE="$$profile" ./build/pilinux-mac run --root . /build/fault-race 2 && \
		awk '$$1 == "fault_fast:done" && $$2 > 0 {f=1} $$1 == "mm_drain_max" && $$2 >= 0.0005 {d=1} \
			END {print "fault race under a held fast fault: longest drain " (d ? ">= 0.5 ms" : "short"); exit !(f && d)}' "$$profile"
	$(call root,step6-network)
	$(call root,nofile)
	$(call root,sigsuspend)
	$(call root,epoll-edge)
	$(call root,sock-timeout)
	$(call store,unix-socket,/tmp,/)
	$(call root,unix-socket,- /build)
	$(call store,unix-rights,/tmp,/)
	$(call store,futex-shared-file,/dev/shm /futex-shared-file,/tmp)
	$(call root,futex-shared-file,- /tests/guest.ld)
	$(call store,fifo,/tmp,/dev/shm,/)
	$(call root,cpu-times)
	$(call root,waitid)
	$(call root,tcp-cork)
	$(call root,udp-options)
	$(call root,sendmsg)
	$(call root,sock-info)
	$(call root,sched-yield)
	$(call root,prctl-privs)
	$(call root,sigtimedwait)
	$(call store,ioctl-unknown)
	$(call store,msync)
	$(call store,fchmodat2)
	$(call store,statfs-space)
	$(call store,proc-mounts)
	$(call store,statx)
	$(call store,proc-times)
	$(call store,read-full,,/)
	@profile=$$(mktemp); trap 'rm -f "$$profile"' EXIT; \
		PL_WALL_PROFILE="$$profile" ./build/pilinux-mac run --root . /build/step8-copyout && \
		awk '$$1 == "stop_count:syscall:63:read" && $$2 == 2 {ok=1} END {exit !ok}' "$$profile"
	./build/embed-check
	@dir=$$(mktemp -d); trap 'rm -rf "$$dir"' EXIT; ./build/embed-host "$$dir" build/embed-fake-tar build/embed-read
	@store=$$(mktemp -d); trap 'rm -rf "$$store"' EXIT; ./build/store-embed --selftest "$$store" build/embed-read build/step4-memfd
	$(call root,step8-shared-map,/build/step8-shared-map host)
	@store=$$(mktemp -d); trap 'rm -rf "$$store"' EXIT; \
		./build/store-embed --copy "$$store" /share-test build/step8-shared-map && \
		PL_CHECK_POOL=1 ./build/pilinux-mac run --store "$$store" /share-test /shared-data pi && \
		PL_CHECK_POOL=1 ./build/pilinux-mac run --store "$$store" /share-test /tmp/shared-data pt && \
		PL_CHECK_POOL=1 ./build/pilinux-mac run --store "$$store" /share-test /tmp/share-writable wp && \
		PL_CHECK_POOL=1 ./build/pilinux-mac run --store "$$store" /share-test /tmp/allocate ap && \
		PL_CHECK_POOL=1 ./build/pilinux-mac run --store "$$store" /share-test /allocate ap

build/store-embed: tests/store-embed.c include/pilinux.h build/libpilinux.dylib
	$(MAC_CC) -std=c11 $(WARN) -Iinclude tests/store-embed.c build/libpilinux.dylib -Wl,-rpath,@executable_path -o $@

build/step7-startup: tests/step7-startup.c include/pilinux.h build/libpilinux.dylib
	$(MAC_CC) -std=c11 $(WARN) -Iinclude $< build/libpilinux.dylib -Wl,-rpath,@executable_path -o $@

build/embed-check: tests/embed.c include/pilinux.h build/libpilinux.dylib
	$(MAC_CC) -std=c11 $(WARN) -Iinclude tests/embed.c build/libpilinux.dylib -Wl,-rpath,@executable_path -o $@

build/embed-host: tests/embed-host.c embed/embed.c embed/embed.h include/pilinux.h build/libpilinux.dylib
	$(MAC_CC) -std=c11 $(WARN) -Iinclude -Iembed tests/embed-host.c embed/embed.c build/libpilinux.dylib -lz -Wl,-rpath,@executable_path -o $@

build/embed-open: tests/embed-open.c embed/embed.c embed/embed.h include/pilinux.h build/libpilinux.dylib
	$(MAC_CC) -std=c11 $(WARN) -Iinclude -Iembed tests/embed-open.c embed/embed.c build/libpilinux.dylib -lz -Wl,-rpath,@executable_path -o $@

# pi-mobile's JNI (class dev.geminixiang.pimobile.linux.Native) over libpilinux.so.
build/libpilinux_embed.so: embed/jni.c embed/embed.c embed/embed.h include/pilinux.h build/libpilinux.so
	$(ANDROID_CC) -shared -O2 -std=c11 $(WARN) -fPIC -fvisibility=hidden -Iinclude -Iembed \
		-Wl,-z,max-page-size=16384,-soname,libpilinux_embed.so,--no-undefined \
		embed/jni.c embed/embed.c -Lbuild -lpilinux -landroid -lz -o $@

build/decode-check: tests/decode.c xlat/decode.c xlat/decode.h xlat/fp-leaves.inc xlat/include/xlat.h | build
	$(CC) -O2 -std=c11 $(WARN) -Ixlat/include tests/decode.c xlat/decode.c -o $@

check-local: build/probe-mac $(EDGES)
	bash tests/check.sh ./build/probe-mac

XLAT_SRC := cache table page decode emit mem mmu entry guard caps prof
XLAT_DEPS := $(wildcard xlat/*.h xlat/include/*.h xlat/*.inc)
XLAT_FLAGS := -O2 -std=c11 $(WARN) -Ixlat/include
MAC_CC := $(CC) -arch arm64 -D_DARWIN_C_SOURCE
ANDROID_CC := $(CLANG) --target=aarch64-linux-android26 -D_GNU_SOURCE

# kernel/src/xl.rs mirrors xlat.h by hand: every external function of the library is
# declared in a header, so a definition cannot change without the declaration.
build/mac/%.o: xlat/%.c $(XLAT_DEPS) | build/mac
	$(MAC_CC) $(XLAT_FLAGS) -Wmissing-prototypes $(if $(filter mmu,$*),-mgeneral-regs-only) -c $< -o $@
build/android/%.o: xlat/%.c $(XLAT_DEPS) | build/android
	$(ANDROID_CC) $(XLAT_FLAGS) -Wmissing-prototypes $(if $(filter mmu,$*),-mgeneral-regs-only) -c $< -o $@
build/mac/entry.o: xlat/entry.S $(XLAT_DEPS) | build/mac
	$(MAC_CC) -c $< -o $@
build/android/entry.o: xlat/entry.S $(XLAT_DEPS) | build/android
	$(ANDROID_CC) -c $< -o $@
build/mac/libxlat.a: $(XLAT_SRC:%=build/mac/%.o)
	$(AR) rcs $@ $^
build/android/libxlat.a: $(XLAT_SRC:%=build/android/%.o)
	$(TOOLCHAIN)/llvm-ar rcs $@ $^
build/t1-mac: tests/t1.c tests/t1-native.S tests/t1-cases.inc build/mac/libxlat.a
	$(MAC_CC) $(XLAT_FLAGS) $(filter-out %.inc,$^) -o $@
build/t1-android: tests/t1.c tests/t1-native.S tests/t1-cases.inc build/android/libxlat.a
	$(ANDROID_CC) $(XLAT_FLAGS) $(filter-out %.inc,$^) -o $@
build/xlat-shared-mac: tests/xlat-shared.c xlat/cache.c xlat/table.c xlat/page.c xlat/emit.c build/mac/libxlat.a
	$(MAC_CC) $(XLAT_FLAGS) -DXL_TEST_HOOKS $^ -o $@
build/xlat-inval-mac: tests/xlat-inval.c xlat/cache.c xlat/table.c xlat/page.c xlat/emit.c build/mac/libxlat.a
	$(MAC_CC) $(XLAT_FLAGS) -DXL_TEST_HOOKS $^ -o $@
# The translator's C and the harness are instrumented; generated code is not.
build/xlat-inval-tsan: tests/xlat-inval.c xlat/cache.c xlat/table.c xlat/page.c xlat/emit.c build/mac/libxlat.a
	$(MAC_CC) $(XLAT_FLAGS) -g -fsanitize=thread -DXL_TEST_HOOKS $^ -o $@

# Run in the app before the loader advertises the vDSO on a new host.
build/counter-android: tests/counter-native.c | build
	$(ANDROID_CC) -O2 -std=c11 $(WARN) $< -o $@

build/linux-vdso.so.1: vdso/clock.c vdso/clock.ld | build
	$(CLANG) --target=aarch64-linux-gnu -O2 -ffreestanding -fPIC -mgeneral-regs-only \
		-fno-stack-protector -fno-unwind-tables -fno-asynchronous-unwind-tables \
		$(WARN) -nostdlib -shared -fuse-ld=lld -Wl,--no-undefined,--hash-style=sysv,-soname,linux-vdso.so.1 \
		-Wl,-z,max-page-size=4096,-T,vdso/clock.ld $< -o $@

RUST_FILES := $(shell find kernel/src cli -name '*.rs') kernel/build.rs kernel/Cargo.toml kernel/Cargo.lock build/linux-vdso.so.1
CARGO_BUILD = CARGO_TARGET_DIR="$(CURDIR)/build/cargo" cargo build --locked --manifest-path kernel/Cargo.toml --release
build/pilinux-mac build/libpilinux.dylib: build/cargo/aarch64-apple-darwin/release/.pilinux-built
	cp $(dir $<)$(if $(filter %.dylib,$@),libpilinux.dylib,pilinux) $@
build/pilinux-android build/libpilinux.so: build/cargo/aarch64-linux-android/release/.pilinux-built
	cp $(dir $<)$(if $(filter %.so,$@),libpilinux.so,pilinux) $@

build/cargo/aarch64-apple-darwin/release/.pilinux-built: $(RUST_FILES) build/mac/libxlat.a
	XLAT_LIB_DIR="$(CURDIR)/build/mac" RUSTFLAGS="-D warnings" $(CARGO_BUILD) --target aarch64-apple-darwin
	touch $@
build/cargo/aarch64-linux-android/release/.pilinux-built: $(RUST_FILES) build/android/libxlat.a
	CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$(TOOLCHAIN)/aarch64-linux-android26-clang" XLAT_LIB_DIR="$(CURDIR)/build/android" RUSTFLAGS="-D warnings -C link-arg=$$($(ANDROID_CC) -print-libgcc-file-name)" $(CARGO_BUILD) --target aarch64-linux-android
	touch $@

build build/mac build/android:
	mkdir -p $@

clean:
	rm -rf build
