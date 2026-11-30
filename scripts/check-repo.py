#!/usr/bin/env python3
"""Checks for mistakes this repository made more than once. Each reads only tracked files.

  private   no private network address, home directory, e-mail address or key in a tracked
            file (the S24's address was in eight phone drivers of a public repository)
  links     every Markdown link, heading anchor and `path` resolves, and every mention of
            a file under docs/ in any source (843938a and efe5f96 repaired them by hand)
  syscalls  every system call in the kernel's table has a test that `make check` runs, or is
            listed in tests/syscalls-untested.txt (calls arrived as ENOSYS fixes, late)
  fixtures  every tests/ fixture is built by the Makefile or a script, and the guest fixtures
            `make check` builds (GUEST_FIXTURES) are the ones its recipe runs
  prose     numbered prose rules for README.md, AGENTS.md and Markdown under docs/

usage: check-repo.py [CHECK...]    (all checks by default; exit 1 if any reports)"""
import collections
import ipaddress
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def tracked():
    out = subprocess.run(['git', '-C', ROOT, 'ls-files', '-z'], capture_output=True, check=True).stdout
    return [f for f in out.decode().split('\0') if f]


def lines(path):
    """The lines of a tracked text file, or nothing for a binary one."""
    try:
        with open(os.path.join(ROOT, path), encoding='utf-8') as f:
            return f.read().split('\n')
    except (UnicodeDecodeError, IsADirectoryError, FileNotFoundError):
        return []


# --- private -------------------------------------------------------------------------

PRIVATE_NETS = [ipaddress.ip_network((bytes(octets), bits)) for octets, bits in (
    ((10, 0, 0, 0), 8), ((172, 16, 0, 0), 12), ((192, 168, 0, 0), 16),  # RFC 1918
    ((100, 64, 0, 0), 10),                                              # carrier-grade NAT: Tailscale
    ((169, 254, 0, 0), 16))]                                            # link-local
IPV4 = re.compile(r'(?<![\w.])(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})(?![\w.])')
HOME_DIR = re.compile(r'(?<![\w.])/(?:Users|home)/([A-Za-z0-9._-]+)(?=/|\b)')
PLACEHOLDER_USERS = {'user', 'you', 'me', 'name', 'runner', 'USER', 'Shared'}
EMAIL = re.compile(r'(?<![\w.+-])[\w.+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}\b')
PUBLIC_EMAIL = re.compile(r'@(example\.(com|org|net)|users\.noreply\.github\.com)$|\.(invalid|test|example)$|^git@')
SECRETS = [(re.compile(p), what) for p, what in (
    (r'-----BEGIN [A-Z ]*PRIVATE KEY-----', 'a private key'),
    (r'\b(?:ghp|gho|ghs|ghu)_[A-Za-z0-9]{30,}|\bgithub_pat_[A-Za-z0-9_]{30,}', 'a GitHub token'),
    (r'\bAKIA[0-9A-Z]{16}\b', 'an AWS key id'),
    (r'\bxox[abprs]-[A-Za-z0-9-]{10,}', 'a Slack token'),
    (r'\b[A-Za-z0-9-]+\.ts\.net\b', 'a tailnet name'),
    (r'\badb-[A-Za-z0-9]{6,}[-.]\w*_adb', 'an adb mDNS serial'))]


def check_private(files):
    for path in files:
        for n, line in enumerate(lines(path), 1):
            for m in IPV4.finditer(line):
                if all(int(p) < 256 for p in m.groups()):
                    ip = ipaddress.ip_address('.'.join(str(int(p)) for p in m.groups()))
                    if any(ip in net for net in PRIVATE_NETS):
                        yield path, n, f'private network address {m.group(0)}'
            for m in HOME_DIR.finditer(line):
                if m.group(1) not in PLACEHOLDER_USERS:
                    yield path, n, f'home directory {m.group(0)}'
            for m in EMAIL.finditer(line):
                if not PUBLIC_EMAIL.search(m.group(0)):
                    yield path, n, f'e-mail address {m.group(0)}'
            for pattern, what in SECRETS:
                if pattern.search(line):
                    yield path, n, what


# --- links ---------------------------------------------------------------------------

MD_LINK = re.compile(r'\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)')
HEADING = re.compile(r'^(#{1,6})\s+(.*?)\s*#*\s*$')
DOCS_NAME = re.compile(r'(?<![\w./-])docs/([A-Za-z0-9._-]+\.(?:md|txt))')
BARE_MD = re.compile(r'(?<![\w/.-])([a-z0-9][a-z0-9-]*\.md)\b')
CODE_SPAN = re.compile(r'`([^`\s]+)`')


