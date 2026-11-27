#!/usr/bin/env python3
"""Instruction census of every ELF file in a running Alpine container, by
extension: which undecoded words are baseline (the guest's advertised
Armv8.0-A + AES, PMULL, SHA-1/2, CRC32, LSE, SHA-512: rejected only by design)
and which belong to extensions the guest does not advertise (SVE, FP16, dot
product, ...). Files are copied out in batches of about 300 MB and removed
after each batch, so the disk never holds more than one batch.

usage: boundary-census.py PILINUX CONTAINER ELF_LIST PKG_FILES OUT_JSON
  ELF_LIST: "SIZE PATH" lines; PKG_FILES: "PACKAGE /PATH" lines."""
import collections, glob, json, os, re, subprocess, sys, tempfile

OD = glob.glob(os.path.expanduser('~/Library/Android/sdk/ndk/*/toolchains/llvm/prebuilt/*/bin/llvm-objdump'))[0]
EXT = '+sve,+sve2,+sve2-bitperm,+sve2-sha3,+sve2-aes,+sme,+fullfp16,+fp16fml,+dotprod,+i8mm,+rdm,+complxnum,' \
      '+jsconv,+bf16,+rcpc,+rcpc-immo,+sha3,+sm4,+lse2,+mte,+pauth,+flagm,+predres,+rand,+ls64,+mops,+crc,+aes,+sha2'

def disasm(words, mcpu=None, mattr=None):
    with tempfile.TemporaryDirectory() as tmp:
        obj = os.path.join(tmp, 'u.o')
        subprocess.run(['clang', '-c', '-target', 'aarch64-linux-gnu', '-x', 'assembler', '-', '-o', obj],
                       input=''.join(f'.inst {w:#x}\n' for w in words), text=True, check=True)
        args = [OD, '-d', '--no-show-raw-insn', obj]
        if mcpu: args.insert(2, f'--mcpu={mcpu}')
        if mattr: args.insert(2, f'--mattr={mattr}')
        out = subprocess.run(args, capture_output=True, text=True, check=True).stdout
    # "   0: <tab>mnemonic<tab>operands": keep the operands, they name the registers.
    got = [' '.join(l.split('\t')[1:]).strip() if '\t' in l else '<unknown>' for l in out.splitlines() if re.match(r'^\s+[0-9a-f]+:', l)]
    return dict(zip(words, got))

def ext_class(text):
    m = text.split()[0] if text and text != '<unknown>' else ''
    if not m or m.startswith('udf') or m == '<unknown>': return 'data or unallocated'
    if re.search(r'\bz\d+\.|\bp\d+(/[zm])?\b|\bp\d+\.', text) or m in ('rdvl', 'addvl', 'addpl', 'cntb', 'cnth', 'cntw', 'cntd', 'setffr', 'rdffr', 'ptrue', 'whilelo', 'whilelt'): return 'SVE'
    if m in ('smstart', 'smstop') or 'za' in text.split(',')[0]: return 'SME'
    if m in ('sdot', 'udot'): return 'dot product'
    if m in ('smmla', 'ummla', 'usmmla', 'usdot', 'sudot'): return 'I8MM'
    if m.startswith('bf') or m in ('bfcvt', 'bfcvtn', 'bfcvtn2'): return 'BF16'
    if m in ('sqrdmlah', 'sqrdmlsh'): return 'RDM'
    if m.startswith('fmlal') or m.startswith('fmlsl'): return 'FHM'
    if m in ('fcmla', 'fcadd'): return 'FCMA'
    if m == 'fjcvtzs': return 'JSCVT'
    if m in ('eor3', 'bcax', 'rax1', 'xar') or m.startswith('sha512'): return 'SHA3/SHA-512'
    if m.startswith('sm3') or m.startswith('sm4'): return 'SM3/SM4'
    if m.startswith('ldapr') or m.startswith('ldapur') or m.startswith('stlur'): return 'RCPC'
    if m in ('pacia', 'autia', 'paciasp', 'autiasp', 'retaa', 'retab', 'braa', 'blraa', 'xpaci', 'pacibsp', 'autibsp') or m.startswith('pac') or m.startswith('aut'): return 'PAuth'
    if m in ('irg', 'stg', 'ldg', 'st2g', 'stzg', 'subp', 'gmi', 'addg', 'subg'): return 'MTE'
    if re.search(r'\bh\d+\b|\.[48]h\b|\.h\[', text) and m.startswith('f'): return 'FP16'
    if m in ('mrs', 'msr', 'sys', 'sysl', 'hlt', 'hvc', 'smc', 'dcps1'): return 'system'
    return 'other ' + m

