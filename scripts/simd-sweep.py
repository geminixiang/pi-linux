#!/usr/bin/env python3
"""Compare the translator's decoder with LLVM's disassembler over the whole
SIMD and floating-point data-processing space (bits 28..25 = x111).

The oracle is llvm-objdump --mcpu=cortex-a53: Armv8.0-A with AES, PMULL,
SHA-1, SHA-2 and CRC32, which is what the guest's HWCAP advertises apart from
LSE and SHA-512 (both decoded elsewhere and excluded here). LLVM is only used
as a tool that says whether a word is allocated; nothing is copied from it.

Prints, per mnemonic, words LLVM accepts that the decoder rejects ("missing")
and words the decoder accepts that LLVM rejects ("extra"). Exit 1 on any.
usage: simd-sweep.py [--filter REGEX] [--examples N]"""
import argparse, collections, glob, os, re, struct, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOW = (0x041, 0x000, 0x008, 0x010, 0x018)  # Rd/Rn choices; FCMP keeps opc in Rd
SHA512 = re.compile(r'^(sha512|rax1|eor3|bcax|xar|sm3|sm4)')


def words():
    for hi in range(1 << 19):
        mid = hi & 0x7fff          # bits 10..24
        top = hi >> 15             # bits 28..31
        base = top << 28 | 0b111 << 25 | mid << 10
        for low in LOW:
            yield base | low


def llvm(ws, tmp):
    od = glob.glob(os.path.expanduser('~/Library/Android/sdk/ndk/*/toolchains/llvm/prebuilt/*/bin/llvm-objdump'))[0]
    obj = os.path.join(tmp, 'w.o')
    # .inst keeps the words code (.incbin would mark them data for the disassembler).
    subprocess.run(['clang', '-c', '-target', 'aarch64-linux-gnu', '-x', 'assembler', '-', '-o', obj],
                   input=''.join(f'.inst {w:#x}\n' for w in ws), text=True, check=True)
    out = subprocess.run([od, '-d', '--no-show-raw-insn', '--mcpu=cortex-a53', obj],
                         capture_output=True, text=True, check=True).stdout
    names = [l.split('\t', 2)[1] if '\t' in l else '<unknown>'
             for l in out.splitlines() if re.match(r'^\s+[0-9a-f]+:', l)]
    assert len(names) == len(ws), (len(names), len(ws))
    return names


def ours(ws, tmp):
    exe = os.path.join(tmp, 'classify')
    src = os.path.join(tmp, 'classify.c')
    with open(src, 'w') as f:
        f.write('#include "xlat.h"\n#include <stdio.h>\n#include <stdint.h>\n'
                'int main(void){uint32_t w;while(fread(&w,4,1,stdin)==1)putchar(xl_classify(w)?\'1\':\'0\');}\n')
    subprocess.run(['cc', '-O2', '-I', f'{ROOT}/xlat/include', src, f'{ROOT}/build/mac/libxlat.a', '-o', exe], check=True)
    out = subprocess.run([exe], input=struct.pack(f'<{len(ws)}I', *ws), capture_output=True, check=True).stdout
    return [c == ord('1') for c in out]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--filter', default='')
    p.add_argument('--examples', type=int, default=2)
    a = p.parse_args()
    ws = list(words())
    with tempfile.TemporaryDirectory() as tmp:
        names, have = llvm(ws, tmp), ours(ws, tmp)
    missing, extra = collections.defaultdict(list), collections.defaultdict(list)
    for w, n, h in zip(ws, names, have):
        m = n.split()[0] if n else '<unknown>'
        if m == '<unknown>' and h and w >> 24 != 0xce:  # SHA-512 is advertised, cortex-a53 lacks it
            extra[f'{w & 0xff20fc00:08x}'].append(w)
        elif m in ('fcmp', 'fcmpe') and w & 8 and (w >> 16) & 31:
            pass  # compare with #0.0 and a nonzero should-be-zero Rm: rejected on purpose
        elif m != '<unknown>' and not h and not SHA512.match(m):
            missing[f'{m} {n.split()[1].split(",")[0] if len(n.split()) > 1 else ""}'].append(w)
    flt = re.compile(a.filter)
    total = 0
    for kind, table in (('missing', missing), ('extra', extra)):
        rows = sorted(((k, v) for k, v in table.items() if flt.search(k)), key=lambda kv: -len(kv[1]))
        n = sum(len(v) for _, v in rows)
        total += n
        print(f'{kind}: {n} words, {len(rows)} forms')
        for k, v in rows:
            print(f'  {kind} {len(v):7d} {k:28s} ' + ' '.join(f'{w:08x}' for w in v[:a.examples]))
    sys.exit(1 if total else 0)


if __name__ == '__main__':
    main()