def prose(path):
    """Markdown lines with fenced code blanked: a fence holds neither headings nor links."""
    fence = ''
    for line in lines(path):
        marker = re.match(r'^\s*(`{3,}|~{3,})(.*)$', line)
        if fence:
            if (marker and marker[1][0] == fence[0] and len(marker[1]) >= len(fence)
                    and not marker[2].strip()):
                fence = ''
            yield ''
        elif marker and (marker[1][0] == '~' or '`' not in marker[2]):
            fence = marker[1]
            yield ''
        else:
            yield line


def slug(heading):
    """GitHub's anchor for a heading."""
    heading = re.sub(r'\[([^\]]*)\]\([^)]*\)', r'\1', heading)
    heading = re.sub(r'[`*]', '', heading).strip().lower()
    return re.sub(r'[^\w\- ]', '', heading).replace(' ', '-')


def anchors(path, cache={}):
    if path not in cache:
        seen, found = collections.Counter(), set()
        for line in prose(path):
            m = HEADING.match(line)
            if m:
                s = slug(m.group(2))
                found.add(s if not seen[s] else f'{s}-{seen[s]}')
                seen[s] += 1
            found.update(re.findall(r'<a\s+(?:id|name)="([^"]+)"', line))
        cache[path] = found
    return cache[path]


def check_links(files):
    names = set(files)
    dirs = {os.path.dirname(f) for f in files}
    dirs |= {d[:i] for d in dirs for i, c in enumerate(d) if c == '/'}
    tops = '|'.join(re.escape(d) for d in sorted(d for d in dirs if d and '/' not in d))
    repo_path = re.compile(rf'^(?:{tops})/[\w./-]+$')
    for path in files:
        for n, line in enumerate(lines(path), 1):
            for m in DOCS_NAME.finditer(line):
                if 'docs/' + m.group(1) not in names:
                    yield path, n, f'docs/{m.group(1)} does not exist'
        if not path.endswith('.md'):
            continue
        here = os.path.dirname(path)
        for n, line in enumerate(prose(path), 1):
            for m in MD_LINK.finditer(line):
                target = m.group(1)
                if re.match(r'^[a-z][a-z0-9+.-]*:', target):
                    continue  # a URL: not fetched here
                file, _, fragment = target.partition('#')
                dest = os.path.normpath(os.path.join(here, file)) if file else path
                if dest not in names and dest not in dirs:
                    yield path, n, f'link to {target}: no such file'
                elif fragment and dest.endswith('.md') and fragment.lower() not in anchors(dest):
                    yield path, n, f'link to {target}: {dest} has no heading for #{fragment}'
            for m in CODE_SPAN.finditer(line):
                span = re.sub(r':\d+(-\d+)?$', '', m.group(1).rstrip('.,:;'))
                if repo_path.match(span) and span.rstrip('/') not in names and span.rstrip('/') not in dirs:
                    yield path, n, f'`{span}` is not a tracked file'
            for m in BARE_MD.finditer(line):
                candidates = (os.path.normpath(os.path.join(here, m.group(1))), 'docs/' + m.group(1), m.group(1))
                if not any(c in names for c in candidates):
                    yield path, n, f'{m.group(1)} does not exist'


# --- syscalls ------------------------------------------------------------------------

ABI = 'kernel/src/abi/syscalls.rs'
UNTESTED = 'tests/syscalls-untested.txt'
SYSCALL_ROW = re.compile(r'^ +(\d+) ([A-Z][A-Z0-9_]*) "[a-z0-9_]+"(?: \[([^\]]*)\])?;', re.M)  # a row of the syscalls! table
TASK_DISPATCH = 'kernel/src/task/process.rs'
# How the freestanding fixtures make a call: a helper taking the number first, or x8 in assembly.
FIXTURE_CALL = re.compile(r'\b(?:SYS[0-9]?|SIX|call|svc|sys|raw|syscall[0-9]?)\(\s*(\d{1,3})\s*[,)]'
                          r'|\bmov\s+[wx]8,\s*#?(\d+)|\bx8\s*=\s*(\d+)|\bsyscall\s+(\d+)\b')


def make_list(text, var):
    """The words of a Makefile variable set with :=, over continuation lines."""
    m = re.search(rf'^{var} :=((?:[^\n]*\\\n)*[^\n]*)$', text, re.M)
    return m.group(1).replace('\\\n', ' ').split() if m else []


