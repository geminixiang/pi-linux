#!/usr/bin/env python3
"""Tar-to-manifest for the pinned, read-only step 2a filesystem."""
import argparse
import hashlib
import json
import re
import tarfile

parser = argparse.ArgumentParser()
parser.add_argument('--hostfs', action='store_true', help='project host uid/gid as guest root')
parser.add_argument('--normalize-apk-log-time', action='store_true',
                    help='remove the wall-clock timestamp from apk invocation log lines only')
parser.add_argument('archive')
args = parser.parse_args()
rows = {}
with tarfile.open(args.archive) as archive:
    for member in archive:
        name = member.name.removeprefix('./')
        if name in rows:
            raise SystemExit(f'duplicate path in manifest: {name!r}')
        owner = (0, 0) if args.hostfs else (member.uid, member.gid)
        content = None
        if member.isfile():
            data = archive.extractfile(member).read()
            if args.normalize_apk_log_time and name == 'var/log/apk.log':
                data = re.sub(rb'(?m)^(Running `[^`\n]+` at )\d{4}-\d\d-\d\d \d\d:\d\d:\d\d$',
                              rb'\g<1><time>', data)
            content = hashlib.sha256(data).hexdigest()
        rows[name] = [member.type.decode(), member.mode, *owner, member.linkname, content]
for name, row in sorted(rows.items()):
    print(json.dumps([name, *row], ensure_ascii=True, separators=(',', ':')))
