#!/usr/bin/env python3
"""Undecoded words per ELF file, split into what the guest's advertised
features cover (Armv8.0-A with AES, PMULL, SHA-1, SHA-2, CRC32, per
llvm-objdump --mcpu=cortex-a53, plus LSE and SHA-512) and the rest (SVE,
FP16, dot product, other unadvertised extensions, and data in .text).

usage: census-baseline.py PILINUX ELF... [--words]   (TSV on stdout)"""
import collections, glob, os, re, subprocess, sys, tempfile

def main():
    args = [a for a in sys.argv[1:] if a != '--words']
    show = '--words' in sys.argv
    pilinux, files = args[0], args[1:]
    out = subprocess.run([pilinux, 'census', '--unknown-words', *files], capture_output=True, text=True).stdout
    per, cur = collections.defaultdict(list), None
    for line in out.splitlines():
        m = re.match(r'^(\S+): words=(\d+) unknown=(\d+)', line)
        if m:
            cur = m.group(1)
            per[cur]
        elif line.startswith('unknown-word') and cur:
            per[cur].append(int(line.split()[2], 16))
    unique = sorted({w for ws in per.values() for w in ws})
    od = glob.glob(os.path.expanduser('~/Library/Android/sdk/ndk/*/toolchains/llvm/prebuilt/*/bin/llvm-objdump'))[0]
    names = {}
    if unique:
        with tempfile.TemporaryDirectory() as tmp:
            obj = os.path.join(tmp, 'u.o')
            subprocess.run(['clang', '-c', '-target', 'aarch64-linux-gnu', '-x', 'assembler', '-', '-o', obj],
                           input=''.join(f'.inst {w:#x}\n' for w in unique), text=True, check=True)
            dis = subprocess.run([od, '-d', '--no-show-raw-insn', '--mcpu=cortex-a53', '--mattr=+lse', obj],
                                 capture_output=True, text=True, check=True).stdout
            got = [l.split('\t', 2)[1] if '\t' in l else '<unknown>'
                   for l in dis.splitlines() if re.match(r'^\s+[0-9a-f]+:', l)]
            names = dict(zip(unique, got))
    print('file\tundecoded\tSIMD/FP baseline\tother baseline\tSIMD/FP baseline forms; other forms')
    for f, ws in per.items():
        base = [w for w in ws if names.get(w, '<unknown>') != '<unknown>' and not names[w].startswith('udf')]
        # SIMD and FP data processing (op0 x111) and SIMD loads and stores (op0 x1x0, V=1).
        simd = [w for w in base if (w >> 25) & 7 == 7 or ((w >> 25) & 5 == 4 and (w >> 26) & 1)]
        other = [w for w in base if w not in set(simd)]
        top = lambda ws: ', '.join(f'{k} {v}' for k, v in collections.Counter(names[w].split()[0] for w in ws).most_common(8))
        print(f'{f.split("/")[-1].rstrip(":")}\t{len(ws)}\t{len(simd)}\t{len(other)}\t{top(simd)}; {top(other)}')
        if show:
            for w in sorted(set(base)):
                print(f'  {w:08x}\t{names[w]}')

if __name__ == '__main__':
    main()