def makefile_check():
    """(what `check` builds, the text of its recipe). A fixture run written
    $(call root,NAME,...) or $(call store,NAME,...) reads as a run of build/NAME."""
    text = '\n'.join(lines('Makefile'))
    prereqs = ' '.join(re.findall(r'^check:(.*)$', text, re.M))
    prereqs = prereqs.replace('$(GUEST_FIXTURES:%=build/%)', ' '.join(f'build/{f}' for f in make_list(text, 'GUEST_FIXTURES')))
    built = set(re.findall(r'build/[\w.-]+', prereqs))
    recipe = re.search(r'^check:[^\n]*\n((?:\t[^\n]*\n|\n)+)', text[text.rindex('\ncheck:'):], re.M)
    recipe = re.sub(r'\$\(call (?:root|store),([\w.-]+)', r' /build/\1 ', recipe.group(1) if recipe else '')
    return built, recipe


def check_syscalls(files):
    rows = SYSCALL_ROW.findall('\n'.join(lines(ABI)))
    table = {name: int(nr) for nr, name, _ in rows}
    if len(table) < 100:
        yield ABI, 1, f'found only {len(table)} system call numbers: has the file changed shape?'
        return
    by_number = collections.defaultdict(list)
    for name, nr in table.items():
        by_number[nr].append(name)
    for nr, names in sorted(by_number.items()):
        if len(names) > 1:
            yield ABI, 1, f'{" and ".join(sorted(names))} share number {nr}'
    # The kernel's unit test proves that Syscalls::call serves exactly the rows without TASK;
    # it cannot run the task loop, so the other dispatcher is checked by its text.
    dispatch = '\n'.join(lines(TASK_DISPATCH))
    dispatch = dispatch[dispatch.find('fn syscall('):dispatch.find('fn fork(')]
    for _, name, facts in rows:
        if 'TASK' in facts.split(' | ') and not re.search(rf'\b{name}\b', dispatch):
            yield ABI, 1, f'{name} is marked TASK and Instance::syscall ({TASK_DISPATCH}) has no arm for it'
    built, recipe = makefile_check()
    run = {b for b in built if re.search(rf'[ /]{re.escape(b)}(?![\w.-])', recipe)}
    tested = set()
    for path in files:
        stem, ext = os.path.splitext(os.path.basename(path))
        if path.startswith('tests/') and ext in ('.c', '.S') and f'build/{stem}' in run:
            for m in FIXTURE_CALL.finditer('\n'.join(lines(path))):
                tested.update(by_number.get(int(next(g for g in m.groups() if g)), ()))
        elif path.startswith('kernel/src/') and (path.endswith('tests.rs') or '/tests/' in path):
            text = '\n'.join(lines(path))
            tested.update(name for name in table if re.search(rf'\b{name}\b', text))
    listed = {}
    for n, line in enumerate(lines(UNTESTED), 1):
        name = line.split('#')[0].strip()
        if name:
            listed[name] = n
    for name in sorted(table, key=table.get):
        if name not in tested and name not in listed:
            yield ABI, 1, (f'{name} ({table[name]}) has no test in `make check`: add a fixture that calls it '
                           f'(tests/msync.c is the pattern), or list it in {UNTESTED}')
    for name, n in sorted(listed.items(), key=lambda kv: kv[1]):
        if name not in table:
            yield UNTESTED, n, f'{name} is not a system call number in {ABI}'
        elif name in tested:
            yield UNTESTED, n, f'{name} has a test now: remove this line'


# --- fixtures ------------------------------------------------------------------------

# Fixtures no rule can build here, and where their binary comes from.
BUILT_ELSEWHERE = {
    'tests/vdso-musl.c': 'linked against musl with Alpine cc in the VM; scripts/check-s24-caps.sh takes the binary',
}


