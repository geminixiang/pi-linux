#!/usr/bin/env python3
"""Compare the translator's decoder with LLVM's disassembler over the whole
SIMD and floating-point data-processing space (bits 28..25 = x111).

The oracle is llvm-objdump --mcpu=cortex-a53: Armv8.0-A with AES, PMULL,
SHA-1, SHA-2 and CRC32, which is what the guest's HWCAP advertises apart from
LSE and SHA-512 (both decoded elsewhere and excluded here). LLVM is only used
as a tool that says whether a word is allocated; nothing is copied from it.

Prints, per mnemonic, words LLVM accepts that the decoder rejects ("missing")
and words the decoder accepts that LLVM rejects ("extra"). Exit 1 on any.

--rest N also draws N words (fixed seed) from the rest of the encoding space,
with LSE added to the oracle. There only "extra" fails: a word the decoder
would let run that no baseline CPU defines. What the decoder rejects there on
purpose (128-bit exclusive pairs, writeback onto the base register, most
system registers, HVC and SMC) is counted, not judged; a real program finds
those gaps as a guest SIGILL. N = 2,000,000 meets a class of 8,000 words about
four times.
usage: simd-sweep.py [--filter REGEX] [--examples N] [--rest N]

NDK names the Android NDK (default: the newest under ~/Library/Android/sdk/ndk)."""
import argparse, collections, glob, os, random, re, struct, subprocess, sys, tempfile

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


def llvm(ws, tmp, attrs=()):
    ndk = os.environ.get('NDK') or sorted(glob.glob(os.path.expanduser('~/Library/Android/sdk/ndk/*')))[-1]
    tools = glob.glob(os.path.join(ndk, 'toolchains/llvm/prebuilt/*/bin'))[0]
    obj = os.path.join(tmp, 'w.o')
    # .inst keeps the words code (.incbin would mark them data for the disassembler).
    subprocess.run([os.path.join(tools, 'clang'), '-c', '-target', 'aarch64-linux-gnu', '-x', 'assembler', '-', '-o', obj],
                   input=''.join(f'.inst {w:#x}\n' for w in ws), text=True, check=True)
    out = subprocess.run([os.path.join(tools, 'llvm-objdump'), '-d', '--no-show-raw-insn', '--mcpu=cortex-a53', *attrs, obj],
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
                # XL_ILLEGAL is a word the decoder knows to be undefined (UDF): the guest gets its SIGILL.
                'int main(void){uint32_t w;while(fread(&w,4,1,stdin)==1){int c=xl_classify(w);'
                'putchar(c&&c!=XL_ILLEGAL?\'1\':\'0\');}}\n')
    subprocess.run(['cc', '-O2', '-I', f'{ROOT}/xlat/include', src, f'{ROOT}/build/mac/libxlat.a', '-o', exe], check=True)
    out = subprocess.run([exe], input=struct.pack(f'<{len(ws)}I', *ws), capture_output=True, check=True).stdout
    return [c == ord('1') for c in out]


def rest(n, tmp, examples):
    """Random words outside the SIMD and FP space: the decoder accepts none that LLVM rejects."""
    rng = random.Random(0x4317848f27d76302)
    ws = []
    while len(ws) < n:
        w = rng.getrandbits(32)
        if (w >> 25) & 7 != 7:
            ws.append(w)
    names, have = llvm(ws, tmp, ['--mattr=+lse']), ours(ws, tmp)
    extra, rejected = collections.defaultdict(list), collections.Counter()
    for w, name, h in zip(ws, names, have):
        m = name.split()[0] if name else '<unknown>'
        if m in ('<unknown>', 'udf'):
            if h:
                extra[f'{w & 0xffe00000:08x}'].append(w)
        elif not h:
            rejected[m] += 1
    print(f'rest: {n} words, {sum(have)} decoded; {sum(rejected.values())} that LLVM names are rejected '
          f'({", ".join(f"{k} {v}" for k, v in rejected.most_common(6))}, ...)')
    print(f'rest extra: {sum(len(v) for v in extra.values())} words, {len(extra)} forms')
    for k, v in sorted(extra.items(), key=lambda kv: -len(kv[1])):
        print(f'  rest extra {len(v):7d} {k:28s} ' + ' '.join(f'{w:08x}' for w in v[:examples]))
    return sum(len(v) for v in extra.values())


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--filter', default='')
    p.add_argument('--examples', type=int, default=2)
    p.add_argument('--rest', type=int, default=0, metavar='N')
    a = p.parse_args()
    ws = list(words())
    with tempfile.TemporaryDirectory() as tmp:
        names, have = llvm(ws, tmp), ours(ws, tmp)
        outside = rest(a.rest, tmp, a.examples) if a.rest else 0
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
    total = outside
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
