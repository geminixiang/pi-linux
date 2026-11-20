#!/usr/bin/env python3
"""Independently audit unknown pi-linux words in the pinned Alpine curl set."""
import collections
import pathlib
import re
import subprocess
import sys

FEATURES = "+v8.2a,+aes,+sha2,+sha3,+crc,+lse"
# LLVM's +sha3 enables FEAT_SHA512 as well as SHA3; only SHA512 is advertised.
NOT_ADVERTISED = {"eor3", "bcax", "rax1", "xar"}


def objdump(*args):
    return subprocess.run(["xcrun", "llvm-objdump", *map(str, args)], check=True,
                          stdout=subprocess.PIPE, text=True).stdout


def build_id(path):
    note = objdump("-s", "-j", ".note.gnu.build-id", path)
    return note.split("Contents of section .note.gnu.build-id:\n", 1)[1]


def text_objects(elf, debug):
    if build_id(elf) != build_id(debug):
        raise SystemExit("libcrypto debug file has a different build ID")
    objects = re.findall(r"^([0-9a-f]+)\s+l\s+O\s+\.text\s+([0-9a-f]+)\s+([^\n]+)$",
                         objdump("--syms", debug), re.M)
    if not objects:
        raise SystemExit("missing libcrypto text object symbols")
    return [(int(start, 16), int(start, 16) + int(size, 16), name) for start, size, name in objects]


def main(root, debug):
    paths = []
    for p in sorted(root.rglob("*")):
        if not p.is_symlink() and p.is_file():
            with p.open("rb") as stream:
                if stream.read(4) == b"\x7fELF":
                    paths.append(p)
    if not paths or not (root / "usr/bin/curl").is_file():
        raise SystemExit("expected an Alpine curl ELF corpus")
    crypto = root / "usr/lib/libcrypto.so.3"
    data = text_objects(crypto, debug)
    totals = collections.Counter()
    for p in paths:
        result = subprocess.run(["build/pilinux-mac", "census", "--unknown-words", str(p)],
                                stdout=subprocess.PIPE, text=True)
        if result.returncode not in (0, 1):
            raise SystemExit(f"census failed for {p}")
        print(next(line for line in result.stdout.splitlines() if ": words=" in line))
        unknown = re.findall(r"^unknown-word (\w+) (\w+)$", result.stdout, re.M)
        if not unknown:
            continue
        dis = {(int(addr, 16), int(word, 16)): op for addr, word, op in re.findall(
            r"^\s*([0-9a-f]+):\s+([0-9a-f]{8})\s+(\S+)",
            objdump("-d", f"--mattr={FEATURES}", p), re.M)}
        for addr, word in ((int(addr, 16), int(word, 16)) for addr, word in unknown):
            op = dis.get((addr, word))
            if p == crypto and any(lo <= addr < hi for lo, hi, _ in data):
                category = "libcrypto text data"
            elif op is None or op in (".word", ".long", "<unknown>"):
                category = "not decoded by LLVM with advertised features"
            elif op in NOT_ADVERTISED or word & 0xffffffe0 in (0xd5380000, 0xd53b2400, 0xd53b2420):
                category = "optional SHA3, MIDR_EL1 or RNDR/RNDRRS"
            else:
                category = "unexpected"
                print(f"  unexpected {addr:#x} {word:08x} {op}")
            totals[category] += 1
    print(f"ELFs: {len(paths)}; unknown words: {sum(totals.values())}")
    for category, n in sorted(totals.items()):
        print(f"  {category}: {n}")
    return int(totals['unexpected'] != 0)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: check-step6-census.py ELF_ROOT libcrypto.so.3.debug")
    sys.exit(main(*map(pathlib.Path, sys.argv[1:])))