def check_fixtures(files):
    makefile = '\n'.join(lines('Makefile'))
    scripts = '\n'.join('\n'.join(lines(f)) for f in files if f.startswith(('scripts/', '.github/')))
    fixtures, tools = make_list(makefile, 'GUEST_FIXTURES'), make_list(makefile, 'GUEST_TOOLS')
    if len(fixtures) < 10:
        yield 'Makefile', 1, f'GUEST_FIXTURES lists {len(fixtures)} fixtures: has the Makefile changed shape?'
    listed = set(fixtures) | set(tools)
    sources = {os.path.splitext(f[len('tests/'):])[0] for f in files if re.match(r'^tests/[^/]+\.(c|S)$', f)}
    for name in sorted(listed - sources):
        yield 'Makefile', 1, f'{name} is a guest fixture with no tests/{name}.c or tests/{name}.S'
    for path in files:
        # Scripts that build in the VM see tests/ under another mount point: match the name.
        stem = os.path.splitext(os.path.basename(path))[0]
        if (re.match(r'^tests/[^/]+\.(c|S)$', path) and path not in makefile and stem not in listed
                and os.path.basename(path) not in scripts and path not in BUILT_ELSEWHERE):
            yield path, 1, 'no Makefile rule and no script builds this fixture: add it to GUEST_FIXTURES or GUEST_TOOLS'
    built, recipe = makefile_check()
    for name in fixtures:
        if not re.search(rf'[ /]build/{re.escape(name)}(?![\w.-])', recipe):
            yield 'Makefile', 1, f'`check` builds {name} (GUEST_FIXTURES) and never runs it'
    # A guest path, /build/NAME; ./build/NAME is a Mac program.
    for name in sorted(set(re.findall(r'(?<![.\w])/build/([\w.-]+)', recipe)) & sources - set(fixtures)):
        yield 'Makefile', 1, f'`check` runs build/{name} and does not build it: add it to GUEST_FIXTURES'


# --- prose ---------------------------------------------------------------------------

# An em dash alone in a table cell marks a missing or inapplicable value.
EMPTY_CELL = re.compile(r'(?<=\|)[ \t]*—[ \t]*(?=\|)')
# Vector memory, registers, and instructions describe literal SIMD operations, not abstractions.
SIMD_VECTOR = re.compile(
    r'\bvector[ \t]+(?:registers?|memory|loads?|stores?|lanes?|classes?|instructions?|operations?|elements?)\b', re.I)
PROSE_RULES = [(rule, re.compile(pattern, re.I)) for rule, pattern in (
    (7, r'\b(?:additionally|crucial|delve|enhance|foster|landscape|pivotal|showcase|testament|underscore|vibrant)\b'),
    (13, r'—|(?<=\s)–|–(?=\s)'),
    (18, r'[\U0001f300-\U0001faff\u2600-\u27bf]'),
    (19, r'[“”‘’]'),
    (26, r'\b(?:substrates?|wedges?|vectors?|nex(?:us|uses)|primitives?|harness(?:es)?|surfaces?|'
         r'scaffolding|paradigms?|ratchets?|north[ \t]+stars?|flywheels?)\b'),
)]
# Closing backticks must have the same run length. A span may cross a line, not a blank paragraph.
INLINE_CODE = re.compile(r'(?<![`\\])(`+)(?!`)(?:(?!\n[ \t]*\n)[\s\S])*?(?<!`)\1(?!`)')
# Markdown link destinations (URLs or paths) are not prose.
LINK_DEST = re.compile(r'(?<=\])\([ \t]*(?:<[^>\n]+>|[^)\s\n]+)')


def check_prose(files):
    for path in files:
        if path not in ('README.md', 'AGENTS.md') and not (path.startswith('docs/') and path.endswith('.md')):
            continue
        body = '\n'.join(prose(path))
        # Retain line breaks for diagnostics. A span or link target is opaque, not prose.
        body = INLINE_CODE.sub(lambda m: re.sub(r'[^\n]', '\0', m[0]), body)
        body = LINK_DEST.sub(lambda m: '\0' * len(m[0]), body)
        for n, line in enumerate(body.split('\n'), 1):
            if line.lstrip().startswith('|'):
                line = EMPTY_CELL.sub(' ', line)
            for rule, pattern in PROSE_RULES:
                candidate = SIMD_VECTOR.sub(' ', line) if rule == 26 else line
                for hit in pattern.finditer(candidate):
                    yield path, n, f'unslop rule {rule}: {hit[0]!r}'


CHECKS = {'private': check_private, 'links': check_links, 'syscalls': check_syscalls,
          'fixtures': check_fixtures, 'prose': check_prose}


def main():
    wanted = sys.argv[1:] or list(CHECKS)
    if any(w not in CHECKS for w in wanted):
        sys.exit(__doc__)
    files = tracked()
    failed = 0
    for name in wanted:
        found = sorted(set(CHECKS[name](files)))
        for path, n, message in found:
            print(f'{path}:{n}: {message}')
        print(f'check-repo {name}: {len(found) or "no"} finding{"" if len(found) == 1 else "s"}')
        failed += bool(found)
    sys.exit(1 if failed else 0)


if __name__ == '__main__':
    main()