def main():
    pilinux, container, elf_list, pkg_files, out_json = sys.argv[1:6]
    env = dict(os.environ, DOCKER_HOST=f'unix://{os.path.expanduser("~")}/.colima/pi-sandbox/docker.sock')
    owner = {}
    for line in open(pkg_files):
        pkg, _, path = line.rstrip('\n').partition(' ')
        owner[path] = pkg
    files = [(int(s), p) for s, p in (l.split(' ', 1) for l in open(elf_list).read().splitlines())]
    per_file = {}
    work = tempfile.mkdtemp(dir='/tmp/bnd')
    batch, size = [], 0
    def run(batch):
        local = []
        for i, (_, path) in enumerate(batch):
            dst = os.path.join(work, f'{i:04d}')
            with open(dst, 'wb') as f:
                subprocess.run(['docker', 'exec', container, 'cat', path], stdout=f, env=env, check=True)
            local.append((dst, path))
        out = subprocess.run([pilinux, 'census', '--unknown-words', *[d for d, _ in local]], capture_output=True, text=True).stdout
        names = dict(local)
        cur = None
        for line in out.splitlines():
            m = re.match(r'^(\S+?):? words=(\d+) unknown=(\d+)', line)
            if m:
                cur = names.get(m.group(1).rstrip(':'), m.group(1))
                per_file[cur] = {'words': int(m.group(2)), 'unknown': collections.Counter()}
            elif line.startswith('unknown-word') and cur:
                per_file[cur]['unknown'][int(line.split()[2], 16)] += 1
        for d, _ in local: os.remove(d)
    for s, p in files:
        batch.append((s, p)); size += s
        if size > 300 << 20:
            run(batch); batch, size = [], 0
            print(f'{len(per_file)} files', file=sys.stderr)
    if batch: run(batch)
    os.rmdir(work)
    unique = sorted({w for f in per_file.values() for w in f['unknown']})
    base = disasm(unique, mcpu='cortex-a53', mattr='+lse') if unique else {}
    ext = disasm(unique, mattr=EXT) if unique else {}
    word_class = {}
    for w in unique:
        b = base.get(w, '<unknown>')
        if b != '<unknown>' and not b.startswith('udf'):
            word_class[w] = 'baseline (rejected by design)' if b.split()[0] in ('mrs', 'msr', 'hlt', 'sysl', 'hvc', 'smc') or b.startswith('ld') or b.startswith('st') or b.startswith('prfum') else 'baseline other'
        else:
            word_class[w] = ext_class(ext.get(w, '<unknown>'))
    result = {}
    for path, f in per_file.items():
        by = collections.Counter()
        for w, n in f['unknown'].items(): by[word_class[w]] += n
        result[path] = {'package': owner.get(path, '?'), 'words': f['words'], 'unknown': sum(f['unknown'].values()), 'by_class': dict(by)}
    json.dump({'files': result, 'words': {f'{w:08x}': [word_class[w], ext.get(w, ''), base.get(w, '')] for w in unique}}, open(out_json, 'w'), indent=1)
    total = collections.Counter()
    for r in result.values(): total.update(r['by_class'])
    print(json.dumps(total, indent=1))

if __name__ == '__main__':
    main()
